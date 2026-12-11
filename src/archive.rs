mod keys;
mod ssh;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use chrono::{Local, Utc};
use flate2::{Compression, read::MultiGzDecoder, write::GzEncoder};
use serde::Deserialize;

use crate::{App, Config, write_atomic};

type Files = BTreeMap<String, Vec<u8>>;
const FILE_LIMIT: u64 = 32 << 20;
const TOTAL_LIMIT: u64 = 128 << 20;
const STREAM_LIMIT: u64 = 160 << 20;
const COUNT_LIMIT: usize = 16384;

fn modules(spec: &str) -> Result<BTreeSet<String>> {
    let all = || ["git", "pkg", "ssh"].map(str::to_owned);
    if spec.is_empty() {
        return Ok(all().into());
    }
    let mut result = BTreeSet::new();
    for item in spec.split(',').map(|s| s.trim().to_ascii_lowercase()) {
        match item.as_str() {
            "" => (),
            "all" => result.extend(all()),
            "git" | "ssh" | "pkg" => {
                result.insert(item);
            }
            _ => bail!("Unknown module {item} (choose git, ssh, pkg, all)"),
        }
    }
    ensure!(!result.is_empty(), "Select at least one module");
    Ok(result)
}

fn optional_file(path: &Path) -> Result<Option<Vec<u8>>> {
    let metadata = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("Read {}", path.display())),
    };
    ensure!(
        metadata.is_file(),
        "Expected a regular file at {}",
        path.display()
    );
    ensure!(
        metadata.len() <= FILE_LIMIT,
        "File exceeds size limit at {}",
        path.display()
    );
    let mut data = Vec::new();
    File::open(path)?
        .take(FILE_LIMIT + 1)
        .read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 <= FILE_LIMIT,
        "File exceeds size limit at {}",
        path.display()
    );
    Ok(Some(data))
}

fn apt_source(name: &str) -> bool {
    if name == "sources.list" {
        return true;
    }
    name.strip_prefix("sources.list.d/")
        .is_some_and(|f| !f.contains('/') && (f.ends_with(".list") || f.ends_with(".sources")))
}

fn collect_apt(files: &mut Files) -> Result<()> {
    if !cfg!(target_os = "linux") {
        return Ok(());
    }
    let apt = Path::new("/etc/apt");
    let mut paths = vec!["sources.list".to_string()];
    match fs::read_dir(apt.join("sources.list.d")) {
        Ok(dir) => {
            for entry in dir {
                let name = format!("sources.list.d/{}", entry?.file_name().to_string_lossy());
                if apt_source(&name) {
                    paths.push(name);
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    for name in paths {
        if let Some(bytes) = optional_file(&apt.join(&name))? {
            files.insert(format!("apt-sources/{name}"), bytes);
        }
    }
    Ok(())
}

fn backup_ssh(app: &App, files: &mut Files, text: &str, include_missing: bool) -> Result<String> {
    let sections = ssh::sections(text);
    let mut result = ssh::rewrite(&sections.preamble, |s| keys::collect(app, files, s))?;
    for (name, block) in sections.blocks {
        let mut missing = false;
        ssh::rewrite(&block, |s| {
            if !keys::dynamic(s) && !app.expand(s).try_exists()? {
                missing = true;
            }
            Ok(s.to_owned())
        })?;
        if missing && !include_missing {
            app.warning(&format!("Skipped {name}. A key file is missing."));
        } else {
            result.push_str(&ssh::rewrite(&block, |s| keys::collect(app, files, s))?);
        }
    }
    Ok(ssh::merge("", &result))
}

pub fn backup(
    app: &App,
    spec: &str,
    output: Option<&str>,
    skip_scan: bool,
    include_missing: bool,
) -> Result<()> {
    let selected = modules(spec)?;
    app.heading(if app.dry { "Backup preview" } else { "Backup" });
    let scanned = selected.contains("pkg") && !skip_scan;
    let config = if scanned {
        crate::packages::scan(app)?
    } else {
        app.load()?
    };
    let mut files = Files::new();
    let mut portable = Config::default();
    if selected.contains("git") {
        portable.identities.clone_from(&config.identities);
        for id in portable.identities.values_mut() {
            if let Some(reference) = id.get_mut("signing_key").filter(|v| !v.is_empty()) {
                *reference = keys::collect(app, &mut files, reference)?;
            }
        }
    }
    if selected.contains("pkg") {
        portable.packages.clone_from(&config.packages);
        portable.tools.clone_from(&config.tools);
        collect_apt(&mut files)?;
    }
    if selected.contains("pkg") || selected.contains("git") {
        files.insert("warden.jsonc".into(), serde_json::to_vec_pretty(&portable)?);
    }
    if selected.contains("ssh") {
        let local = optional_file(&app.home.join(".ssh/config"))?.unwrap_or_default();
        let portable = backup_ssh(
            app,
            &mut files,
            std::str::from_utf8(&local)?,
            include_missing,
        )?;
        files.insert("ssh_config".into(), portable.into_bytes());
    }
    let marker = serde_json::json!({"modules":selected,"version":include_str!("../VERSION").trim(),"created":Utc::now().to_rfc3339()});
    files.insert(".warden-marker".into(), serde_json::to_vec_pretty(&marker)?);
    ensure!(
        files.len() <= COUNT_LIMIT
            && files.values().map(|v| v.len() as u64).sum::<u64>() <= TOTAL_LIMIT
            && files.values().all(|v| v.len() as u64 <= FILE_LIMIT),
        "Archive exceeds size limit"
    );
    let names = selected.iter().map(String::as_str).collect::<Vec<_>>();
    let output = output.map(|s| app.expand(s)).unwrap_or_else(|| {
        PathBuf::from(format!(
            "warden-backup-{}-{}.tar.gz",
            names.join("+"),
            Local::now().format("%Y-%m-%d")
        ))
    });
    app.section("Archive");
    app.field("Destination", &output.display().to_string());
    app.field("Modules", &names.join(", "));
    if selected.contains("git") {
        app.field("Git identities", &portable.identities.len().to_string());
    }
    if selected.contains("pkg") {
        app.field(
            "Package snapshot",
            if scanned {
                "Current inventory"
            } else {
                "Saved inventory"
            },
        );
    }
    if selected.contains("ssh") || selected.contains("git") {
        let key_files = files
            .keys()
            .filter(|path| path.starts_with("keys/"))
            .count();
        app.field("Key files", &key_files.to_string());
    }
    if app.dry {
        if scanned {
            app.field("Would save", &app.config_path().display().to_string());
        }
        app.note("Dry run complete. No files were written.");
        return Ok(());
    }
    let mut writer = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    for (name, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o600);
        writer.append_data(&mut header, name, &bytes[..])?;
    }
    let bytes = writer.into_inner()?.finish()?;
    write_atomic(&output, &bytes, 0o600)?;
    if scanned {
        app.save(&config)?;
    }
    app.success("Backup created.");
    Ok(())
}

#[derive(Deserialize)]
struct Marker {
    #[serde(default)]
    modules: Vec<String>,
    #[serde(default, rename = "type")]
    legacy: String,
}

fn read_archive(path: &Path) -> Result<(Files, BTreeSet<String>)> {
    let mut archive =
        tar::Archive::new(MultiGzDecoder::new(File::open(path)?).take(STREAM_LIMIT + 1));
    let mut files = Files::new();
    let mut seen = BTreeSet::new();
    let mut total = 0;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let raw = entry.path_bytes();
        let path = std::str::from_utf8(&raw)?;
        let kind = entry.header().entry_type();
        let name = if kind.is_dir() {
            path.trim_end_matches('/')
        } else {
            path
        };
        ensure!(
            !name.contains('\\') && name.split('/').all(|part| !matches!(part, "" | "." | "..")),
            "Unsafe archive path {name:?}"
        );
        ensure!(
            seen.insert(name.to_owned()),
            "Duplicate archive entry {name}"
        );
        ensure!(seen.len() <= COUNT_LIMIT, "Too many archive entries");
        if kind.is_dir() {
            continue;
        }
        ensure!(kind.is_file(), "Unsupported archive entry {name:?}");
        ensure!(
            entry.size() <= FILE_LIMIT,
            "Archive entry exceeds size limit"
        );
        total += entry.size();
        ensure!(total <= TOTAL_LIMIT, "Archive exceeds size limit");
        let name = name.to_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == entry.size(),
            "Incomplete archive entry"
        );
        files.insert(name, bytes);
    }
    // Read the gzip trailer even when the tar reader stops at its end marker.
    let mut stream = archive.into_inner();
    io::copy(&mut stream, &mut io::sink())?;
    ensure!(stream.limit() > 0, "Archive exceeds stream size limit");
    let marker: Marker = serde_json::from_slice(
        files
            .get(".warden-marker")
            .context("Missing Warden marker")?,
    )?;
    let available = if marker.modules.is_empty() {
        ensure!(!marker.legacy.is_empty(), "Archive has no modules");
        modules(&marker.legacy)?
    } else {
        marker.modules.into_iter().collect()
    };
    for m in &available {
        let required = match m.as_str() {
            "git" | "pkg" => "warden.jsonc",
            "ssh" => "ssh_config",
            _ => bail!("Invalid archive module {m}"),
        };
        ensure!(files.contains_key(required), "Archive missing {required}");
    }
    Ok((files, available))
}

fn record_key(needed: &mut BTreeSet<String>, s: &str) -> Result<()> {
    if let Some(name) = s.strip_prefix(keys::PREFIX) {
        let base = name.strip_suffix(".pub").unwrap_or(name);
        ensure!(
            !base.contains(['/', '\\', '\n', '\r', '\0']) && !matches!(base, "" | "." | ".."),
            "Invalid archived key name"
        );
        needed.insert(base.to_owned());
    }
    Ok(())
}

fn restore_apt(path: &Path, bytes: &[u8]) -> Result<()> {
    match write_atomic(path, bytes, 0o644) {
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::PermissionDenied) =>
        {
            let mut tmp = tempfile::NamedTempFile::new()?;
            tmp.write_all(bytes)?;
            tmp.flush()?;
            let status = Command::new("sudo")
                .args(["install", "-D", "-m", "0644"])
                .arg(tmp.path())
                .arg(path)
                .status()?;
            ensure!(status.success(), "Cannot install {}", path.display());
            Ok(())
        }
        other => other,
    }
}

pub fn restore(app: &App, filename: &str, spec: Option<&str>) -> Result<()> {
    app.heading(if app.dry {
        "Restore preview"
    } else {
        "Restore"
    });
    let archive = app.expand(filename);
    app.field("Archive", &archive.display().to_string());
    let (files, available) = read_archive(&archive)?;
    let selected = match spec {
        Some(s) if !s.is_empty() => modules(s)?,
        _ => available.clone(),
    };
    ensure!(
        selected.is_subset(&available),
        "Archive lacks a selected module"
    );
    let config_selected = selected.contains("git") || selected.contains("pkg");
    let mut incoming = if config_selected {
        Config::parse(&files["warden.jsonc"])?
    } else {
        Config::default()
    };
    if !selected.contains("git") {
        incoming.identities.clear();
    }
    if !selected.contains("pkg") {
        incoming.packages.clear();
        incoming.tools.clear();
    }
    let mut needed = BTreeSet::new();
    for id in incoming.identities.values() {
        if let Some(s) = id.get("signing_key") {
            record_key(&mut needed, s)?;
        }
    }
    let ssh_source = if selected.contains("ssh") {
        std::str::from_utf8(&files["ssh_config"])?
    } else {
        ""
    };
    ssh::rewrite(ssh_source, |s| {
        record_key(&mut needed, s)?;
        Ok(s.to_owned())
    })?;
    let mut existing = if config_selected || !needed.is_empty() {
        app.load()?
    } else {
        Config::default()
    };
    let local_path = app.home.join(".ssh/config");
    let local = if selected.contains("ssh") || !needed.is_empty() {
        String::from_utf8(optional_file(&local_path)?.unwrap_or_default())?
    } else {
        String::new()
    };
    let mut candidates = BTreeSet::new();
    let mut keys = keys::KeyPlan::default();
    if !needed.is_empty() {
        for path in [app.home.join(".ssh"), app.home.join(".warden/keys")] {
            keys::discover(&path, &mut candidates)?;
        }
        for id in existing.identities.values() {
            if let Some(s) = id.get("signing_key").filter(|s| !s.is_empty()) {
                candidates.insert(keys::base_path(app, s));
            }
        }
        ssh::rewrite(&local, |s| {
            if !keys::dynamic(s) {
                candidates.insert(keys::base_path(app, s));
            }
            Ok(s.to_owned())
        })?;
        for name in needed {
            keys.add(app, &files, &mut candidates, &name)?;
        }
    }
    for id in incoming.identities.values_mut() {
        if let Some(s) = id.get_mut("signing_key")
            && let Some(dest) = keys.mapping.get(s)
        {
            *s = dest.clone();
        }
    }
    let ssh = ssh::rewrite(ssh_source, |s| {
        Ok(keys.mapping.get(s).cloned().unwrap_or_else(|| s.to_owned()))
    })?;
    let local_ssh = if selected.contains("ssh") {
        ssh::rewrite(&local, |reference| {
            Ok(keys
                .local_reference(app, reference)
                .unwrap_or(reference)
                .to_owned())
        })?
    } else {
        String::new()
    };
    let ssh = ssh::merge(&local_ssh, &ssh);
    if selected.contains("git") {
        for identity in existing.identities.values_mut() {
            if let Some(reference) = identity.get_mut("signing_key")
                && let Some(dest) = keys.local_reference(app, reference)
            {
                *reference = dest.to_owned();
            }
        }
    }
    let mut apt = BTreeMap::new();
    if selected.contains("pkg") {
        for (name, bytes) in &files {
            if let Some(source) = name.strip_prefix("apt-sources/") {
                ensure!(apt_source(source), "Invalid APT source path {source}");
                if cfg!(target_os = "linux") {
                    apt.insert(Path::new("/etc/apt").join(source), bytes);
                }
            }
        }
    }
    existing.merge(incoming);
    let write_ssh = selected.contains("ssh") && (local != ssh || !local_path.exists());
    app.field(
        "Modules",
        &selected
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", "),
    );
    app.section("Changes");
    if config_selected {
        app.field("Merge into", &app.config_path().display().to_string());
    }
    if write_ssh {
        app.field("Merge into", &local_path.display().to_string());
        if !local.is_empty() {
            app.field(
                "SSH backup",
                &local_path
                    .with_file_name("config.bak")
                    .display()
                    .to_string(),
            );
        }
    } else if selected.contains("ssh") {
        app.field("SSH config", "Already matches");
    }
    if selected.contains("ssh") || selected.contains("git") {
        app.field("New key files", &keys.writes.len().to_string());
    }
    for path in apt.keys() {
        app.field("APT source", &path.display().to_string());
    }
    if app.dry {
        for path in keys.writes.keys() {
            app.field("New key file", &path.display().to_string());
        }
        app.note("Dry run complete. No files were written.");
        return Ok(());
    }
    keys.save()?;
    if write_ssh {
        if !local.is_empty() {
            write_atomic(
                &local_path.with_file_name("config.bak"),
                local.as_bytes(),
                0o600,
            )?;
        }
        write_atomic(&local_path, ssh.as_bytes(), 0o600)?;
    }
    if config_selected {
        app.save(&existing)?;
    }
    for (path, bytes) in apt {
        restore_apt(&path, bytes)?;
    }
    app.success("Restore complete.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(home: &Path) -> App {
        App {
            home: home.into(),
            config_file: Some(home.join("config.jsonc").to_str().unwrap().into()),
            dry: false,
            no_color: true,
        }
    }

    #[test]
    fn python_archive_reuses_keys_across_modules_and_retries() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let app = app(tmp.path());
        let archive = "tests/fixtures/python-1.1.0.tar.gz";
        for _ in 0..2 {
            restore(&app, archive, None)?;
        }
        let cfg = app.load()?;
        assert_eq!(
            cfg.identities["fixture"]["email"],
            "fixture@example.invalid"
        );
        assert_eq!(cfg.packages["npm"]["packages"], ["typescript"]);
        assert_eq!(cfg.tools, ["node"]);
        assert_eq!(fs::read_dir(tmp.path().join(".warden/keys"))?.count(), 2);
        let signing_key = &cfg.identities["fixture"]["signing_key"];
        assert!(
            fs::read_to_string(tmp.path().join(".ssh/config"))?
                .contains(signing_key.strip_suffix(".pub").unwrap())
        );
        Ok(())
    }

    #[test]
    fn package_restore_ignores_unrelated_ssh_state() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let app = app(tmp.path());
        fs::create_dir_all(tmp.path().join(".ssh/config"))?;
        restore(&app, "tests/fixtures/python-1.1.0.tar.gz", Some("pkg"))?;
        assert_eq!(app.load()?.tools, ["node"]);
        assert!(!tmp.path().join(".warden/keys").exists());
        Ok(())
    }

    #[test]
    fn public_only_ssh_identity_and_tokens_survive_backup() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let app = app(tmp.path());
        fs::write(tmp.path().join("agent.pub"), "agent public key")?;
        let mut files = Files::new();
        let text = "Host agent\n IdentityFile ~/agent.pub\nHost token\n IdentityFile ~/.ssh/%h\nHost off\n IdentityFile none\nHost missing\n IdentityFile ~/absent\n";
        let out = backup_ssh(&app, &mut files, text, false)?;
        assert!(out.contains("Host agent"));
        assert!(out.contains("IdentityFile ~/.warden/keys/key_"));
        assert!(out.contains("IdentityFile ~/.ssh/%h"));
        assert!(out.contains("IdentityFile none"));
        assert!(!out.contains("Host missing"));
        Ok(())
    }

    #[test]
    fn incomplete_gzip_trailer_fails_before_writing() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let app = app(tmp.path());
        let mut bytes = fs::read("tests/fixtures/python-1.1.0.tar.gz")?;
        bytes.truncate(bytes.len() - 4);
        let path = tmp.path().join("incomplete.tar.gz");
        fs::write(&path, bytes)?;
        assert!(restore(&app, path.to_str().unwrap(), None).is_err());
        assert!(!app.config_path().exists());
        assert!(!app.home.join(".ssh").exists());
        Ok(())
    }

    #[test]
    fn restore_keeps_existing_different_key() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let app = app(tmp.path());
        let path = tmp.path().join(".warden/keys/id_test_291798");
        write_atomic(&path, b"unrelated key", 0o600)?;
        restore(&app, "tests/fixtures/python-1.1.0.tar.gz", None)?;
        assert_eq!(fs::read(path)?, b"unrelated key");
        assert_eq!(fs::read_dir(tmp.path().join(".warden/keys"))?.count(), 3);
        Ok(())
    }

    #[test]
    fn archive_round_trips_share_one_key_across_distinct_hosts() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let first = app(&tmp.path().join("first"));
        let second = app(&tmp.path().join("second"));
        let source = first.home.join("Keys/we_ed25519");
        let copy = first.home.join(".warden/keys/we_ed25519_legacy");
        for base in [&source, &copy] {
            write_atomic(base, b"fixture private", 0o600)?;
            write_atomic(&base.with_extension("pub"), b"fixture public", 0o644)?;
        }
        // Only one host travels to the other machine. Other local aliases still need repair.
        write_atomic(
            &first.home.join(".ssh/config"),
            b"Host alpha\n IdentityFile ~/Keys/we_ed25519\n",
            0o600,
        )?;
        let archive = tmp.path().join("transfer.tar.gz");
        let archive = archive.to_str().unwrap();
        backup(&first, "git,ssh", Some(archive), true, false)?;
        restore(&second, archive, None)?;
        let mut local = Config::default();
        local.identities.insert(
            "local".into(),
            [(
                "signing_key".into(),
                "~/.warden/keys/we_ed25519_legacy.pub".into(),
            )]
            .into(),
        );
        first.save(&local)?;
        write_atomic(&first.home.join(".ssh/config"),
            b"Host alpha\n IdentityFile ~/Keys/we_ed25519\nHost beta\n IdentityFile ~/.warden/keys/we_ed25519_legacy\n",0o600)?;
        for _ in 0..2 {
            backup(&second, "git,ssh", Some(archive), true, false)?;
            restore(&first, archive, None)?;
            let config = fs::read_to_string(first.home.join(".ssh/config"))?;
            assert_eq!(config.matches("Host alpha").count(), 1);
            assert_eq!(config.matches("Host beta").count(), 1);
            assert!(!config.contains("_legacy"));
            assert_eq!(
                first.expand(&first.load()?.identities["local"]["signing_key"]),
                source.with_extension("pub")
            );
            backup(&first, "git,ssh", Some(archive), true, false)?;
            assert_eq!(
                read_archive(Path::new(archive))?
                    .0
                    .keys()
                    .filter(|k| k.starts_with("keys/"))
                    .count(),
                2
            );
            restore(&second, archive, None)?;
        }
        assert_eq!(fs::read_dir(second.home.join(".warden/keys"))?.count(), 2);
        Ok(())
    }

    #[test]
    fn invalid_module_does_not_hide_behind_all() {
        assert!(modules("all,typo").is_err());
    }
}

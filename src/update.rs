use crate::{App, truthy};
use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use regex::Regex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
    time::Duration,
};
use wait_timeout::ChildExt;

const MAX_ARCHIVE: u64 = 128 << 20;
fn fetch(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    agent
        .get(url)
        .call()
        .with_context(|| format!("download {url}"))?
        .into_reader()
        .take(limit + 1)
        .read_to_end(&mut out)?;
    ensure!(out.len() as u64 <= limit, "download exceeds size limit");
    Ok(out)
}

fn extract(data: &[u8], checksum: &str, name: &str) -> Result<Vec<u8>> {
    let fields: Vec<_> = checksum.split_whitespace().collect();
    ensure!(
        fields.len() == 2
            && fields[1] == name
            && fields[0].eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(data))),
        "release checksum mismatch"
    );
    let mut archive = tar::Archive::new(GzDecoder::new(data).take(MAX_ARCHIVE * 2));
    let mut binary = None;
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.path()?.as_ref() != Path::new("warden") {
            continue;
        }
        ensure!(
            binary.is_none()
                && entry.header().entry_type().is_file()
                && entry.size() <= MAX_ARCHIVE,
            "invalid executable in release"
        );
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        ensure!(!bytes.is_empty(), "empty executable in release");
        binary = Some(bytes);
    }
    binary.context("release has no warden executable")
}

pub fn run(app: &App, pin: Option<&str>) -> Result<()> {
    let pattern = Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+(-[a-z]+\.[0-9]+)?$")?;
    let pin = pin.map(|v| v.strip_prefix('v').unwrap_or(v));
    ensure!(
        pin.is_none_or(|v| pattern.is_match(v)),
        "invalid release version. Use X.Y.Z."
    );
    app.heading(if app.dry { "Update preview" } else { "Update" });
    app.field("Current version", crate::VERSION.trim());
    if app.dry {
        app.field("Target version", pin.unwrap_or("Latest published release"));
        app.note("Dry run complete. No release was downloaded.");
        return Ok(());
    }
    let repo = env::var("WARDEN_REPO").unwrap_or_else(|_| "LBYPatrick/warden".into());
    ensure!(
        Regex::new(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")?.is_match(&repo),
        "invalid WARDEN_REPO"
    );
    app.field("Repository", &repo);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(120))
        .build();
    let version = if let Some(pin) = pin {
        pin.to_owned()
    } else {
        #[derive(Deserialize)]
        struct Latest {
            tag_name: String,
        }
        let data = fetch(
            &agent,
            &format!("https://api.github.com/repos/{repo}/releases/latest"),
            1 << 20,
        )?;
        let latest: Latest = serde_json::from_slice(&data)?;
        latest
            .tag_name
            .strip_prefix('v')
            .unwrap_or(&latest.tag_name)
            .into()
    };
    ensure!(pattern.is_match(&version), "invalid latest release version");
    let platform = match env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        other => anyhow::bail!("unsupported platform {other}"),
    };
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        other => anyhow::bail!("unsupported architecture {other}"),
    };
    let name = format!("warden-{version}-{platform}-{arch}.tar.gz");
    let mirror = if truthy("WARDEN_USE_CN") {
        "https://ghp.ci/"
    } else {
        ""
    };
    let url = format!("{mirror}https://github.com/{repo}/releases/download/v{version}/{name}");
    app.field("Target version", &version);
    app.field("Download", &name);
    let data = fetch(&agent, &url, MAX_ARCHIVE)?;
    let checksum = fetch(&agent, &format!("{url}.sha256"), 1024)?;
    let binary = extract(&data, std::str::from_utf8(&checksum)?, &name)?;
    let dest = env::current_exe()?.canonicalize()?;
    install(&dest, &binary, &version)?;
    app.field("Executable", &dest.display().to_string());
    app.success(&format!("Installed Warden {version}."));
    Ok(())
}

fn install(dest: &Path, binary: &[u8], version: &str) -> Result<()> {
    let mut candidate =
        tempfile::NamedTempFile::new_in(dest.parent().context("missing executable directory")?)?;
    candidate.write_all(binary)?;
    candidate
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o755))?;
    candidate.as_file().sync_all()?;
    // Close the writable descriptor before Linux executes the candidate.
    let path = candidate.into_temp_path();
    let mut version_output = tempfile::tempfile()?;
    let mut child = Command::new(&path)
        .arg("--version")
        .stdout(version_output.try_clone()?)
        .spawn()?;
    let Some(status) = child.wait_timeout(Duration::from_secs(10))? else {
        let _ = child.kill();
        child.wait()?;
        anyhow::bail!("release version check timed out");
    };
    use std::io::Seek;
    version_output.rewind()?;
    let mut actual = String::new();
    version_output.take(128).read_to_string(&mut actual)?;
    ensure!(
        status.success() && actual.trim() == format!("warden {version}"),
        "downloaded binary version mismatch"
    );
    path.persist(dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_only_after_version_check() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("warden");
        fs::write(&dest, b"old").unwrap();
        let script = b"#!/bin/sh\nprintf 'warden 2.1.0\\n'\n";
        assert!(install(&dest, script, "9.0.0").is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        install(&dest, script, "2.1.0").unwrap();
        assert_eq!(fs::read(&dest).unwrap(), script);
    }
    #[test]
    fn release_requires_matching_checksum_and_one_binary() {
        for count in [0, 1, 2] {
            let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            let mut tar = tar::Builder::new(encoder);
            for _ in 0..count {
                let mut header = tar::Header::new_gnu();
                header.set_size(3);
                header.set_mode(0o755);
                header.set_cksum();
                tar.append_data(&mut header, "warden", &b"bin"[..]).unwrap();
            }
            let data = tar.into_inner().unwrap().finish().unwrap();
            let digest = format!("{:x}  release", Sha256::digest(&data));
            assert_eq!(extract(&data, &digest, "release").is_ok(), count == 1);
            assert!(extract(&data, &digest, "other").is_err());
        }
    }
}

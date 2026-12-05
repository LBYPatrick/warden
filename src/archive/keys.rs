use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use ssh_key::{PrivateKey, PublicKey};

use super::{Files, optional_file};
use crate::App;

pub(super) const PREFIX: &str = "~/.warden/keys/";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Material {
    PublicKey([u8; 32]),
    Opaque([u8; 32]),
}

impl Material {
    fn read(bytes: &[u8], public: bool) -> Self {
        let parsed = if public {
            std::str::from_utf8(bytes)
                .ok()
                .and_then(|text| PublicKey::from_openssh(text.trim()).ok())
        } else {
            PrivateKey::from_openssh(bytes)
                .ok()
                .map(|p| p.public_key().clone())
        };
        match parsed.and_then(|key| key.to_bytes().ok()) {
            Some(blob) => Self::PublicKey(Sha256::digest(blob).into()),
            None => Self::Opaque(Sha256::digest(bytes).into()),
        }
    }
}

type Pair<'a> = [Option<&'a [u8]>; 2];

struct PairMaterial {
    halves: [Option<Material>; 2],
    public_id: Option<[u8; 32]>,
}

impl PairMaterial {
    fn read([private, public]: Pair<'_>) -> Result<Self> {
        let halves = [
            private.map(|b| Material::read(b, false)),
            public.map(|b| Material::read(b, true)),
        ];
        let mut public_id = None;
        for half in halves.into_iter().flatten() {
            if let Material::PublicKey(id) = half {
                ensure!(
                    public_id.is_none_or(|seen| seen == id),
                    "Public and private keys do not match"
                );
                public_id = Some(id);
            }
        }
        Ok(Self { halves, public_id })
    }

    fn matches(&self, other: &Self) -> bool {
        let mut matched = false;
        for (a, b) in self.halves.iter().zip(&other.halves) {
            if let (Some(a), Some(b)) = (a, b) {
                if a != b {
                    return false;
                }
                matched = true;
            }
        }
        match (self.public_id, other.public_id) {
            (Some(a), Some(b)) => a == b,
            _ => matched,
        }
    }

    fn archive_id(&self) -> Option<[u8; 32]> {
        self.public_id.or_else(|| {
            self.halves.iter().flatten().find_map(|half| match half {
                Material::Opaque(id) => Some(*id),
                Material::PublicKey(_) => None,
            })
        })
    }
}

fn with_pub(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".pub");
    name.into()
}

pub(super) fn base_path(app: &App, reference: &str) -> PathBuf {
    app.expand(reference.strip_suffix(".pub").unwrap_or(reference))
}

pub(super) fn dynamic(reference: &str) -> bool {
    reference.eq_ignore_ascii_case("none")
        || reference.contains(['%', '$'])
        || (reference.starts_with('~') && !reference.starts_with("~/"))
}

pub(super) fn collect(app: &App, files: &mut Files, reference: &str) -> Result<String> {
    if dynamic(reference) {
        return Ok(reference.to_owned());
    }
    let base = base_path(app, reference);
    let private = optional_file(&base)?;
    let public = optional_file(&with_pub(&base))?;
    let material = PairMaterial::read([private.as_deref(), public.as_deref()])
        .with_context(|| format!("Check key pair {reference}"))?;
    let Some(id) = material.archive_id() else {
        app.warning(&format!(
            "Missing key file {reference}. Keeping the reference."
        ));
        return Ok(reference.to_owned());
    };
    let hash: String = id[..12].iter().map(|b| format!("{b:02x}")).collect();
    let name = format!("key_{hash}");
    for (suffix, bytes) in [("", private), (".pub", public)] {
        if let Some(bytes) = bytes {
            let entry = files
                .entry(format!("keys/{name}{suffix}"))
                .or_insert_with(|| bytes.clone());
            ensure!(
                Material::read(entry, !suffix.is_empty())
                    == Material::read(&bytes, !suffix.is_empty()),
                "Conflicting key material for {reference}"
            );
        }
    }
    let suffix = if reference.ends_with(".pub") {
        ".pub"
    } else {
        ""
    };
    Ok(format!("{PREFIX}{name}{suffix}"))
}

pub(super) fn discover(dir: &Path, candidates: &mut BTreeSet<PathBuf>) -> Result<()> {
    let mut dirs = vec![dir.to_owned()];
    while let Some(dir) = dirs.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        for entry in entries {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file() {
                let path = entry.path();
                if let Some(name) = path
                    .file_name()
                    .and_then(|v| v.to_str())
                    .and_then(|s| s.strip_suffix(".pub"))
                {
                    candidates.insert(path.with_file_name(name));
                } else {
                    candidates.insert(path);
                }
            }
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct KeyPlan {
    pub writes: BTreeMap<PathBuf, Vec<u8>>,
    pub mapping: BTreeMap<String, String>,
    local_aliases: BTreeMap<PathBuf, String>,
}

impl KeyPlan {
    pub fn local_reference(&self, app: &App, reference: &str) -> Option<&str> {
        self.local_aliases
            .get(&app.expand(reference))
            .map(String::as_str)
    }

    fn inspect(&self, dest: &Path) -> Result<[Option<Vec<u8>>; 2]> {
        let read = |p: &Path| match self.writes.get(p) {
            Some(bytes) => Ok(Some(bytes.clone())),
            None => optional_file(p),
        };
        Ok([read(dest)?, read(&with_pub(dest))?])
    }

    pub fn add(
        &mut self,
        app: &App,
        files: &Files,
        candidates: &mut BTreeSet<PathBuf>,
        base: &str,
    ) -> Result<()> {
        let incoming = ["", ".pub"].map(|suffix| {
            files
                .get(&format!("keys/{base}{suffix}"))
                .map(Vec::as_slice)
        });
        if incoming == [None, None] {
            return Ok(());
        }
        let incoming_material = PairMaterial::read(incoming)
            .with_context(|| format!("Check archived key pair {base}"))?;
        let key_dir = app.home.join(".warden/keys");
        let mut selected = None;
        let mut best = None;
        let mut matches = Vec::new();
        for path in candidates.iter() {
            let Ok(local) = self.inspect(path) else {
                continue;
            };
            let Ok(material) = PairMaterial::read([local[0].as_deref(), local[1].as_deref()])
            else {
                continue;
            };
            if !material.matches(&incoming_material) {
                continue;
            }
            // Prefer a complete pair, then an external key, then an existing private file.
            // This order is independent of which half arrives first.
            let rank = (
                local.iter().any(Option::is_none),
                path.starts_with(&key_dir),
                local[0].is_none(),
            );
            matches.push((path.clone(), material));
            if best.is_none_or(|old| rank < old) {
                selected = Some(path.clone());
                best = Some(rank);
            }
        }
        let dest = if let Some(path) = selected {
            path
        } else {
            let mut dest = key_dir.join(base);
            let mut counter = 0;
            while self.writes.contains_key(&dest)
                || self.writes.contains_key(&with_pub(&dest))
                || dest.symlink_metadata().is_ok()
                || with_pub(&dest).symlink_metadata().is_ok()
            {
                counter += 1;
                dest = key_dir.join(format!("{base}_{counter}"));
            }
            dest
        };
        let local = self.inspect(&dest)?;
        for (idx, path) in [dest.clone(), with_pub(&dest)].into_iter().enumerate() {
            if let Some(data) = incoming[idx]
                && local[idx].is_none()
            {
                self.writes.insert(path.clone(), data.to_vec());
            }
            let suffix = if idx == 1 { ".pub" } else { "" };
            let path = path.to_str().context("Key path requires UTF-8")?;
            self.mapping
                .insert(format!("{PREFIX}{base}{suffix}"), path.to_string());
        }
        let selected = PairMaterial::read([
            local[0].as_deref().or(incoming[0]),
            local[1].as_deref().or(incoming[1]),
        ])?;
        for (other, material) in matches {
            if other != dest && selected.matches(&material) {
                for (i, (source, target)) in [
                    (other.clone(), dest.clone()),
                    (with_pub(&other), with_pub(&dest)),
                ]
                .into_iter()
                .enumerate()
                {
                    if let (Some(a), Some(b)) = (material.halves[i], selected.halves[i])
                        && a == b
                    {
                        self.local_aliases.insert(
                            source,
                            target
                                .to_str()
                                .context("Key path requires UTF-8")?
                                .to_owned(),
                        );
                    }
                }
            }
        }
        candidates.insert(dest);
        Ok(())
    }

    pub fn save(&self) -> Result<()> {
        for (path, bytes) in &self.writes {
            let parent = path.parent().context("Invalid key path")?;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            tmp.write_all(bytes)?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(path)
                .with_context(|| format!("Save key {}", path.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn generate(path: &Path, encrypted: bool) -> Result<()> {
        let passphrase = if encrypted { "test-passphrase" } else { "" };
        let status = Command::new("ssh-keygen")
            .args([
                "-q",
                "-t",
                "ed25519",
                "-a",
                "1",
                "-N",
                passphrase,
                "-C",
                "temporary",
            ])
            .arg("-f")
            .arg(path)
            .status()?;
        ensure!(status.success(), "Could not generate temporary test key");
        Ok(())
    }

    fn app(home: &Path) -> App {
        App {
            home: home.into(),
            config_file: None,
            dry: false,
            no_color: true,
        }
    }

    #[test]
    fn restore_reuses_complementary_halves_for_encrypted_and_plain_keys() -> Result<()> {
        for encrypted in [false, true] {
            let dir = tempfile::tempdir()?;
            let source = dir.path().join("source");
            generate(&source, encrypted)?;
            let pair = [fs::read(&source)?, fs::read(with_pub(&source))?];
            for (i, suffix) in ["", ".pub"].iter().enumerate() {
                let tmp = tempfile::tempdir()?;
                let app = app(tmp.path());
                let local = tmp.path().join(".ssh/we_ed25519");
                fs::create_dir(local.parent().unwrap())?;
                let paths = [&local, &with_pub(&local)];
                fs::write(paths[1 - i], &pair[1 - i])?;
                let files = Files::from([(format!("keys/imported{suffix}"), pair[i].clone())]);
                let mut candidates = BTreeSet::from([local.clone()]);
                let mut plan = KeyPlan::default();
                plan.add(&app, &files, &mut candidates, "imported")?;
                assert_eq!(plan.writes.len(), 1);
                assert_eq!(
                    plan.mapping[&format!("{PREFIX}imported")],
                    local.to_str().unwrap()
                );
                plan.save()?;
                assert!(!app.home.join(".warden/keys").exists());
                assert!(fs::read(paths[0])? == pair[0] && fs::read(paths[1])? == pair[1]);

                let mut retry = KeyPlan::default();
                retry.add(&app, &files, &mut candidates, "imported")?;
                assert!(retry.writes.is_empty());
            }
        }
        Ok(())
    }

    #[test]
    fn reject_mismatched_pairs_before_saving() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let app = app(tmp.path());
        let first = tmp.path().join("first");
        let second = tmp.path().join("second");
        generate(&first, false)?;
        generate(&second, false)?;
        let private = fs::read(&first)?;
        let public = fs::read(with_pub(&second))?;
        let mut files = Files::from([
            ("keys/legacy".into(), private),
            ("keys/legacy.pub".into(), public.clone()),
        ]);
        let mut plan = KeyPlan::default();
        let mut candidates = BTreeSet::from([first.clone()]);
        assert!(plan.add(&app, &files, &mut candidates, "legacy").is_err());
        assert!(plan.writes.is_empty());

        fs::write(with_pub(&first), &public)?;
        assert!(collect(&app, &mut Files::new(), first.to_str().unwrap()).is_err());
        files.remove("keys/legacy");
        plan.add(&app, &files, &mut candidates, "legacy")?;
        assert!(
            plan.writes
                .contains_key(&app.home.join(".warden/keys/legacy.pub"))
        );
        Ok(())
    }

    #[test]
    fn prefer_original_complete_pair_to_managed_duplicates() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let app = app(tmp.path());
        let original = app.expand("~/Keys/we_ed25519");
        let managed = app.expand("~/.warden/keys/a");
        let partial = app.expand("~/.ssh/a");
        for base in [&original, &managed, &partial] {
            fs::create_dir_all(base.parent().unwrap())?;
        }
        generate(&original, false)?;
        let public = fs::read(with_pub(&original))?;
        fs::write(with_pub(&managed), &public)?;
        fs::copy(&original, &managed)?;
        fs::write(with_pub(&partial), &public)?;
        let files = Files::from([("keys/remote.pub".into(), public)]);
        let mut candidates = BTreeSet::from([original.clone(), managed.clone(), partial.clone()]);
        let mut plan = KeyPlan::default();
        plan.add(&app, &files, &mut candidates, "remote")?;
        assert!(plan.writes.is_empty());
        assert_eq!(
            plan.mapping[&format!("{PREFIX}remote")],
            original.to_str().unwrap()
        );
        assert_eq!(
            plan.local_reference(&app, "~/.warden/keys/a"),
            original.to_str()
        );
        assert_eq!(
            plan.local_reference(&app, "~/.ssh/a.pub"),
            with_pub(&original).to_str()
        );
        assert_eq!(plan.local_reference(&app, "~/.ssh/a"), None);
        assert_eq!(plan.local_reference(&app, "~/Keys/we_ed25519"), None);
        Ok(())
    }

    #[test]
    fn archive_name_is_stable_for_separate_halves_and_public_comments() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let app = app(tmp.path());
        let key = tmp.path().join("id");
        let public_only = tmp.path().join("renamed.pub");
        generate(&key, true)?;
        let public = fs::read_to_string(with_pub(&key))?.replace("temporary", "other machine");
        fs::write(&public_only, public)?;
        fs::remove_file(with_pub(&key))?;
        let mut files = Files::new();
        let private = collect(&app, &mut files, key.to_str().unwrap())?;
        let public = collect(&app, &mut files, public_only.to_str().unwrap())?;
        assert_eq!(public, format!("{private}.pub"));
        assert_eq!(files.len(), 2);
        Ok(())
    }

    #[test]
    fn opaque_material_matches_only_exact_bytes_in_the_same_half() -> Result<()> {
        let left = PairMaterial::read([Some(b"legacy"), None])?;
        assert!(left.matches(&PairMaterial::read([Some(b"legacy"), None])?));
        assert!(!left.matches(&PairMaterial::read([Some(b"legacy\n"), None])?));
        assert!(!left.matches(&PairMaterial::read([None, Some(b"legacy")])?));
        Ok(())
    }
}

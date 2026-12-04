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

fn material(bytes: &[u8], public: bool) -> Vec<u8> {
    let key = if public {
        std::str::from_utf8(bytes)
            .ok()
            .and_then(|text| PublicKey::from_openssh(text.trim()).ok())
    } else {
        PrivateKey::from_openssh(bytes)
            .ok()
            .map(|p| p.public_key().clone())
    };
    key.and_then(|k| k.to_bytes().ok())
        .unwrap_or_else(|| bytes.trim_ascii().to_vec())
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
    let fingerprint = match (&private, &public) {
        (Some(bytes), _) => material(bytes, false),
        (_, Some(bytes)) => material(bytes, true),
        _ => {
            println!("  Missing key             {reference}");
            return Ok(reference.to_owned());
        }
    };
    let hash = format!("{:x}", Sha256::digest(&fingerprint));
    let name = format!("key_{}", &hash[..24]);
    for (suffix, bytes) in [("", private), (".pub", public)] {
        if let Some(bytes) = bytes {
            let entry = files
                .entry(format!("keys/{name}{suffix}"))
                .or_insert_with(|| bytes.clone());
            ensure!(
                material(entry, !suffix.is_empty()) == material(&bytes, !suffix.is_empty()),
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

type Pair<'a> = [Option<&'a [u8]>; 2];

#[derive(Default)]
pub(super) struct KeyPlan {
    pub writes: BTreeMap<PathBuf, Vec<u8>>,
    pub mapping: BTreeMap<String, String>,
}

impl KeyPlan {
    fn inspect(&self, dest: &Path) -> Result<[Option<Vec<u8>>; 2]> {
        let read = |p: &Path| match self.writes.get(p) {
            Some(bytes) => Ok(Some(bytes.clone())),
            None => optional_file(p),
        };
        Ok([read(dest)?, read(&with_pub(dest))?])
    }

    fn matches(&self, dest: &Path, incoming: Pair<'_>) -> Result<bool> {
        let local = self.inspect(dest)?;
        let mut matched = false;
        for (idx, data) in incoming.iter().enumerate() {
            if let (Some(data), Some(old)) = (data, &local[idx]) {
                if material(data, idx == 1) != material(old, idx == 1) {
                    return Ok(false);
                }
                matched = true;
            }
        }
        Ok(matched)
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
        let mut selected = None;
        for path in candidates.iter() {
            if self.matches(path, incoming).unwrap_or(false) {
                selected = Some(path.clone());
                break;
            }
        }
        let default = app.home.join(".warden/keys").join(base);
        let mut dest = selected.unwrap_or_else(|| default.clone());
        let mut counter = 0;
        while !self.matches(&dest, incoming)?
            && (self.writes.contains_key(&dest)
                || self.writes.contains_key(&with_pub(&dest))
                || dest.symlink_metadata().is_ok()
                || with_pub(&dest).symlink_metadata().is_ok())
        {
            counter += 1;
            dest = default.with_file_name(format!("{base}_{counter}"));
        }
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

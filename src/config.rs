use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, Permissions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub type Identity = BTreeMap<String, String>;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub identities: BTreeMap<String, Identity>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub packages: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
}

impl Config {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Value = json5::from_str(std::str::from_utf8(bytes)?)?;
        Self::from_value(value)
    }

    fn from_value(value: Value) -> Result<Self> {
        let Value::Object(mut obj) = value else {
            bail!("config must be an object")
        };
        let mut config = Self::default();
        if let Some(v) = obj.remove("packages").filter(|v| !v.is_null()) {
            config.packages = serde_json::from_value(v).context("invalid packages")?;
        }
        if let Some(v) = obj.remove("tools").filter(|v| !v.is_null()) {
            config.tools = serde_json::from_value(v).context("invalid tools")?;
        }
        let ids = obj.remove("identities").unwrap_or(Value::Object(obj));
        if !ids.is_null() {
            config.identities = serde_json::from_value(ids).context("invalid identities")?;
        }
        Ok(config)
    }

    pub fn merge(&mut self, other: Self) {
        self.identities.extend(other.identities);
        for (manager, sections) in other.packages {
            let target = self.packages.entry(manager).or_default();
            for (section, values) in sections {
                let list = target.entry(section).or_default();
                list.extend(values);
            }
        }
        for list in self
            .packages
            .values_mut()
            .flat_map(|sections| sections.values_mut())
        {
            list.sort();
            list.dedup();
        }
        self.tools.extend(other.tools);
        self.tools.sort();
        self.tools.dedup();
    }
}

pub struct App {
    pub home: PathBuf,
    pub config_file: Option<String>,
    pub dry: bool,
    pub no_color: bool,
}

impl App {
    pub fn expand(&self, path: &str) -> PathBuf {
        let p = Path::new(path);
        p.strip_prefix("~")
            .map(|rest| self.home.join(rest))
            .unwrap_or_else(|_| p.into())
    }

    pub fn config_path(&self) -> PathBuf {
        if let Some(path) = &self.config_file {
            return self.expand(path);
        }
        let paths = [
            "~/.warden/warden.jsonc",
            "~/.ssh/warden.jsonc",
            "~/warden.jsonc",
            "warden.jsonc",
        ];
        paths
            .iter()
            .map(|p| self.expand(p))
            .find(|p| p.is_file())
            .unwrap_or_else(|| self.expand(paths[0]))
    }

    pub fn load(&self) -> Result<Config> {
        let path = self.config_path();
        match fs::read(&path) {
            Ok(data) => Config::parse(&data),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e.into()),
        }
        .with_context(|| format!("load config {}", path.display()))
    }

    pub(crate) fn edit_identity(
        &self,
        active: &Path,
        original: Option<(&str, &Identity)>,
        target: &str,
        fields: Identity,
    ) -> Result<Config> {
        if target.is_empty() {
            bail!("Enter a target name.")
        }
        let mut settings = ["name", "email", "signing_key"]
            .into_iter()
            .filter_map(|key| fields.get(key));
        if settings.clone().all(|value| value.trim().is_empty()) {
            bail!("Enter at least one identity setting.")
        }
        if target.chars().any(char::is_control)
            || settings.any(|value| value.chars().any(char::is_control))
        {
            bail!("Identity fields must fit on one line.")
        }
        if self.config_path() != active {
            bail!("The active configuration changed. Reopen the editor.")
        }
        let path = match fs::canonicalize(active) {
            Ok(path) => path,
            // Do not replace a broken symbolic link.
            Err(err) if err.kind() == ErrorKind::NotFound && !active.is_symlink() => active.into(),
            Err(err) => return Err(err.into()),
        };
        let dir = parent_dir(&path);
        // Serialize editor saves across processes, including when the file does not yet exist.
        let _lock = if self.dry {
            None
        } else {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            let file = fs::File::open(dir)?;
            file.lock()?;
            Some(file)
        };
        let mut json: Value = match fs::read(&path) {
            Ok(data) => json5::from_str(std::str::from_utf8(&data)?)?,
            Err(e) if e.kind() == ErrorKind::NotFound => serde_json::json!({}),
            Err(e) => return Err(e.into()),
        };
        let mut config = Config::from_value(json.clone())?;
        if let Some((name, expected)) = original
            && config.identities.get(name) != Some(expected)
        {
            bail!("This identity changed. Reopen the editor.")
        }
        if original.is_none_or(|(name, _)| name != target) {
            let folded = target.to_lowercase();
            if config.identities.keys().any(|key| {
                original.is_none_or(|(name, _)| name != key) && key.to_lowercase() == folded
            }) {
                bail!("This target already exists.")
            }
        }
        if let Some((name, _)) = original {
            config.identities.remove(name);
        }
        config.identities.insert(target.into(), fields);
        if !self.dry {
            let root = json.as_object_mut().expect("configuration is an object");
            if !root.contains_key("identities") {
                root.retain(|key, _| matches!(key.as_str(), "packages" | "tools"));
            }
            root.insert(
                "identities".into(),
                serde_json::to_value(&config.identities)?,
            );
            let mut data = serde_json::to_vec_pretty(&json)?;
            data.push(b'\n');
            write_atomic(&path, &data, 0o600)?;
        }
        Ok(config)
    }

    pub fn save(&self, config: &Config) -> Result<()> {
        let path = self.config_path();
        if self.dry {
            self.field("Would save", &path.display().to_string());
            return Ok(());
        }
        let mut bytes = serde_json::to_vec_pretty(config)?;
        bytes.push(b'\n');
        write_atomic(&path, &bytes, 0o600)
    }
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

pub fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let dir = parent_dir(path);
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file()
        .set_permissions(Permissions::from_mode(mode))?;
    file.as_file().sync_all()?;
    file.persist(path)
        .with_context(|| format!("replace {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_legacy_and_merge_package_lists() {
        let mut a =
            Config::parse(b"{ personal: {name:'Pat'}, packages: {npm:{packages:['b','b']}} }")
                .unwrap();
        a.merge(
            Config::parse(b"{packages:{npm:{packages:['a','b']}},tools:['node','node']}").unwrap(),
        );
        assert_eq!(a.identities["personal"]["name"], "Pat");
        assert_eq!(a.packages["npm"]["packages"], ["a", "b"]);
        assert_eq!(a.tools, ["node"]);
    }
    #[test]
    fn invalid_configuration_is_an_error() {
        for bytes in [
            b"[]".as_slice(),
            b"null",
            b"{broken",
            b"{identities:{a:42}}",
        ] {
            assert!(Config::parse(bytes).is_err());
        }
    }
}

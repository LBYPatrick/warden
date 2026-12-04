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
    pub fn heading(&self, title: &str) {
        if self.no_color {
            println!("Warden / {title}");
        } else {
            println!("\x1b[1;38;2;74;158;255mWarden\x1b[0m / {title}");
        }
    }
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

    pub fn save(&self, config: &Config) -> Result<()> {
        let path = self.config_path();
        if self.dry {
            println!("Would save {}", path.display());
            return Ok(());
        }
        let mut bytes = serde_json::to_vec_pretty(config)?;
        bytes.push(b'\n');
        write_atomic(&path, &bytes, 0o600)
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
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

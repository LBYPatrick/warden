use super::{
    process::{capture, capture_inventory, lookup},
    recipes::*,
    registry::*,
};
use crate::{App, Config};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};
#[derive(Deserialize)]
struct NodeEntry {
    #[serde(default)]
    dependencies: BTreeMap<String, serde_json::Value>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum NodeOutput {
    Many(Vec<NodeEntry>),
    One(NodeEntry),
}
pub(super) fn parse(name: &str, text: &str) -> Result<BTreeSet<String>> {
    let mut result = BTreeSet::new();
    if matches!(name, "npm" | "pnpm") {
        let entries = match serde_json::from_str(text).context("parse package inventory")? {
            NodeOutput::One(e) => vec![e],
            NodeOutput::Many(v) => v,
        };
        for e in entries {
            result.extend(e.dependencies.into_keys());
        }
        if name == "npm" {
            result.remove("npm");
        }
        return Ok(result);
    }
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(first) = fields.next() else { continue };
        let value = match name {
            "mas" => {
                ensure!(
                    first.bytes().all(|c| c.is_ascii_digit()),
                    "invalid App Store inventory"
                );
                let label = line.trim_start()[first.len()..].trim();
                let label = label
                    .strip_suffix(')')
                    .and_then(|s| s.rsplit_once(" ("))
                    .map_or(label, |(label, _)| label);
                format!("{first}:{label}")
            }
            "cargo" if line.starts_with(char::is_whitespace) => continue,
            "cargo" => first.trim_end_matches(':').to_owned(),
            "apk" => {
                // APK names end with a version and a release. The name can contain digits and dashes.
                let without_release = first
                    .rsplit_once("-r")
                    .filter(|(_, r)| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
                    .map_or(first, |(v, _)| v);
                without_release
                    .rsplit_once('-')
                    .filter(|(_, version)| version.starts_with(|c: char| c.is_ascii_digit()))
                    .map_or(without_release, |(pkg, _)| pkg)
                    .to_owned()
            }
            "snap"
                if first == "Name"
                    || first
                        .strip_prefix("core")
                        .is_some_and(|v| v.bytes().all(|c| c.is_ascii_digit())) =>
            {
                continue;
            }
            "snap" | "pipx" => first.to_owned(),
            _ => line.trim().to_owned(),
        };
        result.insert(value);
    }
    Ok(result)
}
pub(super) fn installed(manager: &Manager) -> Result<BTreeSet<String>> {
    let raw = capture_inventory(manager.scan, (manager.name == "pacman").then_some(1));
    if manager.name == "apt" && raw.as_ref().map_or(true, |s| s.trim().is_empty()) {
        return Ok(capture(&["dpkg", "--get-selections"])?
            .lines()
            .filter_map(|s| {
                let mut fields = s.split_whitespace();
                let pkg = fields.next()?;
                (fields.next() == Some("install")).then(|| pkg.to_owned())
            })
            .collect());
    }
    parse(manager.name, &raw?)
}
pub(super) fn tool_installed(t: &Tool) -> bool {
    if t.name == "xcode" {
        return cfg!(target_os = "macos") && capture(&["xcode-select", "-p"]).is_ok();
    }
    lookup(t.binary).is_some_and(|p| {
        let path = fs::canonicalize(&p).unwrap_or(p);
        t.name == "wrangler"
            || !path
                .components()
                .any(|c| c.as_os_str() == "Cellar" || c.as_os_str() == "Caskroom")
    })
}
pub fn scan(app: &App) -> Result<Config> {
    let mut config = app.load()?;
    app.section("Package inventory");
    for m in MANAGERS {
        if !m.available_on_host() || lookup(m.binary()).is_none() {
            continue;
        }
        let pkgs = match installed(m) {
            Ok(pkgs) => pkgs,
            Err(_) if cfg!(target_os = "linux") && m.name == "cask" => continue,
            Err(e) => return Err(e).with_context(|| format!("scan {}", m.name)),
        };
        let unit = if pkgs.len() == 1 {
            "package"
        } else {
            "packages"
        };
        app.field(m.name, &format!("{} {unit}", pkgs.len()));
        if pkgs.is_empty() {
            if let Some(sections) = config.packages.get_mut(m.key) {
                sections.remove(m.section);
                if sections.is_empty() {
                    config.packages.remove(m.key);
                }
            }
        } else {
            config
                .packages
                .entry(m.key.to_owned())
                .or_default()
                .insert(m.section.to_owned(), pkgs.into_iter().collect());
        }
    }
    config.tools.retain(|slug| {
        slug == "xcode" && !cfg!(target_os = "macos") || !TOOLS.iter().any(|t| t.name == slug)
    });
    config.tools.extend(
        TOOLS
            .iter()
            .filter(|t| tool_installed(t))
            .map(|t| t.name.to_owned()),
    );
    config.tools.sort();
    config.tools.dedup();
    let tools = if config.tools.is_empty() {
        "None".to_owned()
    } else {
        config.tools.join(", ")
    };
    app.field("Developer tools", &tools);
    Ok(config)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inventories() {
        let cases = &[
            ("brew", "git\nwget\ngit", "git wget"),
            ("cask", "firefox", "firefox"),
            ("apt", "curl:arm64", "curl:arm64"),
            ("dnf", "podman", "podman"),
            ("pacman", "gcc", "gcc"),
            ("apk", "linux-6.6-tools-1.2-r3 aarch64", "linux-6.6-tools"),
            ("flatpak", "org.example.App", "org.example.App"),
            ("cargo", "bat v0.1:\n    bat", "bat"),
            (
                "snap",
                "\nName Version\ncore22 1\ncorebird 2\nhello 3",
                "corebird hello",
            ),
            ("pipx", "ruff 1.0", "ruff"),
            (
                "npm",
                r#"{"dependencies":{"npm":{},"@scope/pkg":{}}}"#,
                "@scope/pkg",
            ),
            (
                "pnpm",
                r#"[{"dependencies":{"one":{}}},{"dependencies":{"two":{}}}]"#,
                "one two",
            ),
        ];
        for (manager, text, expected) in cases {
            assert_eq!(
                parse(manager, text)
                    .unwrap()
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(" "),
                *expected,
                "{manager}"
            );
        }
        assert!(parse("npm", "null").is_err());
        assert!(
            parse("mas", "123 App (Special) (1.2)")
                .unwrap()
                .contains("123:App (Special)")
        );
    }
}

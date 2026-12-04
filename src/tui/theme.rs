use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Context, Result};
use ratatui::style::{Color, Modifier, Style};
use serde::Deserialize;
use serde_json::{Map, Value};

pub(super) const MODES: &[&str] = &["clear", "dark", "light"];
pub(super) const ACCENTS: &[&str] = &[
    "blue", "green", "purple", "orange", "rose", "cyan", "ocean", "sunset", "grape", "forest",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Theme {
    pub mode: &'static str,
    pub preset: &'static str,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            mode: "clear",
            preset: "blue",
        }
    }
}

#[derive(Deserialize)]
struct Palette {
    surface: String,
    panel: String,
    accent: String,
    foreground: String,
    #[serde(rename = "accent-muted")]
    selected: String,
}

static PALETTES: LazyLock<BTreeMap<String, Palette>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("palettes.json")).expect("embedded appearance palettes")
});

pub(super) struct Styles {
    pub base: Style,
    pub bar: Style,
    pub heading: Style,
    pub selected: Style,
}

fn read(path: &Path) -> Result<Map<String, Value>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("Read appearance settings"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e).context("Read appearance settings"),
    }
}

impl Theme {
    pub fn load(home: &Path) -> Result<Self> {
        let data = read(&home.join(".warden/theme.json"))?;
        let choice = |key: &str, options: &[&'static str]| {
            options
                .iter()
                .copied()
                .find(|&v| data.get(key).and_then(Value::as_str) == Some(v))
        };
        Ok(Self {
            mode: choice("mode", MODES).unwrap_or("clear"),
            preset: choice("preset", ACCENTS).unwrap_or("blue"),
        })
    }

    pub fn save(self, home: &Path) -> Result<()> {
        let path = home.join(".warden/theme.json");
        let mut data = read(&path)?;
        data.insert("mode".into(), self.mode.into());
        data.insert("preset".into(), self.preset.into());
        let mut bytes = serde_json::to_vec_pretty(&data)?;
        bytes.push(b'\n');
        crate::write_atomic(&path, &bytes, 0o600)
    }

    pub fn styles(self, plain: bool) -> Styles {
        let plain_style = Style::default();
        let bold = plain_style.add_modifier(Modifier::BOLD);
        if plain {
            return Styles {
                base: plain_style,
                bar: plain_style,
                heading: bold,
                selected: bold,
            };
        }
        let mode = if self.mode == "clear" {
            "dark"
        } else {
            self.mode
        };
        let p = &PALETTES[&format!("{mode}-{}", self.preset)];
        let color = |hex: &str| hex.parse::<Color>().expect("embedded palette color");
        let title = bold.fg(color(&p.accent));
        if self.mode == "clear" {
            return Styles {
                base: plain_style,
                bar: plain_style,
                heading: title,
                selected: title.add_modifier(Modifier::UNDERLINED),
            };
        }
        let base = plain_style.fg(color(&p.foreground)).bg(color(&p.surface));
        Styles {
            base,
            bar: base.bg(color(&p.panel)),
            heading: title,
            selected: base.bg(color(&p.selected)).add_modifier(Modifier::BOLD),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_settings_and_report_bad_json() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(".warden/theme.json");
        assert_eq!(Theme::load(home.path()).unwrap(), Theme::default());
        assert!(!path.exists());
        fs::create_dir(path.parent().unwrap()).unwrap();
        fs::write(&path, br#"{"custom":true,"mode":"light"}"#).unwrap();
        let mut theme = Theme::load(home.path()).unwrap();
        assert_eq!(theme.mode, "light");
        theme.preset = "grape";
        theme.save(home.path()).unwrap();
        assert_eq!(Theme::load(home.path()).unwrap(), theme);
        assert_eq!(read(&path).unwrap()["custom"], true);
        fs::write(&path, b"{").unwrap();
        assert!(theme.save(home.path()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{");
    }
}

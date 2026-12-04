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
    #[serde(rename = "surface-lighten-2")]
    border: String,
}

static PALETTES: LazyLock<BTreeMap<String, Palette>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("palettes.json")).expect("embedded appearance palettes")
});

pub(super) struct Styles {
    pub base: Style,
    pub bar: Style,
    pub heading: Style,
    pub selected: Style,
    pub muted: Style,
    pub border: Style,
    pub key: Style,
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

    pub fn swatch(self, preset: &str, plain: bool, style: Style) -> Style {
        if plain {
            return style;
        }
        let mode = if self.mode == "light" {
            "light"
        } else {
            "dark"
        };
        let color = &PALETTES[&format!("{mode}-{preset}")].accent;
        style.fg(color.parse::<Color>().expect("embedded accent"))
    }

    pub fn styles(self, plain: bool) -> Styles {
        let base = Style::default();
        let bold = base.add_modifier(Modifier::BOLD);
        let dim = base.add_modifier(Modifier::DIM);
        if plain {
            return Styles {
                base,
                bar: base,
                heading: bold,
                selected: bold.add_modifier(Modifier::REVERSED),
                muted: dim,
                border: dim,
                key: bold,
            };
        }
        let light = self.mode == "light";
        let mode = if light { "light" } else { "dark" };
        let p = &PALETTES[&format!("{mode}-{}", self.preset)];
        let color = |hex: &str| hex.parse::<Color>().expect("embedded palette color");
        let accent = color(&p.accent);
        if self.mode == "clear" {
            return Styles {
                base,
                bar: base,
                heading: bold,
                selected: bold.fg(accent),
                muted: dim,
                border: dim,
                key: base.fg(accent),
            };
        }
        // Ashley mixes text and selection colors with the active surface.
        let bg = color(&p.surface);
        let contrast = if light {
            Color::Rgb(0, 0, 0)
        } else {
            Color::Rgb(255, 255, 255)
        };
        let mix = |front: Color, amount: u32| {
            let (Color::Rgb(r, g, b), Color::Rgb(x, y, z)) = (front, bg) else {
                unreachable!()
            };
            let blend = |a: u8, b: u8| {
                ((u32::from(a) * amount + u32::from(b) * (100 - amount)) / 100) as u8
            };
            Color::Rgb(blend(r, x), blend(g, y), blend(b, z))
        };
        let base = base.fg(mix(contrast, 87)).bg(bg);
        let bar = base.bg(color(&p.panel));
        Styles {
            base,
            bar,
            heading: base.add_modifier(Modifier::BOLD),
            muted: base.fg(mix(contrast, 60)),
            border: base.fg(color(&p.border)),
            selected: base.bg(mix(accent, 20)).add_modifier(Modifier::BOLD),
            key: bar.fg(accent),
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

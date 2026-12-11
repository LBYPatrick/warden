use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{
    LazyLock,
    atomic::{AtomicU8, Ordering},
};

use anyhow::{Context, Result};
use ratatui::style::{Color, Modifier, Style};
use serde::Deserialize;
use serde_json::{Map, Value};

pub(super) const MODES: &[&str] = &["auto", "dark", "light", "clear"];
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
            mode: "auto",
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
    pub dialog: Style,
    applied: Style,
    focus: Style,
}

impl Styles {
    pub fn control(&self, selected: bool, focused: bool) -> Style {
        let mut style = if selected { self.applied } else { self.base };
        if focused {
            style = style.patch(self.focus);
        }
        style
    }
}

pub(super) fn read(path: &Path) -> Result<Map<String, Value>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("Read appearance settings"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e).context("Read appearance settings"),
    }
}

pub(super) fn choice_label(choice: &str) -> &str {
    match choice {
        "auto" => "Auto",
        "clear" => "Clear",
        "dark" => "Dark",
        "light" => "Light",
        "blue" => "Blue",
        "green" => "Green",
        "purple" => "Purple",
        "orange" => "Orange",
        "rose" => "Rose",
        "cyan" => "Cyan",
        "ocean" => "Ocean",
        "sunset" => "Sunset",
        "grape" => "Grape",
        "forest" => "Forest",
        _ => choice,
    }
}

// 0 means that the terminal has not reported its background.
static TERMINAL_BACKGROUND: AtomicU8 = AtomicU8::new(0);

pub(super) fn set_terminal_light(light: bool) {
    TERMINAL_BACKGROUND.store(if light { 2 } else { 1 }, Ordering::Relaxed);
}

// Match Ashley's terminal color encoder after calculating the palette and blends.
fn terminal_rgb(color: Color) -> Color {
    let Color::Rgb(r, g, b) = color else {
        return color;
    };
    let channel = |v: u8| ((f64::from(v) * (1.0 / 255.0)) * 255.0) as u8;
    Color::Rgb(channel(r), channel(g), channel(b))
}

fn palette_color(hex: &str, monochrome: bool) -> Color {
    let color = hex.parse::<Color>().expect("embedded palette color");
    if monochrome && let Color::Rgb(r, g, b) = color {
        let gray =
            (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)).round() as u8;
        return Color::Rgb(gray, gray, gray);
    }
    color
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
            mode: choice("mode", MODES).unwrap_or("auto"),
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

    fn palette_mode(self) -> &'static str {
        let terminal_light = || match TERMINAL_BACKGROUND.load(Ordering::Relaxed) {
            1 => false,
            2 => true,
            _ => std::env::var("COLORFGBG")
                .ok()
                .and_then(|value| value.rsplit(';').next()?.parse::<u8>().ok())
                .is_some_and(|index| index > 6 && index != 8),
        };
        if self.mode == "light" || (matches!(self.mode, "auto" | "clear") && terminal_light()) {
            "light"
        } else {
            "dark"
        }
    }

    pub fn swatch(self, preset: &str, monochrome: bool, style: Style) -> Style {
        let key = format!("{}-{preset}", self.palette_mode());
        style.fg(terminal_rgb(palette_color(
            &PALETTES[&key].accent,
            monochrome,
        )))
    }

    pub fn styles(self, monochrome: bool) -> Styles {
        let base = Style::default();
        let bold = base.add_modifier(Modifier::BOLD);
        let dim = base.add_modifier(Modifier::DIM);
        let mode = self.palette_mode();
        let light = mode == "light";
        let p = &PALETTES[&format!("{mode}-{}", self.preset)];
        let color = |hex: &str| palette_color(hex, monochrome);
        let accent = color(&p.accent);
        if self.mode == "clear" {
            return Styles {
                base,
                bar: base,
                heading: bold,
                selected: bold.fg(accent),
                muted: dim,
                border: base.fg(color(&p.border)),
                key: base.fg(accent),
                dialog: base,
                applied: bold.fg(accent),
                focus: Style::default().add_modifier(Modifier::UNDERLINED),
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
        let base = base
            .fg(terminal_rgb(mix(contrast, 87)))
            .bg(terminal_rgb(bg));
        let bar = base.bg(terminal_rgb(color(&p.panel)));
        Styles {
            base,
            bar,
            heading: base.add_modifier(Modifier::BOLD),
            muted: base.fg(terminal_rgb(mix(contrast, 60))),
            border: base.fg(color(&p.border)),
            selected: base
                .bg(terminal_rgb(mix(accent, 20)))
                .add_modifier(Modifier::BOLD),
            key: bar.fg(terminal_rgb(accent)),
            dialog: bar.fg(if light {
                Color::Rgb(0, 0, 0)
            } else {
                Color::Rgb(255, 255, 255)
            }),
            applied: if light { base } else { base.fg(accent) }.add_modifier(Modifier::BOLD),
            focus: Style::default().bg(terminal_rgb(mix(accent, 18))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_mode_uses_the_palette_outline_on_the_terminal_background() {
        let theme = Theme {
            mode: "clear",
            ..Theme::default()
        };
        let palette = &PALETTES[&format!("{}-blue", theme.palette_mode())];
        let styles = theme.styles(false);
        assert_eq!(styles.border.fg, Some(palette.border.parse().unwrap()));
        assert_eq!(styles.border.bg, None);
        assert_eq!(theme.styles(true).border.fg, styles.border.fg);
    }

    #[test]
    fn monochrome_preserves_ashley_surface_contrast() {
        let theme = Theme {
            mode: "dark",
            preset: "blue",
        };
        let style = theme.styles(true);
        assert_eq!(style.border.fg, Some(Color::Rgb(62, 62, 62)));
        assert_eq!(style.border.bg, Some(Color::Rgb(30, 30, 30)));
        assert_eq!(style.bar.bg, Some(Color::Rgb(48, 48, 48)));
        assert_eq!(style.selected.bg, Some(Color::Rgb(52, 52, 52)));
        assert_ne!(style.base, style.selected);
    }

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

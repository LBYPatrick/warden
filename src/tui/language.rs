use std::{collections::HashMap, path::Path, sync::LazyLock};

use anyhow::Result;
use serde_json::Value;

const CODES: [&str; 15] = [
    "auto", "en", "zh", "ko", "ja", "vi", "hi", "es-ES", "es-419", "it", "fr", "pt", "pl", "de",
    "da",
];
const NAMES: [&str; 15] = [
    "Terminal",
    "English",
    "简体中文",
    "한국어",
    "日本語",
    "Tiếng Việt",
    "हिन्दी",
    "Español (España)",
    "Español (Latinoamérica)",
    "Italiano",
    "Français",
    "Português (Brasil)",
    "Polski",
    "Deutsch",
    "Dansk",
];
const MARKS: [&str; 15] = [
    "›_", "EN", "ZH", "KO", "JA", "VI", "HI", "ES", "ES-419", "IT", "FR", "PT", "PL", "DE", "DA",
];

static TABLE: LazyLock<HashMap<&str, Vec<&str>>> = LazyLock::new(|| {
    include_str!("translations.tsv")
        .lines()
        .map(|line| {
            let mut cells = line.split('\t');
            (cells.next().expect("translation key"), cells.collect())
        })
        .collect()
});

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Language(usize);

fn locale_index(locale: &str) -> usize {
    let tag = locale
        .split(['.', '@', ':'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut parts = tag.split(['-', '_']);
    let language = parts.next().unwrap_or("");
    let code = if language == "es" {
        match parts.find(|part| part.len() != 4) {
            Some(
                "419" | "ar" | "bo" | "br" | "bz" | "cl" | "co" | "cr" | "cu" | "do" | "ec" | "gt"
                | "hn" | "mx" | "ni" | "pa" | "pe" | "pr" | "py" | "sv" | "us" | "uy" | "ve",
            ) => "es-419",
            _ => "es-ES",
        }
    } else {
        language
    };
    CODES
        .iter()
        .position(|v| *v == code)
        .filter(|i| *i > 0)
        .unwrap_or(1)
}

static TERMINAL: LazyLock<usize> = LazyLock::new(|| {
    ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
        .map_or(1, |locale| locale_index(&locale))
});

impl Language {
    pub const ALL: [Self; 15] = [
        Self(0),
        Self(1),
        Self(2),
        Self(3),
        Self(4),
        Self(5),
        Self(6),
        Self(7),
        Self(8),
        Self(9),
        Self(10),
        Self(11),
        Self(12),
        Self(13),
        Self(14),
    ];

    pub fn load(home: &Path) -> Result<Self> {
        let settings = super::theme::read(&home.join(".warden/theme.json"))?;
        Ok(match settings.get("language").and_then(Value::as_str) {
            Some("auto" | "") | None => Self::default(),
            Some(tag) => Self(locale_index(tag)),
        })
    }

    pub fn save(self, home: &Path) -> Result<()> {
        let path = home.join(".warden/theme.json");
        let mut settings = super::theme::read(&path)?;
        settings.insert("language".into(), CODES[self.0].into());
        let mut bytes = serde_json::to_vec_pretty(&settings)?;
        bytes.push(b'\n');
        crate::write_atomic(&path, &bytes, 0o600)
    }

    pub fn name(self) -> &'static str {
        NAMES[self.0]
    }
    pub fn mark(self) -> &'static str {
        MARKS[self.0]
    }

    pub fn tr(self, key: &str) -> &str {
        let index = if self.0 == 0 { *TERMINAL } else { self.0 };
        index
            .checked_sub(2)
            .and_then(|column| TABLE.get(key)?.get(column).copied())
            .unwrap_or(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_variants_and_fallback() {
        for (tag, code) in [
            ("es_Latn_MX.UTF-8", "es-419"),
            ("es:fr", "es-ES"),
            ("zh-Hans", "zh"),
            ("pt_BR", "pt"),
            ("C", "en"),
            ("POSIX", "en"),
        ] {
            assert_eq!(CODES[locale_index(tag)], code);
        }
    }

    #[test]
    fn language_choice_preserves_other_settings() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(".warden/theme.json");
        assert_eq!(Language::load(home.path()).unwrap(), Language::default());
        crate::write_atomic(&path, br#"{"mode":"light","custom":12}"#, 0o600).unwrap();
        let japanese = Language::ALL[4];
        japanese.save(home.path()).unwrap();
        assert_eq!(Language::load(home.path()).unwrap(), japanese);
        assert_eq!(japanese.tr("Packages"), "パッケージ");
        let data = super::super::theme::read(&path).unwrap();
        assert_eq!(data["mode"], "light");
        assert_eq!(data["custom"], 12);
        assert_eq!(data["language"], "ja");
    }

    #[test]
    fn catalog_has_one_nonempty_cell_per_language() {
        let mut keys = std::collections::HashSet::new();
        for line in include_str!("translations.tsv").lines() {
            let cells: Vec<_> = line.split('\t').collect();
            assert_eq!(cells.len(), CODES.len() - 1, "{}", cells[0]);
            assert!(cells.iter().all(|s| !s.trim().is_empty()), "{}", cells[0]);
            assert!(keys.insert(cells[0]), "duplicate {}", cells[0]);
            for language in Language::ALL.iter().skip(2) {
                assert_eq!(language.tr(cells[0]), cells[language.0 - 1]);
                let translated = cells[language.0 - 1];
                for (start, _) in cells[0].match_indices('{') {
                    let end = start + cells[0][start..].find('}').unwrap();
                    let token = &cells[0][start..=end];
                    assert!(
                        translated.contains(token),
                        "missing {token} in {translated}"
                    );
                }
            }
        }
    }
}

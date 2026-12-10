use super::theme::Styles;
use crate::{App, Config, config::Identity};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Frame, layout::Rect, widgets::Paragraph};
use std::path::PathBuf;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const KEYS: [&str; 3] = ["name", "email", "signing_key"];
const LABELS: [&str; 4] = ["Target", "Git name", "Email", "Signing key"];

pub(super) enum EditorAction {
    Continue,
    Cancel,
    Save,
}

pub(super) struct IdentityEditor {
    path: PathBuf,
    original: Option<(String, Identity)>,
    inputs: [String; 4],
    field: usize,
    caret: usize,
    pub(super) error: Option<String>,
}

impl IdentityEditor {
    pub(super) fn new(app: &App, existing: Option<(&str, &Identity)>) -> Self {
        let inputs = std::array::from_fn(|i| match existing {
            Some((name, _)) if i == 0 => name.into(),
            Some((_, identity)) => identity.get(KEYS[i - 1]).cloned().unwrap_or_default(),
            None => String::new(),
        });
        Self {
            path: app.config_path(),
            original: existing.map(|(key, value)| (key.into(), value.clone())),
            caret: inputs[0].len(),
            inputs,
            field: 0,
            error: None,
        }
    }

    pub(super) fn save(&self, app: &App) -> Result<(Config, String)> {
        let target = self.inputs[0].trim();
        let original = self.original.as_ref().map(|(k, v)| (k.as_str(), v));
        let mut fields = original.map(|(_, id)| id.clone()).unwrap_or_default();
        for (key, value) in KEYS.into_iter().zip(&self.inputs[1..]) {
            if value.trim().is_empty() {
                fields.remove(key);
            } else {
                fields.insert(key.into(), value.trim().into());
            }
        }
        let config = app.edit_identity(&self.path, original, target, fields)?;
        Ok((config, target.into()))
    }

    fn move_field(&mut self, offset: usize) {
        self.field = (self.field + offset) % self.inputs.len();
        self.caret = self.inputs[self.field].len();
    }

    pub(super) fn paste(&mut self, text: &str) {
        let text: String = text.chars().filter(|ch| !ch.is_control()).collect();
        self.inputs[self.field].insert_str(self.caret, &text);
        self.caret += text.len();
        self.error = None;
    }

    pub(super) fn key(&mut self, key: KeyEvent) -> EditorAction {
        let input = &mut self.inputs[self.field];
        let left = input[..self.caret]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let right = self.caret + input[self.caret..].chars().next().map_or(0, char::len_utf8);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return EditorAction::Cancel,
            KeyCode::Char('s' | 'S') if ctrl => return EditorAction::Save,
            KeyCode::Enter if self.field == LABELS.len() - 1 => return EditorAction::Save,
            KeyCode::BackTab | KeyCode::Up => self.move_field(LABELS.len() - 1),
            KeyCode::Tab | KeyCode::Down | KeyCode::Enter => self.move_field(1),
            KeyCode::Left => self.caret = left,
            KeyCode::Right => self.caret = right,
            KeyCode::Home => self.caret = 0,
            KeyCode::End => self.caret = input.len(),
            KeyCode::Delete => {
                input.replace_range(self.caret..right, "");
                self.error = None;
            }
            KeyCode::Backspace => {
                input.replace_range(left..self.caret, "");
                self.caret = left;
                self.error = None;
            }
            KeyCode::Char(ch)
                if !ctrl && !ch.is_control() && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                input.insert(self.caret, ch);
                self.caret += ch.len_utf8();
                self.error = None;
            }
            _ => {}
        }
        EditorAction::Continue
    }

    pub(super) fn draw(
        &self,
        frame: &mut Frame,
        area: Rect,
        styles: &Styles,
        tr: impl Fn(&str) -> String,
    ) {
        if area.width < 4 || area.height < 4 {
            return;
        }
        let x = area.x + 1;
        let width = area.width - 2;
        let row = |y| Rect::new(x, y, width, 1);
        let tall = area.height >= 9;
        let title = if self.original.is_some() {
            "Edit identity"
        } else {
            "Add identity"
        };
        let mut y = area.y;
        if area.height >= 6 {
            frame.render_widget(Paragraph::new(tr(title)).style(styles.heading), row(y));
            y += 1;
        }
        if tall {
            let detail = format!("{}  {}", tr("Configuration"), self.path.display());
            frame.render_widget(Paragraph::new(detail).style(styles.muted), row(y));
            y += 2;
        }
        let labels = LABELS.map(&tr);
        let label_width = (labels
            .iter()
            .map(|label| label.width())
            .max()
            .unwrap_or_default() as u16
            + 2)
        .min(width / 2);
        let value_width = width - label_width;
        for (index, label) in labels.iter().enumerate() {
            let active = self.field == index;
            let input = &self.inputs[index];
            let style = if active { styles.selected } else { styles.base };
            frame.render_widget(
                Paragraph::new(label.as_str()).style(if active {
                    styles.heading
                } else {
                    styles.muted
                }),
                Rect::new(x, y, label_width, 1),
            );
            let mut start = 0;
            if active {
                let mut seen = 0;
                for (i, ch) in input[..self.caret].char_indices().rev() {
                    seen += ch.width().unwrap_or(0);
                    if seen >= usize::from(value_width) {
                        start = i + ch.len_utf8();
                        break;
                    }
                }
                let offset = input[start..self.caret]
                    .width()
                    .min(usize::from(value_width - 1)) as u16;
                frame.set_cursor_position((x + label_width + offset, y));
            }
            frame.render_widget(
                Paragraph::new(&input[start..]).style(style),
                Rect::new(x + label_width, y, value_width, 1),
            );
            y += 1;
        }
        if let Some(message) = &self.error
            && y < area.bottom()
        {
            frame.render_widget(
                Paragraph::new(tr(message))
                    .style(styles.heading)
                    .wrap(ratatui::widgets::Wrap { trim: true }),
                Rect::new(x, y, width, area.bottom() - y),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn press(editor: &mut IdentityEditor, code: KeyCode) -> EditorAction {
        editor.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn setup() -> (tempfile::TempDir, App) {
        let home = tempfile::tempdir().unwrap();
        let app = App {
            home: home.path().into(),
            config_file: Some("~/custom/warden.jsonc".into()),
            dry: false,
            no_color: false,
        };
        (home, app)
    }

    #[test]
    fn add_with_unicode_then_rename_in_active_config() {
        let (home, app) = setup();
        let mut editor = IdentityEditor::new(&app, None);
        editor.paste("work");
        press(&mut editor, KeyCode::Tab);
        editor.paste("Zoë🦀");
        press(&mut editor, KeyCode::Backspace);
        press(&mut editor, KeyCode::Tab);
        editor.paste("test@example.net");
        let (_, name) = editor.save(&app).unwrap();
        assert_eq!(name, "work");
        assert_eq!(app.load().unwrap().identities["work"]["name"], "Zoë");
        assert!(!home.path().join(".warden").exists());
        let initial = app.load().unwrap();
        let mut edit = IdentityEditor::new(&app, Some(("work", &initial.identities["work"])));
        edit.paste("-new");
        edit.save(&app).unwrap();
        let saved = app.load().unwrap();
        assert!(!saved.identities.contains_key("work"));
        assert_eq!(saved.identities["work-new"]["email"], "test@example.net");
    }

    #[test]
    fn preserve_other_changes_and_reject_a_stale_editor() {
        let (_home, app) = setup();
        let path = app.config_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let initial = "{ identities:{work:{name:'Lee',custom:'keep'}},tools:[] }";
        fs::write(&path, initial).unwrap();
        let config = app.load().unwrap();
        let original = Some(("work", &config.identities["work"]));
        let mut edit = IdentityEditor::new(&app, original);
        let stale = IdentityEditor::new(&app, original);
        let external = initial.replace("tools:[]", "tools:['git'], other:{keep:true}");
        fs::write(&path, external).unwrap();
        press(&mut edit, KeyCode::Tab);
        edit.paste(" Cho");
        edit.save(&app).unwrap();
        let bytes = fs::read(&path).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["other"]["keep"], true);
        assert_eq!(json["tools"][0], "git");
        assert_eq!(json["identities"]["work"]["custom"], "keep");
        assert!(stale.save(&app).is_err());
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn keep_legacy_symlink_and_reject_duplicate_targets() {
        let (home, mut app) = setup();
        let target = home.path().join("source.jsonc");
        fs::write(&target, "{Work:{name:'Alex'}}").unwrap();
        let link = app.config_path();
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let mut editor = IdentityEditor::new(&app, None);
        editor.paste("work");
        press(&mut editor, KeyCode::Tab);
        editor.paste("Lee");
        assert!(editor.save(&app).is_err());
        press(&mut editor, KeyCode::BackTab);
        editor.paste("group");
        app.dry = true;
        editor.save(&app).unwrap();
        assert_eq!(fs::read_to_string(&link).unwrap(), "{Work:{name:'Alex'}}");
        app.dry = false;
        editor.save(&app).unwrap();
        assert!(link.is_symlink());
        let config = Config::parse(&fs::read(target).unwrap()).unwrap();
        assert_eq!(config.identities["workgroup"]["name"], "Lee");
        assert_eq!(config.identities["Work"]["name"], "Alex");
    }
}

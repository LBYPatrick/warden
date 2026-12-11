use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use unicode_segmentation::UnicodeSegmentation;

use super::{Action, App, Dashboard, Effect, Screen};

#[derive(Clone, Copy)]
pub(super) enum Hit {
    Section(usize),
    Entry(usize),
    Search,
    ClearSearch,
    Details,
    Commands,
    Command(usize),
    Confirm(bool),
    Editor(Rect),
}

// Return true when the contents change. Caret movement alone preserves the selected result.
pub(super) fn edit(text: &mut String, caret: &mut usize, key: KeyEvent) -> bool {
    use KeyCode::*;
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let before = &text[..*caret];
    let after = &text[*caret..];
    let prev = before
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(n, _)| n);
    let next = *caret + after.graphemes(true).next().map_or(0, str::len);
    match key.code {
        Char('a') if ctrl => *caret = 0,
        Char('e') if ctrl => *caret = text.len(),
        Home => *caret = 0,
        End => *caret = text.len(),
        Left if ctrl => {
            *caret = before
                .trim_end_matches(char::is_whitespace)
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_whitespace())
                .map_or(0, |(n, c)| n + c.len_utf8());
        }
        Left => *caret = prev,
        Right => *caret = next,
        Char('b') if ctrl => *caret = prev,
        Char('f') if ctrl => *caret = next,
        Char('u') if ctrl && !text.is_empty() => {
            text.clear();
            *caret = 0;
            return true;
        }
        Char('k') if ctrl && *caret < text.len() => {
            text.truncate(*caret);
            return true;
        }
        Backspace if prev < *caret => {
            text.replace_range(prev..*caret, "");
            *caret = prev;
            return true;
        }
        Delete if *caret < next => {
            text.replace_range(*caret..next, "");
            return true;
        }
        Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) && !c.is_control() => {
            text.insert(*caret, c);
            *caret += c.len_utf8();
            return true;
        }
        _ => {}
    }
    false
}

impl Dashboard {
    pub(super) fn confirm(&mut self, action: Action) {
        self.accept = false;
        self.offset = 0;
        self.max_offset = 0;
        self.screen = Screen::Confirm(action);
    }

    pub(super) fn move_rows(&mut self, amount: isize) {
        self.cursor = self
            .cursor
            .saturating_add_signed(amount)
            .min(self.visible.len().saturating_sub(1));
        self.detail_offset = 0;
    }

    pub(super) fn scroll_detail(&mut self, key: KeyCode) {
        self.detail_offset = match key {
            KeyCode::Down => self.detail_offset.saturating_add(1),
            KeyCode::Up => self.detail_offset.saturating_sub(1),
            KeyCode::PageDown => self.detail_offset.saturating_add(self.page_size as u16),
            KeyCode::PageUp => self.detail_offset.saturating_sub(self.page_size as u16),
            KeyCode::Home => 0,
            KeyCode::End => self.max_detail_offset,
            _ => self.detail_offset,
        }
        .min(self.max_detail_offset);
    }

    pub(super) fn mouse(&mut self, app: &App, event: MouseEvent) -> Result<Effect> {
        self.footer_page = 0;
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(Position::new(event.column, event.row)))
            .map(|(_, hit)| *hit);
        let click = event.kind == MouseEventKind::Down(MouseButton::Left);
        let step = match event.kind {
            MouseEventKind::ScrollDown => 1,
            MouseEventKind::ScrollUp => -1,
            _ if click => 0,
            _ => return Ok(Effect::None),
        };
        if self.section == 5 && matches!(self.screen, Screen::Browse) && self.settings.confirming()
        {
            self.settings_mouse(app, event)?;
            return Ok(Effect::None);
        }
        match &mut self.screen {
            Screen::Busy | Screen::Path(..) => {}
            Screen::Identity(editor) => {
                if click && let Some(Hit::Editor(area)) = hit {
                    editor.click(area, event.column, event.row, self.language);
                }
            }
            Screen::Commands => {
                if step != 0 {
                    self.commands.move_selection(step, self.language);
                } else if let Some(Hit::Command(index)) = hit {
                    self.commands.cursor = index;
                    return self.run_command(app);
                }
            }
            Screen::Confirm(action) => {
                if click && let Some(Hit::Confirm(proceed)) = hit {
                    if proceed {
                        return Ok(Effect::Run(action.clone()));
                    }
                    self.screen = Screen::Browse;
                } else if step != 0 {
                    self.offset = self
                        .offset
                        .saturating_add_signed(step as i16 * 3)
                        .min(self.max_offset);
                }
            }
            Screen::Result(_) | Screen::Help(_) | Screen::Browse | Screen::Filter => match hit {
                Some(Hit::Section(section)) if click => self.select_section(section),
                Some(Hit::Commands) if click => self.open_commands(),
                _ if matches!(self.screen, Screen::Result(_) | Screen::Help(_)) => {
                    self.offset = self
                        .offset
                        .saturating_add_signed(step as i16 * 3)
                        .min(self.max_offset);
                }
                _ if self.section == 5 => self.settings_mouse(app, event)?,
                Some(Hit::Search) if click => {
                    self.screen = Screen::Filter;
                    self.filter_caret = self.filter.len();
                }
                Some(Hit::ClearSearch) if click => {
                    self.filter.clear();
                    self.cursor = 0;
                    self.apply_filter();
                }
                Some(Hit::Entry(index)) if click => {
                    self.cursor = index;
                    self.detail_offset = 0;
                    self.screen = Screen::Browse;
                    if self.section == 0 {
                        self.open();
                    }
                }
                Some(Hit::Details) if step != 0 => {
                    self.detail_offset = self
                        .detail_offset
                        .saturating_add_signed(step as i16 * 3)
                        .min(self.max_detail_offset);
                }
                _ if step != 0 => self.move_rows(step),
                _ => {}
            },
        }
        Ok(Effect::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::{Language, view};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn compact_shortcuts_page_and_help_return_to_the_current_section() {
        let home = tempfile::tempdir().unwrap();
        let app = App {
            home: home.path().into(),
            config_file: None,
            dry: true,
            no_color: false,
        };
        let mut ui = Dashboard::new(&app);
        ui.language = Language::ALL[1];
        ui.select_section(5);
        let mut terminal = Terminal::new(TestBackend::new(40, 15)).unwrap();
        let mut snapshot = |ui: &mut Dashboard| {
            terminal.draw(|frame| view::draw(frame, &app, ui)).unwrap();
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        let first = snapshot(&mut ui);
        assert!(first.contains("F6 ›"));
        ui.key(&app, KeyEvent::from(KeyCode::F(6)), false).unwrap();
        let second = snapshot(&mut ui);
        assert_ne!(first, second);
        ui.key(&app, KeyEvent::from(KeyCode::Char('?')), false)
            .unwrap();
        let help = snapshot(&mut ui);
        assert!(help.contains("All keys") && help.contains("Options"));
        ui.key(&app, KeyEvent::from(KeyCode::Esc), false).unwrap();
        assert_eq!(ui.section, 5);
        assert!(matches!(ui.screen, Screen::Browse));
    }

    #[test]
    fn command_picker_and_mouse_use_the_rendered_targets() {
        let home = tempfile::tempdir().unwrap();
        let app = App {
            home: home.path().into(),
            config_file: None,
            dry: true,
            no_color: false,
        };
        let mut ui = Dashboard::new(&app);
        ui.language = Language::ALL[1];
        let mut terminal = Terminal::new(TestBackend::new(95, 26)).unwrap();
        let mut draw = |ui: &mut Dashboard| {
            terminal.draw(|f| view::draw(f, &app, ui)).unwrap();
        };
        let click = |ui: &mut Dashboard, matches: fn(Hit) -> bool| {
            let (rect, _) = ui
                .hits
                .iter()
                .find(|(_, h)| matches(*h))
                .expect("visible target");
            let e = MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: rect.x,
                row: rect.y,
                modifiers: KeyModifiers::NONE,
            };
            ui.mouse(&app, e).unwrap()
        };
        let key = |ui: &mut Dashboard, code| ui.key(&app, KeyEvent::from(code), false).unwrap();
        draw(&mut ui);
        click(&mut ui, |hit| matches!(hit, Hit::Commands));
        ui.paste("package");
        draw(&mut ui);
        click(&mut ui, |hit| matches!(hit, Hit::Command(0)));
        assert_eq!(ui.section, 2);
        ui.config.tools = vec!["cargo".into(), "rustfmt".into()];
        ui.rebuild();
        draw(&mut ui);
        click(&mut ui, |hit| matches!(hit, Hit::Search));
        ui.paste("cargo");
        draw(&mut ui);
        assert_eq!(ui.visible.len(), 1);
        key(&mut ui, KeyCode::Enter);
        draw(&mut ui);
        click(&mut ui, |hit| matches!(hit, Hit::Section(0)));
        draw(&mut ui);
        click(&mut ui, |hit| matches!(hit, Hit::Section(2)));
        assert_eq!(ui.filter, "cargo");
        draw(&mut ui);
        click(&mut ui, |hit| matches!(hit, Hit::ClearSearch));
        assert_eq!(ui.visible.len(), 2);

        key(&mut ui, KeyCode::Char('b'));
        draw(&mut ui);
        key(&mut ui, KeyCode::Enter);
        assert!(matches!(ui.screen, Screen::Browse));
        key(&mut ui, KeyCode::Char('b'));
        draw(&mut ui);
        assert!(matches!(
            click(&mut ui, |hit| matches!(hit, Hit::Confirm(true))),
            Effect::Run(Action::Backup("all"))
        ));
    }
}

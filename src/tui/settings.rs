use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Paragraph},
};
use unicode_width::UnicodeWidthStr;

use super::{
    Dashboard, Language,
    theme::{self, ACCENTS, MODES, Styles, Theme},
};
use crate::App;

const GROUPS: [&str; 3] = ["Appearance", "Accent color", "Language"];

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Group(usize),
    Choice(usize),
    Back,
    ResetItem,
    ResetAll,
    Done,
    Confirm(bool),
}

#[derive(Default)]
pub(super) struct Settings {
    group: usize,
    choice: Option<usize>,
    reset: bool,
    targets: Vec<(Rect, Target)>,
}

impl Settings {
    pub(super) fn confirming(&self) -> bool {
        self.reset
    }

    pub(super) fn shortcuts(&self) -> &'static [(&'static str, &'static str)] {
        if self.confirming() {
            &[("tab", "Select"), ("enter", "Confirm"), ("esc", "Cancel")]
        } else if self.choice.is_some() {
            &[
                ("enter", "Select"),
                ("↑↓", "Move"),
                ("esc", "Back"),
                ("tab", "Next"),
                ("r", "Reset Item"),
                ("R", "Reset All"),
            ]
        } else {
            &[
                ("enter", "Options"),
                ("↑↓", "Move"),
                ("esc", "Done"),
                ("tab", "Next"),
                ("r", "Reset Item"),
                ("R", "Reset All"),
            ]
        }
    }

    fn list(&mut self, area: Rect, count: usize, focus: usize, target: fn(usize) -> Target) {
        let pitch = if usize::from(area.height) > count * 2 {
            2
        } else {
            1
        };
        let visible = usize::from(area.height.div_ceil(pitch)).min(count);
        let first = (focus + 1).saturating_sub(visible);
        for index in first..(first + visible).min(count) {
            let row = Rect::new(
                area.x,
                area.y + (index - first) as u16 * pitch,
                area.width,
                1,
            );
            self.targets.push((row, target(index)));
        }
    }
}

fn count(group: usize) -> usize {
    [MODES.len(), ACCENTS.len(), Language::ALL.len()][group]
}

fn label(group: usize, choice: usize) -> &'static str {
    match group {
        0 => theme::choice_label(MODES[choice]),
        1 => theme::choice_label(ACCENTS[choice]),
        _ => Language::ALL[choice].name(),
    }
}

fn mark(group: usize, choice: usize) -> &'static str {
    match group {
        0 => match MODES[choice] {
            "auto" => "◐",
            "dark" => "●",
            "light" => "○",
            _ => "◌",
        },
        1 => "██",
        _ => Language::ALL[choice].mark(),
    }
}

impl Dashboard {
    fn applied(&self, group: usize) -> usize {
        match group {
            0 => MODES.iter().position(|&value| value == self.theme.mode),
            1 => ACCENTS.iter().position(|&value| value == self.theme.preset),
            _ => Language::ALL
                .iter()
                .position(|&value| value == self.language),
        }
        .unwrap_or(0)
    }

    fn apply_choice(&mut self, app: &App, choice: usize) -> Result<()> {
        match self.settings.group {
            0 | 1 => {
                let mut theme = self.theme;
                if self.settings.group == 0 {
                    theme.mode = MODES[choice];
                } else {
                    theme.preset = ACCENTS[choice];
                }
                if !app.dry {
                    theme.save(&app.home)?;
                }
                self.theme = theme;
            }
            _ => {
                let language = Language::ALL[choice];
                if !app.dry {
                    language.save(&app.home)?;
                }
                self.language = language;
            }
        }
        self.settings.choice = Some(choice);
        Ok(())
    }

    fn reset_item(&mut self, app: &App) -> Result<()> {
        let had_focus = self.settings.choice.is_some();
        let theme = Theme::default();
        let choice = match self.settings.group {
            0 => MODES.iter().position(|&v| v == theme.mode).unwrap(),
            1 => ACCENTS.iter().position(|&v| v == theme.preset).unwrap(),
            _ => 0,
        };
        self.apply_choice(app, choice)?;
        if !had_focus {
            self.settings.choice = None;
        }
        Ok(())
    }

    fn reset_all(&mut self, app: &App) -> Result<()> {
        let theme = Theme::default();
        if !app.dry {
            let path = app.home.join(".warden/theme.json");
            let mut prefs = theme::read(&path)?;
            for (key, value) in [
                ("mode", theme.mode),
                ("preset", theme.preset),
                ("language", "auto"),
            ] {
                prefs.insert(key.into(), value.into());
            }
            let mut data = serde_json::to_vec_pretty(&prefs)?;
            data.push(b'\n');
            crate::write_atomic(&path, &data, 0o600)?;
        }
        self.theme = theme;
        self.language = Language::default();
        if self.settings.choice.is_some() {
            self.settings.choice = Some(self.applied(self.settings.group));
        }
        Ok(())
    }

    fn settings_activate(&mut self, app: &App, target: Target) -> Result<()> {
        match target {
            Target::Group(index) => {
                self.settings.group = index;
                self.settings.choice = Some(self.applied(index));
            }
            Target::Choice(index) => self.apply_choice(app, index)?,
            Target::Back => self.settings.choice = None,
            Target::ResetItem => self.reset_item(app)?,
            Target::ResetAll => {
                self.settings.reset = true;
                self.accept = false;
                self.offset = 0;
            }
            Target::Done => self.select_section(self.previous),
            Target::Confirm(accepted) => {
                self.settings.reset = false;
                if accepted {
                    self.reset_all(app)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn settings_key(&mut self, app: &App, key: KeyEvent) -> Result<()> {
        use KeyCode::*;
        if self.settings.reset {
            match key.code {
                Esc | Char('n') => self.settings.reset = false,
                Tab | BackTab | Left | Right => self.accept = !self.accept,
                Enter => self.settings_activate(app, Target::Confirm(self.accept))?,
                _ => {}
            }
            return Ok(());
        }
        let group = self.settings.group;
        match key.code {
            Char('r') if key.modifiers.is_empty() => self.reset_item(app)?,
            Char('R') if (key.modifiers - KeyModifiers::SHIFT).is_empty() => {
                self.settings_activate(app, Target::ResetAll)?
            }
            Esc if self.settings.choice.is_none() => self.select_section(self.previous),
            Left | Esc => self.settings.choice = None,
            Enter | Char(' ') if self.settings.choice.is_some() => {
                self.apply_choice(app, self.settings.choice.unwrap())?
            }
            Right | Enter | Char(' ') => {
                let selected = self.applied(group);
                self.settings.choice.get_or_insert(selected);
            }
            Tab | BackTab => {
                self.settings.group =
                    (group + if key.code == Tab { 1 } else { GROUPS.len() - 1 }) % GROUPS.len();
                self.settings.choice = None;
            }
            Up | Down | Home | End | Char('j' | 'k') => {
                let (cursor, len) = match &mut self.settings.choice {
                    Some(choice) => (choice, count(group)),
                    None => (&mut self.settings.group, GROUPS.len()),
                };
                *cursor = match key.code {
                    Up | Char('k') => cursor.saturating_sub(1),
                    Down | Char('j') => (*cursor + 1).min(len - 1),
                    Home => 0,
                    _ => len - 1,
                };
            }
            Char(c @ ('m' | 'c' | 'l')) if key.modifiers.is_empty() => {
                let group = match c {
                    'm' => 0,
                    'c' => 1,
                    _ => 2,
                };
                self.settings_activate(app, Target::Group(group))?;
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn settings_mouse(&mut self, app: &App, event: MouseEvent) -> Result<()> {
        let pos = Position::new(event.column, event.row);
        let Some(&(_, target)) = self
            .settings
            .targets
            .iter()
            .find(|(area, _)| area.contains(pos))
        else {
            return Ok(());
        };
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => self.settings_activate(app, target)?,
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                if !self.settings.confirming() =>
            {
                match target {
                    Target::Group(_) => self.settings.choice = None,
                    Target::Choice(_) => {
                        let current = self.applied(self.settings.group);
                        self.settings.choice.get_or_insert(current);
                    }
                    _ => return Ok(()),
                }
                let code = if event.kind == MouseEventKind::ScrollUp {
                    KeyCode::Up
                } else {
                    KeyCode::Down
                };
                self.settings_key(app, KeyEvent::from(code))?;
            }
            _ => {}
        }
        Ok(())
    }
}

fn preview(
    model: &Dashboard,
    app: &App,
    group: usize,
    choice: usize,
    style: Style,
) -> Vec<Span<'static>> {
    if group != 1 {
        return vec![Span::styled(mark(group, choice), style)];
    }
    let accent = ACCENTS[choice];
    let primary = match accent {
        "ocean" => "blue",
        "sunset" => "orange",
        "grape" => "purple",
        "forest" => "green",
        _ => accent,
    };
    [primary, accent]
        .into_iter()
        .map(|color| Span::styled("█", model.theme.swatch(color, app.no_color, style)))
        .collect()
}

pub(super) fn draw(
    frame: &mut Frame,
    body: Rect,
    app: &App,
    model: &mut Dashboard,
    styles: &Styles,
) {
    let lang = model.language;
    let group = model.settings.group;
    let cursor = model
        .settings
        .choice
        .unwrap_or_else(|| model.applied(group));
    let w = body.width.min(108);
    let x = body.x + (body.width - w) / 2;
    let button_y = body.bottom().saturating_sub(2);
    let subtitle = button_y >= 13;
    let title_y = if button_y > 8 {
        body.y
    } else {
        body.y.saturating_sub(1)
    };
    let top = title_y + if subtitle { 4 } else { 1 };
    let height = button_y.saturating_sub(top + 1);
    let wide = w >= 72 && frame.area().width >= frame.area().height.saturating_mul(2);
    let mut detail = None;
    let mut pushed = false;
    let state = &mut model.settings;
    state.targets.clear();
    if wide {
        let rail = (w * 5 / 11).min(44);
        state.list(
            Rect::new(x, top, rail, height),
            GROUPS.len(),
            group,
            Target::Group,
        );
        let choices_x = x + rail + 4;
        let choices_w = w - rail - 4;
        let heading = if height >= 4 { 2 } else { 0 };
        if heading > 0 {
            detail = Some(Rect::new(choices_x, top, choices_w, 1));
        }
        state.list(
            Rect::new(
                choices_x,
                top + heading,
                choices_w,
                height.saturating_sub(heading),
            ),
            count(group),
            cursor,
            Target::Choice,
        );
    } else if height >= GROUPS.len() as u16 + 14 {
        let groups_h = GROUPS.len() as u16
            * if height >= GROUPS.len() as u16 * 2 + 14 {
                2
            } else {
                1
            };
        state.list(
            Rect::new(x, top, w, groups_h + 1),
            GROUPS.len(),
            group,
            Target::Group,
        );
        let y = top + groups_h + 1;
        detail = Some(Rect::new(x, y, w, 1));
        state.list(
            Rect::new(x, y + 2, w, height.saturating_sub(groups_h + 3)),
            count(group),
            cursor,
            Target::Choice,
        );
    } else if state.choice.is_some() {
        pushed = true;
        state.list(
            Rect::new(x, top, w, height.max(1)),
            count(group),
            cursor,
            Target::Choice,
        );
        state
            .targets
            .push((Rect::new(x, title_y, w, 1), Target::Back));
    } else {
        state.list(
            Rect::new(x, top, w, height.max(1)),
            GROUPS.len(),
            group,
            Target::Group,
        );
    }
    let done = (lang.tr("Done").width() as u16 + 4).min(w / 3);
    let all = (lang.tr("Reset All").width() as u16 + 2).min((w - done) / 2);
    let item = (lang.tr("Reset Item").width() as u16 + 2).min(w.saturating_sub(done + all + 2));
    for (target, x, width) in [
        (Target::ResetItem, x, item),
        (Target::ResetAll, x + item + 1, all),
        (Target::Done, x + w - done, done),
    ] {
        state
            .targets
            .push((Rect::new(x, button_y, width, 1), target));
    }
    let title = if pushed {
        format!("‹ {}", lang.tr(GROUPS[group]))
    } else {
        lang.tr("Settings").to_owned()
    };
    frame.render_widget(
        Line::styled(title, styles.heading),
        Rect::new(x, title_y, w, 1),
    );
    if subtitle {
        let caption = if app.dry {
            "Preview appearance changes."
        } else {
            "Changes save automatically."
        };
        frame.render_widget(
            Line::styled(lang.tr(caption), styles.muted),
            Rect::new(x, title_y + 1, w, 1),
        );
    }
    if let Some(area) = detail {
        super::view::section(frame, area, lang.tr(GROUPS[group]), styles);
    }
    for &(area, target) in &model.settings.targets {
        let right = area.right();
        match target {
            Target::Group(index) => {
                let active = index == group;
                let style = if active { styles.selected } else { styles.base };
                let value_style = if active { style } else { styles.muted };
                frame.render_widget(Block::default().style(style), area);
                let choice = model.applied(index);
                let value = lang.tr(label(index, choice));
                let title = lang.tr(GROUPS[index]);
                let space = area.width.saturating_sub(6);
                let val_w = (value.width() as u16)
                    .min(space.saturating_sub((title.width() as u16).min(space * 3 / 5)));
                let val_x = right - val_w - 3;
                let mark_w = mark(index, choice).width() as u16;
                let gap = val_x.saturating_sub(area.x + 3);
                let show_mark = gap > title.width() as u16 + mark_w;
                let label_w = gap - if show_mark { mark_w + 1 } else { 0 };
                frame.render_widget(
                    Line::styled(title, style),
                    Rect::new(area.x + 2, area.y, label_w, 1),
                );
                if show_mark {
                    frame.render_widget(
                        Line::from(preview(model, app, index, choice, style)),
                        Rect::new(val_x - mark_w - 1, area.y, mark_w, 1),
                    );
                }
                frame.render_widget(
                    Line::styled(value, value_style),
                    Rect::new(val_x, area.y, val_w, 1),
                );
                frame.render_widget(
                    Line::styled("›", value_style),
                    Rect::new(right - 2, area.y, 1, 1),
                );
            }
            Target::Choice(index) => {
                let active = model.settings.choice == Some(index);
                let saved = model.applied(group) == index;
                let style = styles.control(saved, active);
                frame.render_widget(Block::default().style(style), area);
                let value = lang.tr(label(group, index));
                let mut spans = vec![Span::styled(if active { "› " } else { "  " }, style)];
                if usize::from(area.width) >= value.width() + mark(group, index).width() + 6 {
                    spans.extend(preview(model, app, group, index, style));
                    spans.push(Span::raw(" "));
                }
                spans.push(Span::styled(value, style));
                frame.render_widget(
                    Line::from(spans),
                    Rect::new(area.x, area.y, area.width.saturating_sub(3), 1),
                );
                if saved {
                    frame.render_widget(
                        Line::styled("✓", style),
                        Rect::new(right - 2, area.y, 1, 1),
                    );
                }
            }
            Target::Back | Target::Confirm(_) => {}
            _ => {
                let (label, style) = match target {
                    Target::ResetItem => ("Reset Item", styles.muted),
                    Target::ResetAll => ("Reset All", styles.muted),
                    _ => ("Done", styles.selected),
                };
                frame.render_widget(
                    Paragraph::new(format!(" {}", lang.tr(label))).style(style),
                    area,
                );
            }
        }
    }
    if model.settings.reset {
        model.settings.targets.clear();
        super::view::confirmation(
            frame,
            model,
            lang.tr("Reset all settings?"),
            lang.tr("Restore the default value for every item in Settings."),
            styles,
        );
        model
            .settings
            .targets
            .extend(model.hits.iter().filter_map(|(area, hit)| {
                if let super::input::Hit::Confirm(value) = hit {
                    Some((*area, Target::Confirm(*value)))
                } else {
                    None
                }
            }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    use serde_json::{Value, json};
    use std::fs;

    fn app(home: &std::path::Path) -> App {
        App {
            home: home.into(),
            config_file: None,
            dry: false,
            no_color: false,
        }
    }

    #[test]
    fn browse_apply_back_and_reset() {
        use KeyCode::*;
        let home = tempfile::tempdir().unwrap();
        let app = app(home.path());
        let path = home.path().join(".warden/theme.json");
        crate::write_atomic(
            &path,
            br#"{"preset":"green","language":"fr","other":true}"#,
            0o600,
        )
        .unwrap();
        let mut model = Dashboard::new(&app);
        model.select_section(2);
        model.select_section(5);
        let press =
            |model: &mut Dashboard, code| model.settings_key(&app, KeyEvent::from(code)).unwrap();
        press(&mut model, Down);
        assert_eq!(model.settings.group, 1);
        assert_eq!(model.settings.choice, None);
        press(&mut model, Right);
        assert_eq!(model.settings.choice, Some(1));
        press(&mut model, Down);
        assert_eq!(model.theme.preset, "green");
        press(&mut model, Char(' '));
        assert_eq!(Theme::load(home.path()).unwrap().preset, "purple");
        press(&mut model, Esc);
        assert_eq!(model.settings.choice, None);
        press(&mut model, Tab);
        assert_eq!(model.settings.group, 2);
        press(&mut model, BackTab);
        press(&mut model, Char('r'));
        assert_eq!(model.theme.preset, Theme::default().preset);
        assert_eq!(model.language.name(), "Français");
        press(&mut model, Char('R'));
        press(&mut model, Enter);
        assert_eq!(model.language.name(), "Français");
        press(&mut model, Char('R'));
        press(&mut model, Tab);
        press(&mut model, Enter);
        let prefs: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(prefs["language"], "auto");
        assert_eq!(prefs["other"], json!(true));
        press(&mut model, Esc);
        assert_eq!(model.section, 2);
    }

    #[test]
    fn narrow_settings_mouse_uses_displayed_rows_and_back_button() {
        let home = tempfile::tempdir().unwrap();
        let app = app(home.path());
        let mut model = Dashboard::new(&app);
        model.select_section(5);
        let mut terminal = Terminal::new(TestBackend::new(40, 24)).unwrap();
        let mut click = |model: &mut Dashboard, target| {
            terminal
                .draw(|frame| super::super::view::draw(frame, &app, model))
                .unwrap();
            let (row, _) = model
                .settings
                .targets
                .iter()
                .find(|(_, item)| *item == target)
                .unwrap();
            let event = MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: row.x,
                row: row.y,
                modifiers: KeyModifiers::NONE,
            };
            model.settings_mouse(&app, event).unwrap();
        };
        click(&mut model, Target::Group(1));
        assert_eq!(model.settings.choice, Some(0));
        click(&mut model, Target::Choice(1));
        assert_eq!(model.theme.preset, "green");
        click(&mut model, Target::Back);
        assert_eq!(model.settings.choice, None);
        click(&mut model, Target::ResetAll);
        click(&mut model, Target::Confirm(false));
        assert_eq!(model.theme.preset, "green");
        click(&mut model, Target::Done);
        assert_eq!(model.section, 0);
    }
}

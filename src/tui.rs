//! Interactive terminal dashboard for the same commands as the CLI.
mod identity_editor;
mod language;
mod operation;
mod package_search;
mod theme;
mod view;

use std::io::{self, IsTerminal, Write};
use std::time::Duration;

use anyhow::{Result, ensure};
use crossterm::{
    cursor::Show,
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers,
    },
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{Terminal, backend::CrosstermBackend};

use crate::{App, Config};
use identity_editor::{EditorAction, IdentityEditor};
use language::Language;
use operation::{Action, Operation};
use theme::{ACCENTS, MODES, Theme};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn accent_rgb(home: &std::path::Path) -> (u8, u8, u8) {
    let theme = Theme::load(home).unwrap_or_default();
    match theme
        .swatch(theme.preset, false, ratatui::style::Style::default())
        .fg
    {
        Some(ratatui::style::Color::Rgb(r, g, b)) => (r, g, b),
        _ => unreachable!("embedded palette contains RGB colors"),
    }
}

const SECTIONS: [&str; 6] = [
    "Overview",
    "Identities",
    "Packages",
    "Archives",
    "Maintenance",
    "Settings",
];
const MIN_WIDTH: u16 = 38;
const MIN_HEIGHT: u16 = 12;

#[derive(Clone)]
enum Open {
    Section(usize),
    Action(Action),
    Restore,
    Mode(&'static str),
    Accent(&'static str),
    Language(Language),
    None,
}

struct Entry {
    label: String,
    detail: String,
    open: Open,
}

impl Entry {
    fn new(label: impl Into<String>, detail: impl Into<String>, open: Open) -> Self {
        Self {
            label: label.into(),
            detail: detail.into(),
            open,
        }
    }
}

enum Screen {
    Browse,
    Filter,
    Path(String),
    Identity(IdentityEditor),
    Confirm(Action),
    Busy,
    Result(String),
}

struct Dashboard {
    config: Config,
    theme: Theme,
    language: Language,
    section: usize,
    previous: usize,
    section_cursors: [usize; SECTIONS.len()],
    entries: Vec<Entry>,
    visible: Vec<usize>,
    cursor: usize,
    filter: String,
    filter_caret: usize,
    screen: Screen,
    offset: u16,
    max_offset: u16,
}

impl Dashboard {
    fn new(app: &App) -> Self {
        let config = app.load();
        let theme = Theme::load(&app.home);
        let language = Language::load(&app.home);
        let errors = [config.as_ref().err(), theme.as_ref().err()]
            .into_iter()
            .flatten()
            .map(|e| format!("{e:#}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut dashboard = Self {
            config: config.unwrap_or_default(),
            theme: theme.unwrap_or_default(),
            language: language.unwrap_or_default(),
            section: 0,
            previous: 0,
            section_cursors: [0; SECTIONS.len()],
            entries: vec![],
            visible: vec![],
            cursor: 0,
            filter: String::new(),
            filter_caret: 0,
            screen: Screen::Browse,
            offset: 0,
            max_offset: 0,
        };
        dashboard.rebuild();
        if !errors.is_empty() {
            dashboard.report(errors);
        }
        dashboard
    }

    fn report(&mut self, message: String) {
        self.offset = 0;
        self.screen = Screen::Result(message);
    }

    fn select_section(&mut self, section: usize) {
        if section == 5 && self.section != 5 {
            self.previous = self.section;
        }
        self.section_cursors[self.section] = self.visible.get(self.cursor).copied().unwrap_or(0);
        self.section = section;
        self.cursor = self.section_cursors[section];
        self.filter.clear();
        self.screen = Screen::Browse;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let tr = |key| self.language.tr(key);
        self.entries = match self.section {
            0 => vec![
                Entry::new(
                    tr("Browse identities"),
                    tr("Inspect or switch your global Git identity."),
                    Open::Section(1),
                ),
                Entry::new(
                    tr("Browse packages"),
                    tr("Inspect the saved packages and tools."),
                    Open::Section(2),
                ),
                Entry::new(
                    tr("Create a backup"),
                    tr("Save the identities, SSH files, and package list in an archive."),
                    Open::Action(Action::Backup("all")),
                ),
                Entry::new(
                    tr("Restore an archive"),
                    tr("Merge the archive with the local configuration."),
                    Open::Restore,
                ),
            ],
            1 => self
                .config
                .identities
                .iter()
                .map(|(name, id)| {
                    let value = |key: &str| id.get(key).map(String::as_str).unwrap_or("—");
                    let detail = format!(
                        "{}\n{}\n\n{}\n{}\n\n{}\n{}",
                        tr("Name"),
                        value("name"),
                        tr("Email"),
                        value("email"),
                        tr("Signing key"),
                        value("signing_key")
                    );
                    Entry::new(name, detail, Open::Action(Action::Switch(name.clone())))
                })
                .collect(),
            2 => {
                let mut list = Vec::new();
                for (manager, kinds) in &self.config.packages {
                    for (kind, packages) in kinds {
                        for package in packages {
                            list.push(Entry::new(
                                format!("{manager} / {kind} / {package}"),
                                format!(
                                    "{package}\n\n{}\n{manager}\n\n{}\n{kind}",
                                    tr("Manager"),
                                    tr("Type")
                                ),
                                Open::None,
                            ));
                        }
                    }
                }
                for tool in &self.config.tools {
                    list.push(Entry::new(
                        format!("{} / {tool}", tr("tool")),
                        format!("{tool}\n\n{}", tr("Developer tool")),
                        Open::None,
                    ));
                }
                list.sort_by(|a, b| a.label.cmp(&b.label));
                list
            }
            3 => vec![
                Entry::new(
                    tr("Create backup · all modules"),
                    tr("Save Git identities, SSH files, and packages."),
                    Open::Action(Action::Backup("all")),
                ),
                Entry::new(
                    tr("Create backup · identities + SSH"),
                    tr("Save Git identities and SSH files."),
                    Open::Action(Action::Backup("git,ssh")),
                ),
                Entry::new(
                    tr("Create backup · packages"),
                    tr("Scan the installed software and save the package list."),
                    Open::Action(Action::Backup("pkg")),
                ),
                Entry::new(
                    tr("Restore an archive"),
                    tr("Enter a path to an existing archive."),
                    Open::Restore,
                ),
            ],
            4 => {
                let mut list = vec![Entry::new(
                    tr("Update Warden"),
                    tr("Install the latest Warden release."),
                    Open::Action(Action::Update),
                )];
                if cfg!(target_os = "macos") {
                    for sub in ["clean", "optimize", "analyze", "status"] {
                        list.push(Entry::new(
                            format!("Mole {sub}"),
                            tr("Open Mole {sub} in the terminal.").replace("{sub}", sub),
                            Open::Action(Action::Mole(sub)),
                        ));
                    }
                }
                list
            }
            _ => MODES
                .iter()
                .map(|&mode| {
                    Entry::new(
                        format!(
                            "{} {} · {}",
                            marker(self.theme.mode == mode),
                            tr("Mode"),
                            tr(theme::choice_label(mode))
                        ),
                        tr("Select the terminal background."),
                        Open::Mode(mode),
                    )
                })
                .chain(ACCENTS.iter().map(|&preset| {
                    Entry::new(
                        format!(
                            "{} {} · {}",
                            marker(self.theme.preset == preset),
                            tr("Accent"),
                            tr(theme::choice_label(preset))
                        ),
                        tr("Select the accent color."),
                        Open::Accent(preset),
                    )
                }))
                .chain(Language::ALL.into_iter().map(|language| {
                    Entry::new(
                        format!(
                            "{} {} · {}",
                            marker(self.language == language),
                            tr("Language"),
                            tr(language.name())
                        ),
                        tr("Select the dashboard language."),
                        Open::Language(language),
                    )
                }))
                .collect(),
        };
        self.apply_filter();
    }

    fn apply_filter(&mut self) {
        self.filter_caret = self.filter_caret.min(self.filter.len());
        let needle = self.filter.to_lowercase();
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, row)| needle.is_empty() || row.label.to_lowercase().contains(&needle))
            .map(|(i, _)| i)
            .collect();
        self.cursor = self.cursor.min(self.visible.len().saturating_sub(1));
    }

    fn selected(&self) -> Option<&Entry> {
        self.visible.get(self.cursor).map(|&i| &self.entries[i])
    }

    fn reload(&mut self, app: &App) -> Result<()> {
        self.config = app.load()?;
        self.rebuild();
        Ok(())
    }

    fn open(&mut self, app: &App) -> Result<()> {
        let Some(open) = self.selected().map(|row| row.open.clone()) else {
            return Ok(());
        };
        match open {
            Open::Section(section) => self.select_section(section),
            Open::Action(action) => self.screen = Screen::Confirm(action),
            Open::Restore => self.screen = Screen::Path(String::new()),
            Open::Mode(_) | Open::Accent(_) => {
                let mut next = self.theme;
                match open {
                    Open::Mode(mode) => next.mode = mode,
                    Open::Accent(preset) => next.preset = preset,
                    _ => unreachable!(),
                }
                if !app.dry {
                    next.save(&app.home)?;
                }
                self.theme = next;
                self.rebuild();
            }
            Open::Language(language) => {
                if !app.dry {
                    language.save(&app.home)?;
                }
                self.language = language;
                self.rebuild();
            }
            Open::None => {}
        }
        Ok(())
    }

    fn paste(&mut self, value: &str) {
        // Treat pasted content as a single field. A newline cannot submit an action.
        let text: String = value.chars().filter(|c| !c.is_control()).collect();
        match &mut self.screen {
            Screen::Filter => {
                self.filter.insert_str(self.filter_caret, &text);
                self.filter_caret += text.len();
                self.cursor = 0;
                self.apply_filter();
            }
            Screen::Identity(editor) => editor.paste(&text),
            Screen::Path(path) => path.push_str(&text),
            _ => {}
        }
    }

    fn key(&mut self, app: &App, key: KeyEvent, too_small: bool) -> Result<Effect> {
        use KeyCode::*;
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == Char('c') {
            return Ok(Effect::Quit);
        }
        if too_small {
            return Ok(if key.code == Char('q') {
                Effect::Quit
            } else {
                Effect::None
            });
        }
        match &mut self.screen {
            Screen::Filter => match key.code {
                Esc | Enter | Tab => self.screen = Screen::Browse,
                Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.filter.clear();
                    self.cursor = 0;
                    self.apply_filter();
                }
                Home => self.filter_caret = 0,
                End => self.filter_caret = self.filter.len(),
                Left | Right | Backspace | Delete => {
                    let prev = self.filter[..self.filter_caret]
                        .grapheme_indices(true)
                        .next_back()
                        .map_or(0, |(i, _)| i);
                    let next = self.filter_caret
                        + self.filter[self.filter_caret..]
                            .graphemes(true)
                            .next()
                            .map_or(0, str::len);
                    match key.code {
                        Left => self.filter_caret = prev,
                        Right => self.filter_caret = next,
                        Backspace => {
                            self.filter.replace_range(prev..self.filter_caret, "");
                            self.filter_caret = prev;
                        }
                        Delete => self.filter.replace_range(self.filter_caret..next, ""),
                        _ => unreachable!(),
                    }
                    if matches!(key.code, Backspace | Delete) {
                        self.cursor = 0;
                        self.apply_filter();
                    }
                }
                Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.paste(&c.to_string())
                }
                _ => {}
            },
            Screen::Identity(editor) => match editor.key(key) {
                EditorAction::Continue => {}
                EditorAction::Cancel => self.screen = Screen::Browse,
                EditorAction::Save => match editor.save(app) {
                    Ok((config, name)) if app.dry => {
                        let entry = serde_json::json!({ (&name): config.identities[&name] });
                        self.report(format!(
                            "{} · {}\n\n{}",
                            self.language.tr("Dry run"),
                            app.config_path().display(),
                            serde_json::to_string_pretty(&entry)?
                        ));
                    }
                    Ok((config, name)) => {
                        self.config = config;
                        self.filter.clear();
                        self.rebuild();
                        self.cursor = self
                            .entries
                            .iter()
                            .position(|row| row.label == name)
                            .unwrap_or(0);
                        self.screen = Screen::Browse;
                    }
                    Err(error) => editor.error = Some(format!("{error:#}")),
                },
            },
            Screen::Path(path) => match key.code {
                Esc => self.screen = Screen::Browse,
                Enter if !path.trim().is_empty() => {
                    self.screen = Screen::Confirm(Action::Restore(std::mem::take(path)))
                }
                Backspace => {
                    path.pop();
                }
                Char(c) if !c.is_control() => path.push(c),
                _ => {}
            },
            Screen::Confirm(action) => match key.code {
                Enter | Char('y') => return Ok(Effect::Run(action.clone())),
                Esc | Char('n') => self.screen = Screen::Browse,
                _ => {}
            },
            Screen::Result(_) => match key.code {
                Char('q') => return Ok(Effect::Quit),
                Esc | Enter => self.screen = Screen::Browse,
                Down | Char('j') => {
                    self.offset = self.offset.saturating_add(1).min(self.max_offset)
                }
                PageDown => self.offset = self.offset.saturating_add(10).min(self.max_offset),
                Up | Char('k') => self.offset = self.offset.saturating_sub(1),
                PageUp => self.offset = self.offset.saturating_sub(10),
                End => self.offset = self.max_offset,
                Home => self.offset = 0,
                _ => {}
            },
            Screen::Busy => {}
            Screen::Browse => match key.code {
                Char('q') => return Ok(Effect::Quit),
                Char(c @ ('m' | 'c' | 'l')) if self.section == 5 => {
                    let index = self.entries.iter().position(|entry| match entry.open {
                        Open::Mode(mode) => c == 'm' && self.theme.mode == mode,
                        Open::Accent(accent) => c == 'c' && self.theme.preset == accent,
                        Open::Language(language) => c == 'l' && self.language == language,
                        _ => false,
                    });
                    if let Some(index) = index {
                        self.cursor = index;
                    }
                }
                Tab | Right | Char('l') => self.select_section((self.section + 1) % SECTIONS.len()),
                BackTab | Left | Char('h') => {
                    self.select_section((self.section + SECTIONS.len() - 1) % SECTIONS.len())
                }
                Char(c @ '1'..='6') => self.select_section(c as usize - '1' as usize),
                Up | Char('k') => self.cursor = self.cursor.saturating_sub(1),
                Down | Char('j') => {
                    self.cursor = (self.cursor + 1).min(self.visible.len().saturating_sub(1))
                }
                Char('t') => self.select_section(5),
                Char('/') if self.section != 5 => self.screen = Screen::Filter,
                Esc if !self.filter.is_empty() => {
                    self.filter.clear();
                    self.apply_filter();
                }
                Esc if self.section == 5 => self.select_section(self.previous),
                Esc if self.section != 0 => self.select_section(0),
                Esc => return Ok(Effect::Quit),
                Home => self.cursor = 0,
                End => self.cursor = self.visible.len().saturating_sub(1),
                Char('r') => self.reload(app)?,
                Char('n') if self.section == 1 => {
                    self.screen = Screen::Identity(IdentityEditor::new(app, None))
                }
                Char('e') if self.section == 1 => {
                    if let Some(row) = self.selected()
                        && let Some(id) = self.config.identities.get(&row.label)
                    {
                        self.screen =
                            Screen::Identity(IdentityEditor::new(app, Some((&row.label, id))));
                    }
                }
                Char('s') if self.section == 2 => return Ok(Effect::Run(Action::Scan)),
                Char('a') if self.section == 2 => self.screen = Screen::Confirm(Action::Apply),
                Char('b') => self.screen = Screen::Confirm(Action::Backup("all")),
                Enter => self.open(app)?,
                _ => {}
            },
        }
        Ok(Effect::None)
    }
}

fn marker(on: bool) -> &'static str {
    if on { "●" } else { "○" }
}

enum Effect {
    None,
    Quit,
    Run(Action),
}

struct ScreenGuard;

impl ScreenGuard {
    fn enter() -> Result<Self> {
        terminal::enable_raw_mode()?;
        let guard = Self;
        execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
        Ok(guard)
    }
}

impl Drop for ScreenGuard {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            DisableBracketedPaste,
            LeaveAlternateScreen,
            Show
        );
        let _ = terminal::disable_raw_mode();
    }
}

pub fn run(app: &App) -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "TUI requires an interactive terminal"
    );
    let mut guard = ScreenGuard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut dashboard = Dashboard::new(app);
    let mut operation: Option<Operation> = None;
    loop {
        let size = terminal.draw(|f| view::draw(f, app, &mut dashboard))?.area;
        if let Some(current) = operation.as_mut() {
            let result = match current.result(dashboard.language) {
                Ok(Some(result)) => Some(result),
                Ok(None) => None,
                Err(e) => Some(format!("{e:#}")),
            };
            if let Some(mut result) = result {
                operation.take();
                if let Err(e) = dashboard.reload(app) {
                    result.push_str(&format!("\n{e:#}"));
                }
                dashboard.report(result);
                continue;
            }
            if !event::poll(Duration::from_millis(150))? {
                continue;
            }
        }
        let too_small = size.width < MIN_WIDTH || size.height < MIN_HEIGHT;
        let key = match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => key,
            Event::Paste(value) if !too_small => {
                dashboard.paste(&value);
                continue;
            }
            _ => continue,
        };
        match dashboard.key(app, key, too_small) {
            Err(e) => dashboard.report(format!("{e:#}")),
            Ok(Effect::None) => {}
            Ok(Effect::Quit) => return Ok(()),
            Ok(Effect::Run(action)) if action.interactive() => {
                drop(guard);
                let result = action.command(app).and_then(|mut cmd| Ok(cmd.status()?));
                println!(
                    "\n{}",
                    dashboard.language.tr("Press Enter to return to Warden.")
                );
                io::stdout().flush()?;
                io::stdin().read_line(&mut String::new())?;
                guard = ScreenGuard::enter()?;
                terminal.clear()?;
                let mut result = match result {
                    Ok(status) if status.success() => {
                        dashboard.language.tr("Command complete.").into()
                    }
                    Ok(status) => dashboard
                        .language
                        .tr("Command failed ({status}).")
                        .replace("{status}", &status.to_string()),
                    Err(e) => format!("{e:#}"),
                };
                if let Err(e) = dashboard.reload(app) {
                    result.push_str(&format!("\n{e:#}"));
                }
                dashboard.report(result);
            }
            Ok(Effect::Run(action)) => match action.command(app).and_then(Operation::start) {
                Ok(child) => {
                    operation = Some(child);
                    dashboard.screen = Screen::Busy;
                }
                Err(e) => dashboard.report(format!("{e:#}")),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_search_at_grapheme_boundaries() {
        let home = tempfile::tempdir().unwrap();
        let app = App {
            home: home.path().into(),
            config_file: None,
            dry: true,
            no_color: false,
        };
        let mut model = Dashboard::new(&app);
        model.select_section(2);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        model.key(&app, key(KeyCode::Char('/')), false).unwrap();
        model.paste("甲e\u{301}乙");
        model.key(&app, key(KeyCode::Left), false).unwrap();
        model.key(&app, key(KeyCode::Backspace), false).unwrap();
        model.paste("中");
        assert_eq!(model.filter, "甲中乙");
        model.key(&app, key(KeyCode::Delete), false).unwrap();
        assert_eq!(model.filter, "甲中");
        model.key(&app, key(KeyCode::Tab), false).unwrap();
        model.key(&app, key(KeyCode::Esc), false).unwrap();
        assert!(model.filter.is_empty());
        assert_eq!(model.filter_caret, 0);
    }

    #[test]
    fn reset_filter_on_section_change_and_guard_hidden_actions() {
        let dir = tempfile::tempdir().unwrap();
        let app = App {
            home: dir.path().into(),
            config_file: None,
            dry: true,
            no_color: false,
        };
        let mut model = Dashboard::new(&app);
        model.language = Language::ALL[1];
        model.rebuild();
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        model.key(&app, key(KeyCode::Char('/')), false).unwrap();
        model.paste("packages\n");
        model.key(&app, key(KeyCode::Enter), false).unwrap();
        model.key(&app, key(KeyCode::Enter), false).unwrap();
        assert_eq!(model.section, 2);
        assert!(model.filter.is_empty());
        assert!(matches!(
            model.key(&app, key(KeyCode::Char('a')), true).unwrap(),
            Effect::None
        ));
        assert!(matches!(model.screen, Screen::Browse));
        model.key(&app, key(KeyCode::Char('t')), false).unwrap();
        model.cursor = 2;
        model.open(&app).unwrap();
        assert_eq!(model.theme.mode, "light");
        model.key(&app, key(KeyCode::Char('c')), false).unwrap();
        assert!(matches!(
            model.selected().unwrap().open,
            Open::Accent("blue")
        ));
        model.key(&app, key(KeyCode::Char('m')), false).unwrap();
        assert!(matches!(
            model.selected().unwrap().open,
            Open::Mode("light")
        ));
        assert!(!dir.path().join(".warden").exists());
        model.key(&app, key(KeyCode::Esc), false).unwrap();
        assert_eq!(model.section, 2);
        model.key(&app, key(KeyCode::Esc), false).unwrap();
        assert_eq!(model.section, 0);
        assert_eq!(model.selected().unwrap().label, "Browse packages");
    }
}

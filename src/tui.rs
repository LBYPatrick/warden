//! Interactive terminal dashboard for the same commands as the CLI.
mod commands;
mod identity_editor;
mod input;
mod language;
mod operation;
mod package_search;
mod settings;
mod terminal_input;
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
use input::Hit;
use ratatui::{Terminal, backend::CrosstermBackend, layout::Rect};

use crate::{App, Config};
use identity_editor::{EditorAction, IdentityEditor};
use language::Language;
use operation::{Action, Operation};
use theme::Theme;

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
    None,
}

struct Entry {
    label: String,
    source: Option<String>,
    detail: String,
    open: Open,
}

impl Entry {
    fn new(label: impl Into<String>, detail: impl Into<String>, open: Open) -> Self {
        Self {
            label: label.into(),
            source: None,
            detail: detail.into(),
            open,
        }
    }
    fn package(name: &str, source: String, detail: String) -> Self {
        Self {
            label: name.into(),
            source: Some(source),
            detail,
            open: Open::None,
        }
    }

    fn matches(&self, needle: &str) -> bool {
        if needle.is_empty() || self.label.to_lowercase().contains(needle) {
            return true;
        }
        self.source.as_ref().is_some_and(|source| {
            format!("{source} / {}", self.label)
                .to_lowercase()
                .contains(needle)
        })
    }
}

enum Screen {
    Browse,
    Filter,
    Commands,
    Help(String),
    Path(String, usize),
    Identity(IdentityEditor),
    Confirm(Action),
    Busy,
    Result(String),
}

struct Dashboard {
    config: Config,
    theme: Theme,
    language: Language,
    settings: settings::Settings,
    section: usize,
    previous: usize,
    section_cursors: [usize; SECTIONS.len()],
    section_filters: [String; SECTIONS.len()],
    section_offsets: [u16; SECTIONS.len()],
    entries: Vec<Entry>,
    visible: Vec<usize>,
    cursor: usize,
    filter: String,
    filter_caret: usize,
    screen: Screen,
    commands: commands::Commands,
    footer_page: usize,
    hits: Vec<(Rect, Hit)>,
    accept: bool,
    page_size: usize,
    compact_width: bool,
    show_details: bool,
    detail_offset: u16,
    max_detail_offset: u16,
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
            settings: settings::Settings::default(),
            section: 0,
            previous: 0,
            section_cursors: [0; SECTIONS.len()],
            section_filters: std::array::from_fn(|_| String::new()),
            section_offsets: [0; SECTIONS.len()],
            entries: vec![],
            visible: vec![],
            cursor: 0,
            filter: String::new(),
            filter_caret: 0,
            screen: Screen::Browse,
            commands: commands::Commands::default(),
            footer_page: 0,
            hits: Vec::new(),
            accept: false,
            page_size: 1,
            compact_width: false,
            show_details: false,
            detail_offset: 0,
            max_detail_offset: 0,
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
        self.section_cursors[self.section] = self.cursor;
        self.section_filters[self.section] = std::mem::take(&mut self.filter);
        self.section_offsets[self.section] = self.detail_offset;
        self.filter = std::mem::take(&mut self.section_filters[section]);
        self.filter_caret = self.filter.len();
        if section == 5 {
            self.settings = settings::Settings::default();
        }
        self.show_details = false;
        self.detail_offset = self.section_offsets[section];
        self.section = section;
        self.cursor = self.section_cursors[section];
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
                            list.push(Entry::package(
                                package,
                                format!("{manager} / {kind}"),
                                format!("{}\n{manager}\n\n{}\n{kind}", tr("Manager"), tr("Type")),
                            ));
                        }
                    }
                }
                for tool in &self.config.tools {
                    list.push(Entry::package(
                        tool,
                        tr("tool").into(),
                        tr("Developer tool").into(),
                    ));
                }
                list.sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.source.cmp(&b.source)));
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
            _ => Vec::new(),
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
            .filter(|(_, row)| row.matches(&needle))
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

    fn open(&mut self) {
        let Some(open) = self.selected().map(|row| row.open.clone()) else {
            return;
        };
        match open {
            Open::Section(section) => self.select_section(section),
            Open::Action(action) => self.confirm(action),
            Open::Restore => self.screen = Screen::Path(String::new(), 0),
            Open::None => {}
        }
    }

    fn paste(&mut self, value: &str) {
        // Treat pasted content as a single field. A newline cannot submit an action.
        let text: String = value.chars().filter(|c| !c.is_control()).collect();
        match &mut self.screen {
            Screen::Commands => self.commands.paste(&text),
            Screen::Filter => {
                self.filter.insert_str(self.filter_caret, &text);
                self.filter_caret += text.len();
                self.cursor = 0;
                self.apply_filter();
            }
            Screen::Identity(editor) => editor.paste(&text),
            Screen::Path(path, caret) => {
                path.insert_str(*caret, &text);
                *caret += text.len();
            }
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
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if key.code == F(6) {
            self.footer_page = self.footer_page.wrapping_add(1);
            return Ok(Effect::None);
        }
        self.footer_page = 0;
        if self.section == 5 && matches!(self.screen, Screen::Browse) && self.settings.confirming()
        {
            self.settings_key(app, key)?;
            return Ok(Effect::None);
        }
        if matches!(
            self.screen,
            Screen::Browse
                | Screen::Filter
                | Screen::Commands
                | Screen::Result(_)
                | Screen::Help(_)
        ) && ctrl
        {
            match key.code {
                Char(c @ '1'..='6') => {
                    self.select_section(c as usize - '1' as usize);
                    return Ok(Effect::None);
                }
                Char('p') => {
                    if matches!(self.screen, Screen::Commands) {
                        self.screen = Screen::Browse;
                    } else {
                        self.open_commands();
                    }
                    return Ok(Effect::None);
                }
                _ => {}
            }
        }
        if matches!(self.screen, Screen::Browse) && key.code == Char('?') && !ctrl {
            self.offset = 0;
            self.screen = Screen::Help(view::key_reference(self));
            return Ok(Effect::None);
        }
        if matches!(self.screen, Screen::Browse) && self.section == 5 {
            if let Char(c @ '1'..='6') = key.code
                && key.modifiers.is_empty()
            {
                self.select_section(c as usize - '1' as usize);
                return Ok(Effect::None);
            }
            self.settings_key(app, key)?;
            return Ok(Effect::None);
        }
        match &mut self.screen {
            Screen::Commands => return self.command_key(app, key),
            Screen::Filter => {
                if matches!(key.code, Esc | Enter | Tab) {
                    self.screen = Screen::Browse;
                } else if input::edit(&mut self.filter, &mut self.filter_caret, key) {
                    self.cursor = 0;
                    self.detail_offset = 0;
                    self.apply_filter();
                }
            }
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
            Screen::Path(path, caret) => match key.code {
                Esc => self.screen = Screen::Browse,
                Enter if !path.trim().is_empty() => {
                    let path = std::mem::take(path);
                    self.confirm(Action::Restore(path));
                }
                _ => {
                    input::edit(path, caret, key);
                }
            },
            Screen::Confirm(action) => match key.code {
                Left | Right | Tab | BackTab => self.accept = !self.accept,
                Enter if self.accept => return Ok(Effect::Run(action.clone())),
                Enter => self.screen = Screen::Browse,
                Up | Char('k') => self.offset = self.offset.saturating_sub(1),
                Down | Char('j') => {
                    self.offset = self.offset.saturating_add(1).min(self.max_offset)
                }
                PageUp => self.offset = self.offset.saturating_sub(self.page_size as u16),
                PageDown => {
                    self.offset = self
                        .offset
                        .saturating_add(self.page_size as u16)
                        .min(self.max_offset)
                }
                Esc | Char('n') => self.screen = Screen::Browse,
                _ => {}
            },
            Screen::Result(_) | Screen::Help(_) => match key.code {
                Char('q') => return Ok(Effect::Quit),
                Esc | Enter => self.screen = Screen::Browse,
                Down | Char('j') => {
                    self.offset = self.offset.saturating_add(1).min(self.max_offset)
                }
                PageDown => {
                    self.offset = self
                        .offset
                        .saturating_add(self.page_size as u16)
                        .min(self.max_offset)
                }
                Up | Char('k') => self.offset = self.offset.saturating_sub(1),
                PageUp => self.offset = self.offset.saturating_sub(self.page_size as u16),
                End => self.offset = self.max_offset,
                Home => self.offset = 0,
                _ => {}
            },
            Screen::Busy => {}
            Screen::Browse => match key.code {
                Char('q') => return Ok(Effect::Quit),
                Char('u') if ctrl => {
                    self.filter.clear();
                    self.cursor = 0;
                    self.apply_filter();
                }
                Char('b') if ctrl => {
                    if self.show_details {
                        self.show_details = false;
                    } else if self.section != 0 {
                        self.select_section(0);
                    }
                }
                Char(_) if ctrl || key.modifiers.contains(KeyModifiers::ALT) => {}
                Char('v') | Right if self.compact_width && matches!(self.section, 1..=4) => {
                    self.show_details = !self.show_details
                }
                Esc | Left if self.show_details => self.show_details = false,
                Up | Down | PageUp | PageDown | Home | End if self.show_details => {
                    self.scroll_detail(key.code)
                }
                Tab | Right | Char('l') => self.select_section((self.section + 1) % SECTIONS.len()),
                BackTab | Left | Char('h') => {
                    self.select_section((self.section + SECTIONS.len() - 1) % SECTIONS.len())
                }
                Char(c @ '1'..='6') => self.select_section(c as usize - '1' as usize),
                Up | Char('k') => self.move_rows(-1),
                Down | Char('j') => self.move_rows(1),
                PageDown => self.move_rows(self.page_size as isize),
                PageUp => self.move_rows(-(self.page_size as isize)),
                Char('n') if self.section == 2 => self.move_rows(self.page_size as isize),
                Char('p') if self.section == 2 => self.move_rows(-(self.page_size as isize)),
                Char('t') => self.select_section(5),
                Char('/') if self.section != 5 => {
                    self.screen = Screen::Filter;
                    self.filter_caret = self.filter.len();
                    self.show_details = false;
                }
                Esc if !self.filter.is_empty() => {
                    self.filter.clear();
                    self.apply_filter();
                }
                Esc if self.section == 5 => self.select_section(self.previous),
                Esc if self.section != 0 => self.select_section(0),
                Esc => return Ok(Effect::Quit),
                Home => self.move_rows(isize::MIN),
                End => self.move_rows(isize::MAX),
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
                Char('a') if self.section == 2 => self.confirm(Action::Apply),
                Char('b') => self.confirm(Action::Backup("all")),
                Enter => self.open(),
                _ => {}
            },
        }
        Ok(Effect::None)
    }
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
        let mut out = io::stdout();
        execute!(
            out,
            EnterAlternateScreen,
            event::EnableMouseCapture,
            EnableBracketedPaste
        )?;
        // Request distinct modified keys in xterm and Kitty-compatible terminals.
        out.write_all(b"\x1b[>4;2m\x1b[>1u")?;
        out.flush()?;
        Ok(guard)
    }
}

impl Drop for ScreenGuard {
    fn drop(&mut self) {
        let mut out = io::stdout();
        let _ = out.write_all(b"\x1b[<u\x1b[>4;0m");
        let _ = execute!(
            out,
            event::DisableMouseCapture,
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
    // The dashboard renders monochrome with grayscale cells. Keep those shades in the terminal output.
    crossterm::style::force_color_output(true);
    let mut guard = ScreenGuard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut dashboard = Dashboard::new(app);
    let mut input = terminal_input::Input::new()?;
    io::stdout().write_all(b"\x1b]11;?\x07")?;
    io::stdout().flush()?;
    let mut operation: Option<Operation> = None;
    let mut redraw = true;
    let mut size = terminal.size()?;
    loop {
        if let Some(light) = input.background_light.take() {
            theme::set_terminal_light(light);
            redraw = true;
        }
        let current_size = terminal.size()?;
        if redraw || current_size != size {
            terminal.draw(|f| view::draw(f, app, &mut dashboard))?;
            size = current_size;
        }
        redraw = true;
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
        }
        let too_small = size.width < MIN_WIDTH || size.height < MIN_HEIGHT;
        let Some(event) = input.next(Duration::from_millis(150))? else {
            redraw = false;
            continue;
        };
        let result = match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                dashboard.key(app, key, too_small)
            }
            Event::Mouse(event) if !too_small => dashboard.mouse(app, event),
            Event::Paste(value) if !too_small => {
                dashboard.paste(&value);
                continue;
            }
            _ => continue,
        };
        match result {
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
        assert_eq!(model.section, 5);
        assert!(!dir.path().join(".warden").exists());
        model.key(&app, key(KeyCode::Esc), false).unwrap();
        assert_eq!(model.section, 2);
        model.key(&app, key(KeyCode::Esc), false).unwrap();
        assert_eq!(model.section, 0);
        assert_eq!(model.selected().unwrap().label, "Browse packages");
    }
}

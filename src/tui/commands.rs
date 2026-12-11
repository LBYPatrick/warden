use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame,
    layout::Rect,
    style::Modifier,
    widgets::{Block, BorderType, Borders, Clear, Paragraph},
};
use unicode_width::UnicodeWidthStr;

use super::{
    Action, App, Dashboard, Effect, Hit, IdentityEditor, Language, SECTIONS, Screen, input,
    theme::Styles,
};

#[derive(Clone, Copy)]
enum Command {
    Section(usize),
    NewIdentity,
    Backup,
    Restore,
    Scan,
    Reload,
    Quit,
}

impl Command {
    fn label(self) -> &'static str {
        match self {
            Self::Section(index) => SECTIONS[index],
            Self::NewIdentity => "Add identity",
            Self::Backup => "Create a backup",
            Self::Restore => "Restore an archive",
            Self::Scan => "Scan",
            Self::Reload => "Reload",
            Self::Quit => "Quit",
        }
    }
}

#[derive(Default)]
pub(super) struct Commands {
    query: String,
    caret: usize,
    pub(super) cursor: usize,
}

impl Commands {
    fn matches(&self, language: Language) -> Vec<Command> {
        let needle = self.query.to_lowercase();
        (0..SECTIONS.len())
            .map(Command::Section)
            .chain([
                Command::NewIdentity,
                Command::Backup,
                Command::Restore,
                Command::Scan,
                Command::Reload,
                Command::Quit,
            ])
            .filter(|command| {
                let label = command.label();
                label.to_lowercase().contains(&needle)
                    || language.tr(label).to_lowercase().contains(&needle)
            })
            .collect()
    }

    pub(super) fn move_selection(&mut self, offset: isize, language: Language) {
        self.cursor = self
            .cursor
            .saturating_add_signed(offset)
            .min(self.matches(language).len().saturating_sub(1));
    }

    pub(super) fn paste(&mut self, text: &str) {
        self.query.insert_str(self.caret, text);
        self.caret += text.len();
        self.cursor = 0;
    }
}

impl Dashboard {
    pub(super) fn open_commands(&mut self) {
        self.commands = Commands::default();
        self.screen = Screen::Commands;
    }

    pub(super) fn command_key(&mut self, app: &App, key: KeyEvent) -> Result<Effect> {
        use KeyCode::*;
        match key.code {
            Esc => self.screen = Screen::Browse,
            Up => self.commands.move_selection(-1, self.language),
            Down => self.commands.move_selection(1, self.language),
            Enter => return self.run_command(app),
            _ if input::edit(&mut self.commands.query, &mut self.commands.caret, key) => {
                self.commands.cursor = 0
            }
            _ => {}
        }
        Ok(Effect::None)
    }

    pub(super) fn run_command(&mut self, app: &App) -> Result<Effect> {
        let matches = self.commands.matches(self.language);
        let Some(command) = matches.get(self.commands.cursor).copied() else {
            return Ok(Effect::None);
        };
        self.screen = Screen::Browse;
        match command {
            Command::Section(section) => self.select_section(section),
            Command::NewIdentity => {
                self.select_section(1);
                self.screen = Screen::Identity(IdentityEditor::new(app, None));
            }
            Command::Backup => self.confirm(Action::Backup("all")),
            Command::Restore => self.screen = Screen::Path(String::new(), 0),
            Command::Scan => return Ok(Effect::Run(Action::Scan)),
            Command::Reload => self.reload(app)?,
            Command::Quit => return Ok(Effect::Quit),
        }
        Ok(Effect::None)
    }
}

pub(super) fn draw(frame: &mut Frame, area: Rect, dashboard: &mut Dashboard, styles: &Styles) {
    let width = area.width.saturating_sub(6).min(76);
    let height = area.height.saturating_sub(4).clamp(6, 18);
    let panel = Rect::new(area.x + (area.width - width) / 2, area.y + 2, width, height);
    frame.render_widget(Clear, panel);
    frame.render_widget(
        Block::default()
            .style(styles.bar)
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(styles.border),
        panel,
    );
    let lang = dashboard.language;
    let commands = &dashboard.commands;
    let field = Rect::new(panel.x + 2, panel.y + 1, width - 4, 3);
    frame.render_widget(
        Paragraph::new("─".repeat(usize::from(field.width))).style(styles.key),
        Rect::new(field.x, field.y + 2, field.width, 1),
    );
    let inner = Rect::new(field.x + 3, field.y + 1, field.width - 5, 1);
    let before = &commands.query[..commands.caret];
    let shift = before
        .width()
        .saturating_sub(usize::from(inner.width.saturating_sub(1)));
    let label = if commands.query.is_empty() {
        lang.tr("Search for commands…")
    } else {
        &commands.query
    };
    frame.render_widget(
        Paragraph::new(label)
            .style(if commands.query.is_empty() {
                styles.muted
            } else {
                styles.bar
            })
            .scroll((0, shift.min(u16::MAX as usize) as u16)),
        inner,
    );
    frame.buffer_mut()[(inner.x + (before.width() - shift) as u16, inner.y)]
        .set_style(styles.bar.add_modifier(Modifier::REVERSED));
    let list = commands.matches(lang);
    let detail = list.get(commands.cursor).and_then(|command| match command {
        Command::Section(0) => Some("Your environment"),
        Command::Section(1) => Some("Inspect or switch your global Git identity."),
        Command::Section(2) => Some("Inspect the saved packages and tools."),
        Command::Section(3) => Some("Save Git identities, SSH files, and packages."),
        Command::Backup => Some("Save the identities, SSH files, and package list in an archive."),
        Command::Restore => Some("Merge the archive with the local configuration."),
        Command::Scan => Some("Save the installed packages and tools."),
        Command::NewIdentity => Some("Git identities"),
        _ => None,
    });
    if let Some(detail) = detail {
        frame.render_widget(
            Paragraph::new(lang.tr(detail)).style(styles.muted),
            Rect::new(panel.x + 3, panel.bottom() - 2, width - 6, 1),
        );
    }
    let visible = usize::from(height.saturating_sub(7).max(1));
    let start = (commands.cursor + 1).saturating_sub(visible);
    let y = panel.y + 5;
    if list.is_empty() {
        frame.render_widget(
            Paragraph::new(lang.tr("No matching results.")).style(styles.muted),
            Rect::new(panel.x + 3, y, width - 6, 1),
        );
    }
    for (index, command) in list.iter().enumerate().skip(start).take(visible) {
        let selected = index == commands.cursor;
        let row = Rect::new(panel.x + 3, y + (index - start) as u16, width - 6, 1);
        frame.render_widget(
            Paragraph::new(format!(
                "{} {}",
                if selected { "›" } else { " " },
                lang.tr(command.label())
            ))
            .style(if selected {
                styles.selected
            } else {
                styles.base
            }),
            row,
        );
        dashboard.hits.push((row, Hit::Command(index)));
    }
}

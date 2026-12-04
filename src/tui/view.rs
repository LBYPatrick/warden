use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, List, ListItem, Paragraph, Wrap},
};

use super::{Dashboard, MIN_HEIGHT, MIN_WIDTH, SECTIONS, Screen};
use crate::App;

pub(super) fn draw(frame: &mut Frame, app: &App, dashboard: &mut Dashboard) {
    let area = frame.area();
    let style = dashboard.theme.styles(app.no_color);
    frame.render_widget(Block::default().style(style.base), area);
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        frame.render_widget(
            Paragraph::new("Warden · Enlarge the terminal to 38 × 12. Press q to quit.")
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let header_line = Line::from(vec![
        Span::styled(format!(" Warden v{}", crate::VERSION.trim()), style.heading),
        Span::raw(format!("  /  {}", SECTIONS[dashboard.section])),
        Span::styled(if app.dry { "   DRY RUN" } else { "" }, style.heading),
    ]);
    frame.render_widget(Paragraph::new(header_line).style(style.bar), header);
    let body = body.inner(Margin {
        horizontal: 1,
        vertical: 1,
    });
    let pane = if area.width >= 78 {
        let [side, pane] = Layout::horizontal([
            Constraint::Length((area.width / 4).min(26)),
            Constraint::Min(1),
        ])
        .areas(body);
        let [title, links] =
            Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).areas(side);
        frame.render_widget(Paragraph::new(" Workspace").style(style.heading), title);
        let labels = SECTIONS.iter().enumerate().map(|(i, tab)| {
            let (prefix, style) = if i == dashboard.section {
                ("›", style.selected)
            } else {
                (" ", style.base)
            };
            ListItem::new(format!("{prefix} {}  {tab}", i + 1)).style(style)
        });
        frame.render_widget(List::new(labels), links);
        pane
    } else {
        body
    };
    let box_widget = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .title(Span::styled(
            format!(" {} ", SECTIONS[dashboard.section]),
            style.heading,
        ));
    let inner = box_widget.inner(pane).inner(Margin {
        horizontal: 1,
        vertical: 0,
    });
    frame.render_widget(box_widget, pane);
    let help = match &dashboard.screen {
        Screen::Busy => {
            frame.render_widget(Paragraph::new("Command in progress…"), inner);
            "Ctrl+C Cancel and quit"
        }
        Screen::Confirm(action) => {
            let mode = if app.dry {
                "\n\nDry run is active."
            } else {
                ""
            };
            frame.render_widget(
                Paragraph::new(format!("Review action\n\n{}{mode}", action.description()))
                    .wrap(Wrap { trim: false }),
                inner,
            );
            "Enter Proceed   Esc Cancel"
        }
        Screen::Path(path) => {
            frame.render_widget(
                Paragraph::new(format!("Archive path\n\n› {path}▏")).wrap(Wrap { trim: false }),
                inner,
            );
            "Enter Review   Esc Cancel"
        }
        Screen::Result(result) => {
            let paragraph = Paragraph::new(result.as_str()).wrap(Wrap { trim: false });
            dashboard.max_offset = paragraph
                .line_count(inner.width)
                .saturating_sub(inner.height as usize)
                .min(u16::MAX as usize) as u16;
            dashboard.offset = dashboard.offset.min(dashboard.max_offset);
            frame.render_widget(paragraph.scroll((dashboard.offset, 0)), inner);
            "↑↓ Scroll   Enter Back   q Quit"
        }
        Screen::Browse | Screen::Filter => {
            let [subtitle, rows, status] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Min(1),
                Constraint::Length(1),
            ])
            .areas(inner);
            let config = app.config_path();
            let path = config
                .strip_prefix(&app.home)
                .map(|p| format!("~/{}", p.display()))
                .unwrap_or_else(|_| config.display().to_string());
            frame.render_widget(Paragraph::new(path), subtitle);
            let (list, details) = if area.width >= 110 {
                let [list, details] =
                    Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
                        .areas(rows);
                (list, Some(details))
            } else {
                (rows, None)
            };
            let start = (dashboard.cursor + 1).saturating_sub(list.height as usize);
            let items = dashboard
                .visible
                .iter()
                .enumerate()
                .skip(start)
                .take(list.height as usize)
                .map(|(position, &i)| {
                    let row = &dashboard.entries[i];
                    let (prefix, style) = if position == dashboard.cursor {
                        ("› ", style.selected)
                    } else {
                        ("  ", style.base)
                    };
                    ListItem::new(format!("{prefix}{}", row.label)).style(style)
                });
            if dashboard.visible.is_empty() {
                let message = if !dashboard.filter.is_empty() {
                    "No matching entries."
                } else if dashboard.section == 2 {
                    "Press s to scan installed packages."
                } else {
                    "No entries."
                };
                frame.render_widget(Paragraph::new(message).wrap(Wrap { trim: true }), list);
            } else {
                frame.render_widget(List::new(items), list);
            }
            if let (Some(details), Some(entry)) = (details, dashboard.selected()) {
                let lines = if dashboard.section == 0 {
                    format!(
                        "{} identities\n{} package managers\n{} developer tools\n\n{}",
                        dashboard.config.identities.len(),
                        dashboard.config.packages.len(),
                        dashboard.config.tools.len(),
                        entry.detail
                    )
                } else {
                    entry.detail.clone()
                };
                let block = Block::default().borders(Borders::LEFT);
                let rect = block.inner(details).inner(Margin {
                    horizontal: 1,
                    vertical: 0,
                });
                frame.render_widget(block, details);
                frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), rect);
            }
            let filtering = matches!(dashboard.screen, Screen::Filter);
            let status_text = if filtering || !dashboard.filter.is_empty() {
                format!(
                    "Filter · {}{}",
                    dashboard.filter,
                    if filtering { "▏" } else { "" }
                )
            } else if dashboard.section == 5 {
                format!(
                    "{} mode · {} accent",
                    dashboard.theme.mode, dashboard.theme.preset
                )
            } else if dashboard.section == 1 {
                dashboard
                    .selected()
                    .and_then(|row| dashboard.config.identities.get(&row.label))
                    .map(|id| {
                        format!(
                            "{} <{}>",
                            id.get("name").map(String::as_str).unwrap_or(""),
                            id.get("email").map(String::as_str).unwrap_or("")
                        )
                    })
                    .unwrap_or_default()
            } else {
                String::new()
            };
            frame.render_widget(Paragraph::new(status_text), status);
            if filtering {
                "Enter Done   Esc Back"
            } else if dashboard.section == 5 {
                "Enter Select   ↑↓ Move   Esc Back   q Quit"
            } else if dashboard.section == 2 {
                "s Scan   a Apply   / Filter   Tab Sections   q Quit"
            } else {
                "Enter Open   / Filter   Tab Sections   t Theme   r Refresh   q Quit"
            }
        }
    };
    frame.render_widget(Paragraph::new(format!(" {help}")).style(style.bar), footer);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    #[test]
    fn responsive_clear_and_monochrome_frames() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App {
            home: dir.path().into(),
            config_file: None,
            dry: true,
            no_color: false,
        };
        let mut model = Dashboard::new(&app);
        for (w, h) in [(120, 36), (78, 24), (38, 12), (20, 8), (1, 1)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            for i in 0..SECTIONS.len() {
                model.select_section(i);
                terminal.draw(|f| draw(f, &app, &mut model)).unwrap();
                for cell in terminal.backend().buffer().content.iter() {
                    assert_eq!(cell.bg, Color::Reset);
                }
            }
        }
        app.no_color = true;
        model.theme.mode = "dark";
        let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
        terminal.draw(|f| draw(f, &app, &mut model)).unwrap();
        for cell in terminal.backend().buffer().content.iter() {
            assert_eq!((cell.fg, cell.bg), (Color::Reset, Color::Reset));
        }
    }
}

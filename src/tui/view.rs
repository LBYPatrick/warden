use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Rect},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap},
};

use super::{Dashboard, MIN_HEIGHT, MIN_WIDTH, SECTIONS, Screen, theme::Styles};
use crate::App;

fn row(area: Rect, y: u16) -> Rect {
    Rect::new(
        area.x,
        area.y + y.min(area.height),
        area.width,
        u16::from(y < area.height),
    )
}

fn section(frame: &mut Frame, area: Rect, label: &str, style: &Styles) {
    frame.render_widget(
        Line::styled("─".repeat(area.width as usize), style.border),
        area,
    );
    frame.render_widget(Line::styled(format!("{label}  "), style.heading), area);
}

fn columns(area: Rect, left: u16, gap: u16) -> (Rect, Rect) {
    let [list, _, detail] = Layout::horizontal([
        Constraint::Length(left),
        Constraint::Length(gap),
        Constraint::Min(0),
    ])
    .areas(area);
    (list, detail)
}

fn short_path(app: &App) -> String {
    let path = app.config_path();
    path.strip_prefix(&app.home)
        .map(|p| format!("~/{}", p.display()))
        .unwrap_or_else(|_| path.display().to_string())
}

fn header(frame: &mut Frame, area: Rect, app: &App, dashboard: &Dashboard, style: &Styles) {
    let title = row(area, 0);
    let status = if app.dry {
        "Dry run"
    } else {
        crate::VERSION.trim()
    };
    frame.render_widget(
        Line::styled(
            format!("Warden  /  {}", SECTIONS[dashboard.section]),
            style.heading,
        ),
        title,
    );
    frame.render_widget(
        Line::styled(status, if app.dry { style.heading } else { style.muted }).right_aligned(),
        title,
    );

    let full_width: usize = SECTIONS.iter().map(|s| s.len() + 5).sum();
    let compact = full_width > area.width as usize;
    let mut tabs = Vec::new();
    for (n, section) in SECTIONS.iter().enumerate() {
        let active = n == dashboard.section;
        let title = if !compact || active {
            format!(" {} {section} ", n + 1)
        } else {
            format!(" {} ", n + 1)
        };
        tabs.push(Span::styled(
            title,
            if active { style.selected } else { style.muted },
        ));
        tabs.push(Span::raw(" "));
    }
    frame.render_widget(Line::from(tabs), row(area, 1));
}

fn entry_row(frame: &mut Frame, area: Rect, text: &str, active: bool, style: &Styles) {
    let prefix = if active { "› " } else { "  " };
    frame.render_widget(
        Paragraph::new(format!("{prefix}{text}")).style(if active {
            style.selected
        } else {
            style.base
        }),
        area,
    );
}

fn home(frame: &mut Frame, area: Rect, app: &App, dashboard: &Dashboard, style: &Styles) {
    let wide = area.width >= 86;
    let (left, right) = if wide {
        columns(area, (area.width - 6) / 2, 6)
    } else {
        (area, Rect::default())
    };
    let tall = area.height >= 22;
    frame.render_widget(
        Line::styled("Your environment", style.heading),
        row(area, 0),
    );
    frame.render_widget(Line::styled(short_path(app), style.muted), row(area, 1));
    section(frame, row(left, 3), "WORKSPACE", style);
    let pitch = if tall { 3 } else { 1 };
    let first = if tall { 5 } else { 4 };
    for (i, entry) in dashboard.entries.iter().enumerate() {
        let y = if i < 2 {
            first + i as u16 * pitch
        } else {
            first + 2 * pitch + 2 + (i as u16 - 2)
        };
        if i == 2 {
            section(frame, row(left, y - 1), "ARCHIVES", style);
        }
        entry_row(
            frame,
            row(left, y),
            &entry.label,
            i == dashboard.cursor,
            style,
        );
        if i < 2 && tall {
            frame.render_widget(
                Line::styled(format!("  {}", entry.detail), style.muted),
                row(left, y + 1),
            );
        }
    }
    if wide {
        section(frame, row(right, 3), "CONFIGURATION", style);
        for (i, (label, count)) in [
            ("Git identities", dashboard.config.identities.len()),
            ("Package managers", dashboard.config.packages.len()),
            ("Developer tools", dashboard.config.tools.len()),
        ]
        .into_iter()
        .enumerate()
        {
            frame.render_widget(
                Line::from(vec![
                    Span::styled(format!("{count:>3}  "), style.heading),
                    Span::styled(label, style.muted),
                ]),
                row(right, first + i as u16),
            );
        }
    }
}

fn browser(frame: &mut Frame, area: Rect, dashboard: &Dashboard, style: &Styles) {
    let wide = area.width >= 72;
    let (list, details) = if wide {
        let left = if matches!(dashboard.section, 1 | 2) {
            (u32::from(area.width) * 2 / 5).clamp(28, 52) as u16
        } else {
            area.width.min(34)
        };
        columns(area, left, 3)
    } else {
        (area, Rect::default())
    };
    section(frame, row(list, 0), SECTIONS[dashboard.section], style);
    let filtering = matches!(dashboard.screen, Screen::Filter) || !dashboard.filter.is_empty();
    let subtitle = if filtering {
        format!(
            "Filter · {}{}",
            dashboard.filter,
            if matches!(dashboard.screen, Screen::Filter) {
                "▏"
            } else {
                ""
            }
        )
    } else if dashboard.section == 5 {
        format!(
            "{} mode · {} accent",
            dashboard.theme.mode, dashboard.theme.preset
        )
    } else {
        let count = dashboard.visible.len();
        format!("{count} {}", if count == 1 { "entry" } else { "entries" })
    };
    frame.render_widget(
        Line::styled(
            subtitle,
            if filtering {
                style.heading
            } else {
                style.muted
            },
        ),
        row(list, 1),
    );
    let body_start = if area.height >= 8 { 3 } else { 2 };
    let compact_preview = !wide && dashboard.selected().is_some();
    let capacity = list
        .height
        .saturating_sub(body_start + if compact_preview { 2 } else { 0 });
    let start = (dashboard.cursor + 1).saturating_sub(usize::from(capacity));
    for (offset, &index) in dashboard
        .visible
        .iter()
        .skip(start)
        .take(usize::from(capacity))
        .enumerate()
    {
        entry_row(
            frame,
            row(list, body_start + offset as u16),
            &dashboard.entries[index].label,
            start + offset == dashboard.cursor,
            style,
        );
    }
    if dashboard.visible.is_empty() {
        let message = if filtering {
            "No matching entries."
        } else if dashboard.section == 2 {
            "Press s to scan packages."
        } else {
            "No entries."
        };
        frame.render_widget(Line::styled(message, style.muted), row(list, body_start));
    }
    if wide {
        let divider = Rect::new(details.x - 2, area.y, 1, area.height);
        frame.render_widget(
            Block::default()
                .borders(Borders::LEFT)
                .border_style(style.border),
            divider,
        );
        section(frame, row(details, 0), "DETAILS", style);
        if let Some(entry) = dashboard.selected() {
            let detail = Paragraph::new(
                vec![
                    Line::styled(entry.label.as_str(), style.heading),
                    Line::raw(""),
                ]
                .into_iter()
                .chain(entry.detail.lines().map(Line::raw))
                .collect::<Vec<_>>(),
            )
            .wrap(Wrap { trim: false });
            let [_, content] =
                Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(details);
            frame.render_widget(detail, content);
        }
    } else if let Some(entry) = dashboard.selected() {
        // Keep the current value legible on compact terminals with room under the list.
        let used = body_start + capacity.min(dashboard.visible.len().min(u16::MAX as usize) as u16);
        if area.height > used + 1 {
            let [_, detail] =
                Layout::vertical([Constraint::Length(used + 1), Constraint::Min(0)]).areas(list);
            let summary = dashboard
                .config
                .identities
                .get(&entry.label)
                .filter(|_| dashboard.section == 1)
                .map(|id| {
                    format!(
                        "{} <{}>",
                        id.get("name").map_or("", String::as_str),
                        id.get("email").map_or("", String::as_str)
                    )
                });
            frame.render_widget(
                Paragraph::new(summary.as_deref().unwrap_or(&entry.detail))
                    .style(style.muted)
                    .wrap(Wrap { trim: false }),
                detail,
            );
        }
    }
}

fn choice_label(name: &str) -> String {
    let mut label = name.to_owned();
    if let Some(first) = label.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    label
}

fn settings(frame: &mut Frame, area: Rect, app: &App, dashboard: &Dashboard, style: &Styles) {
    use super::theme::{ACCENTS, MODES};
    let theme = dashboard.theme;
    let accent = dashboard.cursor >= MODES.len();
    let (choices, cursor, applied, title) = if accent {
        (
            ACCENTS,
            dashboard.cursor - MODES.len(),
            theme.preset,
            "Accent color",
        )
    } else {
        (MODES, dashboard.cursor, theme.mode, "Appearance")
    };
    let wide = area.width >= 72;
    frame.render_widget(Line::styled("Settings", style.heading), row(area, 0));
    let caption = if app.dry {
        "Preview appearance changes."
    } else {
        "Changes save automatically."
    };
    frame.render_widget(Line::styled(caption, style.muted), row(area, 1));
    let heading_y = if area.height >= 14 { 4 } else { 2 };
    let (categories, options) = if wide {
        columns(area, (area.width - 6) / 2, 6)
    } else {
        (Rect::default(), area)
    };
    if wide {
        for (index, (category, value, icon)) in [
            ("Appearance", theme.mode, "●"),
            ("Accent color", theme.preset, "██"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = index == usize::from(accent);
            let line = row(categories, heading_y + 1 + 2 * index as u16);
            let group_style = if active { style.selected } else { style.base };
            entry_row(frame, line, category, active, style);
            let swatch = if index == 1 {
                theme.swatch(theme.preset, app.no_color, group_style)
            } else {
                group_style
            };
            frame.render_widget(
                Line::from(vec![
                    Span::styled(icon, swatch),
                    Span::styled(format!(" {} › ", choice_label(value)), group_style),
                ])
                .right_aligned(),
                line,
            );
        }
    }
    section(frame, row(options, heading_y), title, style);
    let top = heading_y + 1;
    let space = options.height.saturating_sub(top);
    let pitch = if space >= choices.len() as u16 * 2 {
        2
    } else {
        1
    };
    let visible = space.div_ceil(pitch);
    let start = (cursor + 1).saturating_sub(usize::from(visible));
    for (offset, &name) in choices
        .iter()
        .skip(start)
        .take(usize::from(visible))
        .enumerate()
    {
        let active = offset + start == cursor;
        let cell_style = if active { style.selected } else { style.base };
        let line = row(options, top + pitch * offset as u16);
        let prefix = if active { "› " } else { "  " };
        let mut spans = vec![Span::raw(prefix)];
        if accent {
            spans.push(Span::styled(
                "██ ",
                theme.swatch(name, app.no_color, cell_style),
            ));
        }
        spans.push(Span::raw(choice_label(name)));
        frame.render_widget(Paragraph::new(Line::from(spans)).style(cell_style), line);
        if name == applied {
            frame.render_widget(Line::styled("✓ ", cell_style).right_aligned(), line);
        }
    }
}

fn shortcuts(dashboard: &Dashboard) -> &'static [(&'static str, &'static str)] {
    match dashboard.screen {
        Screen::Busy => &[("ctrl+c", "Cancel and quit")],
        Screen::Confirm(_) => &[("enter", "Proceed"), ("esc", "Cancel")],
        Screen::Path(_) => &[("enter", "Review"), ("esc", "Cancel")],
        Screen::Result(_) => &[("↑↓", "Scroll"), ("enter", "Back"), ("q", "Quit")],
        Screen::Filter => &[("enter", "Done"), ("esc", "Back")],
        Screen::Browse if dashboard.section == 2 => &[
            ("s", "Scan"),
            ("a", "Apply"),
            ("↑↓", "Move"),
            ("/", "Filter"),
            ("tab", "Sections"),
            ("q", "Quit"),
        ],
        Screen::Browse if dashboard.section == 5 => &[
            ("enter", "Select"),
            ("↑↓", "Move"),
            ("m", "Appearance"),
            ("c", "Accent color"),
            ("esc", "Back"),
            ("q", "Quit"),
        ],
        Screen::Browse => &[
            ("enter", "Open"),
            ("↑↓", "Move"),
            ("tab", "Sections"),
            ("/", "Filter"),
            ("t", "Theme"),
            ("r", "Reload"),
            ("q", "Quit"),
        ],
    }
}

fn footer(dashboard: &Dashboard, width: u16, style: &Styles) -> Vec<Line<'static>> {
    let mut lines = vec![];
    let mut line = Line::default();
    for &(key, label) in shortcuts(dashboard) {
        let item = Line::from(vec![
            Span::styled(key, style.key),
            Span::styled(format!(" {label}"), style.bar),
        ]);
        if line.width() > 0 && line.width() + 2 + item.width() > usize::from(width) {
            lines.push(std::mem::take(&mut line));
        }
        if !line.spans.is_empty() {
            line.spans.push(Span::raw("  "));
        }
        line.spans.extend(item.spans);
    }
    lines.push(line);
    lines
}

fn overlay(frame: &mut Frame, area: Rect, title: &str, text: &str, style: &Styles, show_end: bool) {
    let width = area.width.min(66);
    let para = Paragraph::new(text)
        .style(style.bar)
        .wrap(Wrap { trim: false });
    let lines = para
        .line_count(width.saturating_sub(4))
        .min(u16::MAX as usize) as u16;
    let h = area.height.min(lines.saturating_add(4).max(5));
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - h) / 2,
        width,
        h,
    );
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .style(style.bar)
        .border_style(style.key)
        .title(format!(" {title} "));
    let inner = block.inner(rect).inner(Margin {
        horizontal: 1,
        vertical: u16::from(h >= 5),
    });
    frame.render_widget(block, rect);
    frame.render_widget(
        para.scroll((
            if show_end {
                lines.saturating_sub(inner.height)
            } else {
                0
            },
            0,
        )),
        inner,
    );
}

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
    let content = area.inner(Margin {
        horizontal: 2,
        vertical: 0,
    });
    header(frame, content, app, dashboard, &style);
    let hints = footer(dashboard, content.width, &style);
    let [_, body, foot] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(1),
        Constraint::Length(hints.len() as u16),
    ])
    .areas(content);
    if let Screen::Result(text) = &dashboard.screen {
        section(frame, row(body, 0), "Result", &style);
        let [_, output] = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(body);
        let para = Paragraph::new(text.as_str()).wrap(Wrap { trim: false });
        dashboard.max_offset = para
            .line_count(output.width)
            .saturating_sub(output.height as usize)
            .min(u16::MAX as usize) as u16;
        dashboard.offset = dashboard.offset.min(dashboard.max_offset);
        frame.render_widget(para.scroll((dashboard.offset, 0)), output);
    } else {
        if dashboard.section == 0
            && dashboard.filter.is_empty()
            && !matches!(dashboard.screen, Screen::Filter)
            && body.height >= 10
        {
            home(frame, body, app, dashboard, &style);
        } else if dashboard.section == 5 {
            settings(frame, body, app, dashboard, &style);
        } else {
            browser(frame, body, dashboard, &style);
        }
        match &dashboard.screen {
            Screen::Confirm(action) => {
                let mut text = action.description();
                if app.dry {
                    text.push_str("\n\nDry run is active.");
                }
                overlay(frame, body, "Review action", &text, &style, false);
            }
            Screen::Path(path) => overlay(
                frame,
                body,
                "Archive path",
                &format!("{path}▏"),
                &style,
                true,
            ),
            Screen::Busy => overlay(
                frame,
                body,
                "Working",
                "Command in progress…",
                &style,
                false,
            ),
            _ => {}
        }
    }
    frame.render_widget(
        Block::default().style(style.bar),
        Rect::new(area.x, foot.y, area.width, foot.height),
    );
    frame.render_widget(Paragraph::new(hints).style(style.bar), foot);
}
#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    #[test]
    fn ashley_layout_keeps_tabs_actions_and_footer_in_place() {
        let home = tempfile::tempdir().unwrap();
        let app = App {
            home: home.path().into(),
            config_file: None,
            dry: true,
            no_color: false,
        };
        let mut dashboard = Dashboard::new(&app);
        dashboard.theme.mode = "dark";
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| draw(f, &app, &mut dashboard)).unwrap();
        let frame = terminal.backend().buffer();
        let line = |y| (0..100).map(|x| frame[(x, y)].symbol()).collect::<String>();
        assert!(line(0).starts_with("  Warden  /  Overview"));
        assert!(line(1).contains("6 Settings"));
        assert!(line(6).contains("WORKSPACE") && line(6).contains("CONFIGURATION"));
        assert!(line(8).starts_with("  › Browse identities"));
        assert_eq!(frame[(4, 8)].bg, frame[(46, 8)].bg);
        assert_ne!(frame[(46, 8)].bg, frame[(47, 8)].bg);
        assert!(line(29).contains("enter Open"));
        assert_ne!(frame[(2, 29)].fg, frame[(8, 29)].fg);
        dashboard.select_section(3);
        dashboard.open(&app).unwrap();
        terminal.draw(|f| draw(f, &app, &mut dashboard)).unwrap();
        let frame = terminal.backend().buffer();
        let text = frame.content.iter().map(|c| c.symbol()).collect::<String>();
        assert!(text.contains("Review action") && text.contains("Dry run is active."));
        assert!(text.contains("enter Proceed") && text.contains("esc Cancel"));
        assert!(text.contains("6 Settings") && text.contains("DETAILS"));
    }

    #[test]
    fn settings_distinguishes_cursor_and_applied_choice() {
        let home = tempfile::tempdir().unwrap();
        let app = App {
            home: home.path().into(),
            config_file: None,
            dry: false,
            no_color: false,
        };
        let mut model = Dashboard::new(&app);
        model.select_section(5);
        model.cursor = super::super::theme::MODES.len() + 1;
        for (w, h) in [(100, 30), (38, 12)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| draw(f, &app, &mut model)).unwrap();
            let frame = terminal.backend().buffer();
            let lines: Vec<String> = (0..h)
                .map(|y| (0..w).map(|x| frame[(x, y)].symbol()).collect())
                .collect();
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("Blue") && line.contains('✓'))
            );
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("› ██ Green") && !line.contains('✓'))
            );
            assert!(lines.iter().any(|line| line.contains("c Accent color")));
        }
    }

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

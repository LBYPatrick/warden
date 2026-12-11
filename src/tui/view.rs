use ratatui::{
    Frame,
    layout::{Constraint, Layout, Margin, Rect},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap},
};

use super::{Dashboard, Hit, MIN_HEIGHT, MIN_WIDTH, SECTIONS, Screen, theme::Styles};
use crate::App;
use ratatui::style::Modifier;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn row(area: Rect, y: u16) -> Rect {
    Rect::new(
        area.x,
        area.y + y.min(area.height),
        area.width,
        u16::from(y < area.height),
    )
}

pub(super) fn section(frame: &mut Frame, area: Rect, label: &str, style: &Styles) {
    frame.render_widget(
        Line::styled("─".repeat(area.width as usize), style.border),
        area,
    );
    let label = clipped(&format!("{label}  "), usize::from(area.width));
    let text_area = Rect {
        width: label.width() as u16,
        ..area
    };
    frame.render_widget(Line::styled(label, style.heading), text_area);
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

fn clipped(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let mut value = String::new();
    let mut used = 0;
    for glyph in text.graphemes(true) {
        used += glyph.width();
        if used >= width {
            break;
        }
        value.push_str(glyph);
    }
    value.push('…');
    value
}

fn header(frame: &mut Frame, area: Rect, app: &App, dashboard: &mut Dashboard, style: &Styles) {
    let lang = dashboard.language;
    let commands = format!("^P {}", lang.tr("Commands"));
    let width = (commands.width() as u16).min(area.width / 2);
    let button = Rect::new(area.right() - width, area.y, width, 1);
    let mut title = format!("Warden  /  {}", lang.tr(SECTIONS[dashboard.section]));
    if app.dry {
        title.push_str(&format!(" · {}", lang.tr("Dry run")));
    }
    let title = clipped(&title, usize::from(area.width.saturating_sub(width + 1)));
    frame.render_widget(Line::from(Span::styled(title, style.heading)), row(area, 0));
    frame.render_widget(Line::styled(commands, style.muted), button);
    dashboard.hits.push((button, Hit::Commands));

    let full_width: usize = SECTIONS
        .iter()
        .map(|s| lang.tr(s).width() + 6)
        .sum::<usize>()
        - 1;
    let compact = full_width > usize::from(area.width);
    let mut x = area.x;
    for (index, section) in SECTIONS.iter().enumerate() {
        let number = index + 1;
        let text = if compact {
            format!(" ^{number} ")
        } else {
            format!(" ^{number} {} ", lang.tr(section))
        };
        let target = Rect::new(x, area.y + 1, text.width() as u16, 1);
        frame.render_widget(
            Line::styled(
                text,
                if dashboard.section == index {
                    style.selected
                } else {
                    style.muted
                },
            ),
            target,
        );
        dashboard.hits.push((target, Hit::Section(index)));
        x = target.right() + 1;
    }
}

fn entry_row(frame: &mut Frame, area: Rect, text: &str, active: bool, style: &Styles) {
    let prefix = if active { "› " } else { "  " };
    frame.render_widget(
        Paragraph::new(clipped(&format!("{prefix}{text}"), usize::from(area.width)))
            .style(if active { style.selected } else { style.base }),
        area,
    );
}

fn home(frame: &mut Frame, area: Rect, app: &App, dashboard: &mut Dashboard, style: &Styles) {
    let lang = dashboard.language;
    let wide = area.width >= 86;
    let (left, right) = if wide {
        columns(area, (area.width - 6) / 2, 6)
    } else {
        (area, Rect::default())
    };
    let tall = area.height >= 22;
    frame.render_widget(
        Line::styled(lang.tr("Your environment"), style.heading),
        row(area, 0),
    );
    frame.render_widget(Line::styled(short_path(app), style.muted), row(area, 1));
    section(frame, row(left, 3), lang.tr("WORKSPACE"), style);
    let pitch = if tall {
        3
    } else if area.height >= 13 {
        2
    } else {
        1
    };
    let first = if tall { 5 } else { 4 };
    for (i, entry) in dashboard.entries.iter().enumerate() {
        let y = if i < 2 {
            first + i as u16 * pitch
        } else {
            first + 2 * pitch + 2 + (i as u16 - 2)
        };
        if i == 2 {
            section(frame, row(left, y - 1), lang.tr("ARCHIVES"), style);
        }
        entry_row(
            frame,
            row(left, y),
            &entry.label,
            i == dashboard.cursor,
            style,
        );
        let mut target = row(left, y);
        if i < 2 && tall {
            target.height += 1;
        }
        dashboard.hits.push((target, Hit::Entry(i)));
        if i < 2 && tall {
            frame.render_widget(
                Line::styled(format!("  {}", entry.detail), style.muted),
                row(left, y + 1),
            );
        }
    }
    if wide {
        section(frame, row(right, 3), lang.tr("CONFIGURATION"), style);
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
                    Span::styled(lang.tr(label), style.muted),
                ]),
                row(right, first + i as u16),
            );
        }
    }
}

fn browser(frame: &mut Frame, area: Rect, dashboard: &mut Dashboard, style: &Styles) {
    let lang = dashboard.language;
    let wide = area.width >= 72;
    let compact_details = !wide && dashboard.show_details;
    let (list, details) = if wide {
        let left = if matches!(dashboard.section, 1 | 2) {
            ((u32::from(area.width) * 42 / 100) as u16)
                .clamp(34, 52)
                .min(area.width / 2)
        } else {
            28.min(area.width * 2 / 5)
        };
        columns(area, left, 3)
    } else if compact_details {
        (Rect::default(), area)
    } else {
        (area, Rect::default())
    };
    if !compact_details {
        let count = dashboard.visible.len();
        let count = format!(
            "{count} {}",
            lang.tr(if count == 1 { "entry" } else { "entries" })
        );
        let search = dashboard.section == 2;
        let roomy = area.height >= 9;
        let first_row = if search && roomy {
            5
        } else if roomy {
            3
        } else {
            2
        };
        if search {
            frame.render_widget(
                Line::styled(lang.tr("Packages"), style.heading),
                row(list, 0),
            );
            super::package_search::draw(
                frame,
                row(list, if roomy { 2 } else { 1 }),
                dashboard,
                style,
            );
            if roomy {
                frame.render_widget(Line::styled(count, style.muted), row(list, 4));
            }
        } else {
            section(
                frame,
                row(list, 0),
                lang.tr(SECTIONS[dashboard.section]),
                style,
            );
            let active = matches!(dashboard.screen, Screen::Filter);
            let summary = if active || !dashboard.filter.is_empty() {
                format!(
                    "{} · {}{}{}",
                    lang.tr("Filter"),
                    &dashboard.filter[..dashboard.filter_caret],
                    if active { "▏" } else { "" },
                    &dashboard.filter[dashboard.filter_caret..]
                )
            } else {
                count
            };
            frame.render_widget(Line::styled(summary, style.muted), row(list, 1));
        }
        let available = list.height.saturating_sub(first_row + u16::from(roomy));
        let pitch = if search && frame.area().height >= 20 {
            3
        } else if search && frame.area().height >= 13 {
            2
        } else {
            1
        };
        let capacity = usize::from(available / pitch).max(1);
        dashboard.page_size = capacity.max(1);
        let start = (dashboard.cursor + 1).saturating_sub(capacity);
        for (offset, &index) in dashboard
            .visible
            .iter()
            .skip(start)
            .take(capacity)
            .enumerate()
        {
            let y = first_row + offset as u16 * pitch;
            let line = row(list, y);
            let selected = start + offset == dashboard.cursor;
            let entry = &dashboard.entries[index];
            entry_row(frame, line, &entry.label, selected, style);
            let mut target = line;
            if pitch > 1
                && let Some(source) = &entry.source
            {
                let secondary = if selected {
                    style.selected.remove_modifier(Modifier::BOLD)
                } else {
                    style.muted
                };
                let next = row(list, y + 1);
                frame.render_widget(
                    Paragraph::new(clipped(&format!("    {source}"), usize::from(next.width)))
                        .style(secondary),
                    next,
                );
                target.height += next.height;
            }
            dashboard.hits.push((target, Hit::Entry(start + offset)));
        }
        if dashboard.visible.is_empty() {
            let message = if !dashboard.filter.is_empty() {
                "No matching results."
            } else if dashboard.section == 1 {
                "Press n to add an identity."
            } else if search {
                "Press s to scan packages."
            } else {
                "No entries."
            };
            frame.render_widget(
                Line::styled(lang.tr(message), style.muted),
                row(list, first_row),
            );
        }
    }
    if details.width == 0 {
        return;
    }
    if wide {
        let divider = Rect::new(details.x - 2, area.y, 1, area.height.saturating_sub(2));
        frame.render_widget(
            Block::default()
                .borders(Borders::LEFT)
                .border_style(style.border),
            divider,
        );
    }
    section(frame, row(details, 0), lang.tr("DETAILS"), style);
    dashboard.hits.push((details, Hit::Details));
    let Some(entry) = dashboard.selected() else {
        return;
    };
    let description = entry.detail.clone();
    let text: Vec<_> = [
        Line::styled(entry.label.clone(), style.heading),
        Line::raw(""),
    ]
    .into_iter()
    .chain(description.lines().map(Line::raw))
    .collect();
    let para = Paragraph::new(text).wrap(Wrap { trim: false });
    let [_, content] = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(details);
    dashboard.max_detail_offset = para
        .line_count(content.width)
        .saturating_sub(content.height.into())
        .min(usize::from(u16::MAX)) as u16;
    dashboard.detail_offset = dashboard.detail_offset.min(dashboard.max_detail_offset);
    frame.render_widget(para.scroll((dashboard.detail_offset, 0)), content);
}

fn shortcuts(dashboard: &Dashboard) -> &'static [(&'static str, &'static str)] {
    match dashboard.screen {
        Screen::Identity(_) => &[("tab", "Next field"), ("ctrl+s", "Save"), ("esc", "Cancel")],
        Screen::Commands => &[("↑↓", "Move"), ("enter", "Select"), ("esc", "Back")],
        Screen::Busy => &[("ctrl+c", "Cancel and quit")],
        Screen::Confirm(_) => &[("←→", "Select"), ("enter", "Confirm"), ("esc", "Cancel")],
        Screen::Path(..) => &[("enter", "Review"), ("esc", "Cancel")],
        Screen::Help(_) | Screen::Result(_) => {
            &[("↑↓", "Scroll"), ("enter", "Back"), ("q", "Quit")]
        }
        Screen::Filter => &[
            ("enter", "Done"),
            ("ctrl+u", "Clear search"),
            ("esc", "Back"),
        ],
        Screen::Browse if dashboard.section == 1 => &[
            ("n", "Add identity"),
            ("e", "Edit identity"),
            ("enter", "Switch"),
            ("/", "Filter"),
            ("tab", "Sections"),
            ("^P", "Commands"),
            ("q", "Quit"),
        ],
        Screen::Browse if dashboard.section == 2 => &[
            ("/", "Search"),
            ("s", "Scan"),
            ("a", "Apply"),
            ("↑↓", "Move"),
            ("tab", "Sections"),
            ("^P", "Commands"),
            ("q", "Quit"),
        ],
        Screen::Browse if dashboard.section == 5 => dashboard.settings.shortcuts(),
        Screen::Browse => &[
            ("enter", "Open"),
            ("↑↓", "Move"),
            ("tab", "Sections"),
            ("^P", "Commands"),
            ("/", "Filter"),
            ("t", "Theme"),
            ("r", "Reload"),
            ("q", "Quit"),
        ],
    }
}

pub(super) fn key_reference(dashboard: &Dashboard) -> String {
    let mut bindings = shortcuts(dashboard).to_vec();
    let extra: &[(&str, &str)] = if dashboard.section == 5 {
        &[
            ("m", "Appearance"),
            ("c", "Accent color"),
            ("l", "Language"),
        ]
    } else {
        &[
            ("home/end", "Move"),
            ("pgup/pgdn", "Move"),
            ("^U", "Clear search"),
            ("r", "Reload"),
            ("esc", "Back"),
        ]
    };
    bindings.extend(extra);
    if matches!(dashboard.section, 1..=4) && dashboard.compact_width {
        bindings.push(("v/→", "Details"));
    }
    bindings.extend([("^1–6", "Sections"), ("^P", "Commands"), ("^C", "Quit")]);
    let mut keys = std::collections::HashSet::new();
    bindings
        .into_iter()
        .filter(|(key, _)| keys.insert(*key))
        .map(|(key, label)| format!("{key:<14}{}", dashboard.language.tr(label)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn footer(dashboard: &Dashboard, width: u16, style: &Styles) -> Line<'static> {
    let confirm = matches!(dashboard.screen, Screen::Confirm(_));
    let body = if confirm { style.dialog } else { style.bar };
    let key_style = if confirm {
        body.add_modifier(Modifier::BOLD)
    } else {
        style.key
    };
    let help = matches!(dashboard.screen, Screen::Browse)
        && !(dashboard.section == 5 && dashboard.settings.confirming());
    let bindings = shortcuts(dashboard)
        .iter()
        .copied()
        .chain(help.then_some(("?", "All keys")));
    let items = bindings
        .map(|(key, label)| {
            Line::from(vec![
                Span::styled(key, key_style),
                Span::styled(format!(" {}", dashboard.language.tr(label)), body),
            ])
        })
        .collect::<Vec<_>>();
    let available = usize::from(width);
    let total = items.iter().map(Line::width).sum::<usize>() + 2 * items.len().saturating_sub(1);
    let page_width = if total > available {
        available.saturating_sub(6)
    } else {
        available
    };
    let mut pages = vec![Line::default()];
    for item in items {
        let mut line = pages.last_mut().unwrap();
        if !line.spans.is_empty() && line.width() + 2 + item.width() > page_width {
            pages.push(Line::default());
            line = pages.last_mut().unwrap();
        }
        if !line.spans.is_empty() {
            line.spans.push(Span::raw("  "));
        }
        line.spans.extend(item.spans);
    }
    let count = pages.len();
    let mut line = pages.swap_remove(dashboard.footer_page % count);
    if count > 1 {
        line.spans.push(Span::styled("  F6 ›", key_style));
    }
    line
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
        .border_style(style.border)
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

pub(super) fn confirmation(
    frame: &mut Frame,
    dashboard: &mut Dashboard,
    title: &str,
    text: &str,
    style: &Styles,
) {
    let area = frame.area();
    let width = area.width.saturating_sub(4).min(62);
    let inner_width = width.saturating_sub(4);
    let body = Paragraph::new(text)
        .style(style.dialog)
        .wrap(Wrap { trim: false });
    let lines = body.line_count(inner_width).min(u16::MAX.into()) as u16;
    let height = lines.saturating_add(7).min(area.height.saturating_sub(2));
    let dialog = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, dialog);
    frame.render_widget(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .style(style.dialog),
        dialog,
    );
    let content = dialog.inner(Margin {
        horizontal: 2,
        vertical: 1,
    });
    frame.render_widget(
        Line::styled(title, style.dialog.add_modifier(Modifier::BOLD)),
        row(content, 0),
    );
    let labels = [
        dashboard.language.tr("Cancel"),
        dashboard.language.tr("Confirm"),
    ];
    let stacked = labels.iter().map(|s| s.width()).sum::<usize>() + 10 > usize::from(content.width);
    let y = content.bottom() - 1 - u16::from(stacked);
    let start = dialog.y + if height < 9 { 2 } else { 3 };
    let visible = y.saturating_sub(start + u16::from(height >= 9)).max(1);
    dashboard.max_offset = lines.saturating_sub(visible);
    dashboard.offset = dashboard.offset.min(dashboard.max_offset);
    dashboard.page_size = usize::from(visible);
    frame.render_widget(
        body.scroll((dashboard.offset, 0)),
        Rect::new(content.x, start, content.width, visible),
    );
    let mut x = content.x;
    for (i, label) in labels.into_iter().enumerate() {
        let focused = (i == 1) == dashboard.accept;
        let label = clipped(label, usize::from(content.width.saturating_sub(4)));
        let title = if focused {
            format!("> {label} <")
        } else {
            format!("[ {label} ]")
        };
        let width = title.width() as u16;
        let button = Rect::new(x, y + u16::from(stacked && i == 1), width, 1);
        let ink = if focused {
            style
                .dialog
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            style.dialog
        };
        frame.render_widget(Line::styled(title, ink), button);
        dashboard.hits.push((button, Hit::Confirm(i == 1)));
        if !stacked {
            x += width + 2;
        }
    }
}

pub(super) fn draw(frame: &mut Frame, app: &App, dashboard: &mut Dashboard) {
    let lang = dashboard.language;
    let area = frame.area();
    dashboard.compact_width = area.width < 76;
    dashboard.hits.clear();
    let style = dashboard.theme.styles(app.no_color);
    frame.render_widget(Block::default().style(style.base), area);
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        frame.render_widget(
            Paragraph::new(lang.tr("Warden · Enlarge the terminal to 38 × 12. Press q to quit."))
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
        Constraint::Length(1),
    ])
    .areas(content);
    if let Screen::Identity(editor) = &dashboard.screen {
        dashboard.hits.push((body, Hit::Editor(body)));
        editor.draw(frame, body, &style, |s| lang.tr(s).to_owned());
    } else if let Screen::Result(text) | Screen::Help(text) = &dashboard.screen {
        let title = if matches!(dashboard.screen, Screen::Help(_)) {
            "All keys"
        } else {
            "Result"
        };
        section(frame, row(body, 0), lang.tr(title), &style);
        let [_, output] = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(body);
        dashboard.page_size = usize::from(output.height).max(1);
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
            super::settings::draw(frame, body, app, dashboard, &style);
        } else {
            browser(frame, body, dashboard, &style);
        }
        match &dashboard.screen {
            Screen::Confirm(action) => {
                let mut text = action.description(lang);
                if app.dry {
                    text.push_str("\n\n");
                    text.push_str(lang.tr("Dry run is active."));
                }
                confirmation(frame, dashboard, lang.tr("Review action"), &text, &style);
            }
            Screen::Path(path, caret) => overlay(
                frame,
                body,
                lang.tr("Archive path"),
                &format!("{}▏{}", &path[..*caret], &path[*caret..]),
                &style,
                true,
            ),
            Screen::Busy => overlay(
                frame,
                body,
                lang.tr("Working"),
                lang.tr("Command in progress…"),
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
    if matches!(dashboard.screen, Screen::Commands) {
        super::commands::draw(frame, area, dashboard, &style);
    }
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
        dashboard.language = super::super::Language::ALL[1];
        dashboard.rebuild();
        dashboard.theme.mode = "dark";
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| draw(f, &app, &mut dashboard)).unwrap();
        let frame = terminal.backend().buffer();
        let line = |y| (0..100).map(|x| frame[(x, y)].symbol()).collect::<String>();
        assert!(line(0).starts_with("  Warden  /  Overview"));
        assert!(line(1).contains("6 Settings"));
        assert_eq!(frame[(18, 6)].symbol(), "─");
        assert_eq!(frame[(18, 6)].fg, Color::Rgb(62, 62, 62));
        assert!(!frame[(18, 6)].modifier.contains(Modifier::BOLD));
        assert!(line(6).contains("WORKSPACE") && line(6).contains("CONFIGURATION"));
        assert!(line(8).starts_with("  › Browse identities"));
        assert_eq!(frame[(4, 8)].bg, frame[(46, 8)].bg);
        assert_ne!(frame[(46, 8)].bg, frame[(47, 8)].bg);
        assert!(line(29).contains("enter Open"));
        assert_ne!(frame[(2, 29)].fg, frame[(8, 29)].fg);
        dashboard.select_section(3);
        dashboard.open();
        terminal.draw(|f| draw(f, &app, &mut dashboard)).unwrap();
        let frame = terminal.backend().buffer();
        let text = frame.content.iter().map(|c| c.symbol()).collect::<String>();
        assert!(text.contains("Review action") && text.contains("Dry run is active."));
        assert!(text.contains("> Cancel <") && text.contains("[ Confirm ]"));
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
        model.language = super::super::Language::ALL[1];
        use crossterm::event::{KeyCode, KeyEvent};
        model.select_section(5);
        for code in [KeyCode::Down, KeyCode::Enter, KeyCode::Down] {
            model.settings_key(&app, KeyEvent::from(code)).unwrap();
        }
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
            assert!(lines.iter().any(|line| line.contains("Reset All")));
        }
    }

    #[test]
    fn package_search_stays_visible_when_focus_moves() {
        let home = tempfile::tempdir().unwrap();
        let app = App {
            home: home.path().into(),
            config_file: None,
            dry: true,
            no_color: false,
        };
        let mut model = Dashboard::new(&app);
        model.language = super::super::Language::ALL[1];
        model
            .config
            .tools
            .extend(["cargo".into(), "rustfmt".into()]);
        model.select_section(2);
        for (width, height) in [(100, 30), (38, 12)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut snapshot = |model: &mut Dashboard| {
                terminal.draw(|frame| draw(frame, &app, model)).unwrap();
                terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>()
            };
            model.filter.clear();
            model.apply_filter();
            model.screen = Screen::Browse;
            let text = snapshot(&mut model);
            assert!(text.contains("Search packages…") && text.contains("[/]"));
            model.screen = Screen::Filter;
            model.paste("rustf");
            let text = snapshot(&mut model);
            assert!(text.contains("rustf") && text.contains("rustfmt"));
            assert!(text.contains("[x]") && !text.contains("cargo"));
            model.screen = Screen::Browse;
            let text = snapshot(&mut model);
            assert!(text.contains("rustf") && text.contains("[x]"));
        }
    }

    #[test]
    fn package_rows_keep_the_name_visible_and_search_the_source() {
        let home = tempfile::tempdir().unwrap();
        let app = App {
            home: home.path().into(),
            config_file: None,
            dry: true,
            no_color: false,
        };
        let mut model = Dashboard::new(&app);
        model
            .config
            .packages
            .entry("test-manager".into())
            .or_default()
            .insert(
                "formula".into(),
                (0..12).map(|i| format!("package-{i:02}")).collect(),
            );
        model.select_section(2);
        model.filter = "manager / formula".into();
        model.apply_filter();
        assert_eq!(model.visible.len(), 12);
        model.cursor = 9;
        for (w, h, pitch) in [(100, 28, 3), (41, 16, 2), (38, 12, 1)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
            terminal.draw(|f| draw(f, &app, &mut model)).unwrap();
            let rect = model
                .hits
                .iter()
                .find_map(|(r, hit)| matches!(hit, Hit::Entry(9)).then_some(r))
                .unwrap();
            let buffer = terminal.backend().buffer();
            let line = |y: u16| {
                (rect.x..rect.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            assert!(line(rect.y).contains("› package-09"));
            if pitch > 1 {
                assert_eq!(rect.height, 2);
                assert!(line(rect.y + 1).contains("test-manager / formula"));
            } else {
                assert_eq!(rect.height, 1);
            }
            let targets = model
                .hits
                .iter()
                .filter(|(_, h)| matches!(h, Hit::Entry(_)))
                .count();
            assert_eq!(targets, model.page_size.min(12));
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
        model.theme.mode = "clear";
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
            for color in [cell.fg, cell.bg] {
                if let Color::Rgb(r, g, b) = color {
                    assert!(r == g && g == b);
                }
            }
        }
    }
}

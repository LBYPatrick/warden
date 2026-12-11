use ratatui::{
    Frame,
    layout::{Margin, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Block,
};
use unicode_width::UnicodeWidthStr;

use super::{Dashboard, Hit, Screen, theme::Styles};

pub(super) fn draw(frame: &mut Frame, area: Rect, dashboard: &mut Dashboard, style: &Styles) {
    frame.render_widget(Block::default().style(style.bar), area);
    let field = area.inner(Margin {
        horizontal: 1,
        vertical: 0,
    });
    let focused = matches!(dashboard.screen, Screen::Filter);
    let can_clear = !dashboard.filter.is_empty();
    let hint = if can_clear { "[x]" } else { "[/]" };
    dashboard.hits.push((area, Hit::Search));
    if can_clear {
        let width = (hint.len() as u16).min(field.width);
        dashboard.hits.push((
            Rect::new(field.right() - width, field.y, width, field.height),
            Hit::ClearSearch,
        ));
    }
    let width = field.width.saturating_sub(hint.len() as u16 + 1);
    if width == 0 || field.height == 0 {
        return;
    }
    let text_area = Rect::new(field.x, field.y, width, 1);
    let muted = style.bar.patch(Style {
        fg: style.muted.fg,
        add_modifier: style.muted.add_modifier,
        ..Style::default()
    });
    let caret = if dashboard.filter.is_empty() {
        let placeholder = if width >= 21 {
            "Search packages…"
        } else {
            "Search…"
        };
        frame.render_widget(
            Line::styled(dashboard.language.tr(placeholder), muted),
            text_area,
        );
        0
    } else {
        let search = Span::raw(dashboard.filter.as_str());
        let position = dashboard.filter[..dashboard.filter_caret].width();
        let skip = if focused {
            position.saturating_sub(usize::from(width - 1))
        } else {
            0
        };
        let mut column = 0;
        let mut start = 0;
        for glyph in search.styled_graphemes(Style::default()) {
            if column >= skip {
                break;
            }
            column += glyph.symbol.width();
            start += glyph.symbol.len();
        }
        let visible = &dashboard.filter[start..];
        frame.render_widget(Line::styled(visible, style.bar), text_area);
        position.saturating_sub(column).min(usize::from(width - 1)) as u16
    };
    if focused {
        frame.buffer_mut()[(field.x + caret, field.y)]
            .set_style(style.bar.add_modifier(Modifier::REVERSED));
    }
    let hint_width = (hint.len() as u16).min(field.width);
    let hint_area = Rect::new(
        field.right() - hint_width,
        field.y,
        hint_width,
        field.height,
    );
    frame.render_widget(Line::styled(hint, muted), hint_area);
}

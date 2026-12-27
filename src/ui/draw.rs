//! Drawing the screen: the text column, status row, message row, outline
//! and help.

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState},
    Frame,
};
use unicode_width::UnicodeWidthStr;

use super::App;
use crate::layout::Pos;
use crate::reader::Mode;
use crate::theme;
use crate::vim::VisualKind;
use crate::widgets::ReaderView;

pub fn draw(f: &mut Frame, app: &mut App) {
    theme::set_current(app.background);
    // The tab bar: with two or more tabs, on a screen with room for text.
    let bar = u16::from(app.tab_count() > 1 && f.area().height > 5);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(bar),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(f.area());
    app.draw_tabs(f, rows[0]);
    let rows = &rows[1..];

    let had_outline = app.tab.outline_bar.is_some();
    draw_columns(f, rows[0], app);
    if app.tab.outline_bar.is_some() != had_outline {
        // `--outline` opens it with the first layout: it needs its columns.
        f.render_widget(Clear, rows[0]);
        draw_columns(f, rows[0], app);
    }
    draw_status(f, rows[1], app);
    draw_message(f, rows[2], app);

    let panel = if app.show_hints {
        app.hints_panel()
    } else {
        app.panel.clone()
    };
    if let Some(panel) = panel {
        let width = rows[0].width;
        let height = panel.height(width).min(rows[0].height);
        let area = Rect {
            y: rows[0].bottom() - height,
            height,
            ..rows[0]
        };
        clear(f, area);
        panel.render(area, f.buffer_mut());
    }

    if app.tab.popup.is_some() {
        app.draw_popup(f, app.text_area);
    }
    if app.note.is_some() {
        app.draw_note(f, app.text_area);
    }

    if app.picker.is_some() {
        app.draw_picker(f, rows[0]);
    }
    if app.finder.is_some() {
        app.draw_finder(f, rows[0]);
    }
    if app.grep.is_some() {
        app.draw_grep(f, rows[0]);
    }
    if app.tab_list.is_some() {
        app.draw_tab_list(f, rows[0]);
    }

    if app.cmdline.is_some() {
        app.draw_palette(f, rows[0]);
    }

    app.draw_help(f);
}

/// The outline on the left, the text, the review sidebar on the right.
fn draw_columns(f: &mut Frame, area: Rect, app: &mut App) {
    let (outline, rest) = app.outline_split(area);
    if rest.width > 0 {
        let side = match app.tab.sidebar.is_some() {
            true => super::review::sidebar_width(rest.width),
            false => 0,
        };
        let text = Rect {
            width: rest.width - side,
            ..rest
        };
        draw_document(f, text, app);
        if side > 0 {
            let bar = Rect {
                x: text.right(),
                width: side,
                ..rest
            };
            app.draw_sidebar(f, bar);
        }
    }
    app.draw_outline(f, outline, rest.width == 0);
}

/// The selected item, drawn reversed while reading: its anchor, or the
/// line it starts on (a heading, a caption).
fn item_range(app: &App) -> Option<(Pos, Pos, VisualKind)> {
    if !app.vim || app.tab.reader.mode != Mode::Normal {
        return None;
    }
    let l = &app.tab.layout;
    let (sel, anchors) = app.tab.reader.selected(l)?;
    // A highlight shows it by its colour.
    if app.own_selected().is_some() {
        return None;
    }
    Some(match anchors.first() {
        Some(a) => (l.screen_pos(a.start), l.screen_pos(a.end), VisualKind::Char),
        None => {
            let line = l.screen_pos(sel.at).line;
            (
                Pos { line, col: 0 },
                Pos {
                    line,
                    col: u16::MAX,
                },
                VisualKind::Char,
            )
        }
    })
}

/// Columns for line numbers up to `lines`: at least three digits, then a
/// space.
fn gutter_width(lines: usize) -> u16 {
    let digits = lines.max(1).to_string().len().max(3);
    digits as u16 + 1
}

/// What the number column shows for `line`, as vim does: with
/// `relativenumber` the distance from the cursor (the cursor line itself
/// shows its number with `number` too, else 0).
fn line_number(line: usize, cursor: usize, number: bool, relative: bool) -> usize {
    match (relative, line == cursor) {
        (true, true) if number => line + 1,
        (true, _) => line.abs_diff(cursor),
        (false, _) => line + 1,
    }
}

/// The number column, one number per screen line from `top`.
fn draw_numbers(f: &mut Frame, area: Rect, app: &App, top: usize) {
    if area.width < 2 {
        return;
    }
    // Relative numbers count from the top line while reading, from the
    // cursor once it shows.
    let cursor = if app.vim && app.tab.reader.mode == Mode::Normal {
        top
    } else {
        app.tab.reader.cursor.line
    };
    let total = app.tab.layout.lines.len();
    let dim = theme::muted();
    let here = theme::accent().add_modifier(Modifier::BOLD);
    let width = area.width as usize - 1;
    let lines: Vec<Line> = (top..top + area.height as usize)
        .map(|line| {
            if line >= total {
                return Line::default();
            }
            let n = line_number(line, cursor, app.number, app.relative_number);
            let style = if line == cursor { here } else { dim };
            Line::styled(format!("{n:>width$} "), style)
        })
        .collect();
    f.render_widget(Paragraph::new(lines), area);
}

fn draw_document(f: &mut Frame, area: Rect, app: &mut App) {
    // Rightmost column for the scrollbar, then centre the text column.
    let mut text = Rect {
        width: area.width.saturating_sub(1),
        ..area
    };
    // Some air at the sides, where there is room for it.
    if text.width >= 60 {
        text.x += 2;
        text.width -= 3;
    }
    if let Some(max) = app.max_width {
        if text.width > max {
            text.x += (text.width - max) / 2;
            text.width = max;
        }
    }
    // The number column: left of the text column when there is room,
    // else taken from it.
    let gutter = (app.number || app.relative_number).then(|| {
        let width = gutter_width(app.tab.layout.lines.len());
        if text.x < area.x + width {
            let take = width.min(text.width.saturating_sub(1));
            text.x += take;
            text.width -= take;
        }
        Rect {
            x: text.x.saturating_sub(width),
            width: width.min(text.x - area.x),
            ..text
        }
    });
    app.text_area = text;
    app.ensure_layout(text);

    let top = app.display_top();
    let l = &app.tab.layout;
    let r = &app.tab.reader;
    let labels: Vec<(Pos, char)> = r
        .labels
        .as_ref()
        .map(|s| s.labels.iter().map(|t| (t.at, t.key)).collect())
        .unwrap_or_default();
    let (matches, current) = match &r.labels {
        Some(s) => (&s.matches[..], None),
        None if r.highlight => (&r.search.matches[..], r.current_match(l)),
        None => (&[][..], None),
    };
    let view = ReaderView {
        layout: l,
        top,
        matches,
        current,
        selection: r.selection().or_else(|| item_range(app)),
        own: app.own_selected().map(|(a, _)| a.id),
        labels: &labels,
        background: app.background,
    };
    let slots = view.render(text, f.buffer_mut());
    if let Some(g) = gutter {
        draw_numbers(f, g, app, top);
    }
    if app.tab.anim.is_none() {
        app.tab.figures.draw(f, &app.tab.layout, &slots);
    }

    let mut bar = ScrollbarState::default()
        .content_length(
            app.tab
                .layout
                .lines
                .len()
                .saturating_sub(text.height as usize),
        )
        .position(top);
    f.render_stateful_widget(
        Scrollbar::default()
            .orientation(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(None)
            .thumb_symbol("▐")
            .thumb_style(theme::faint()),
        area,
        &mut bar,
    );

    let c = app.tab.reader.cursor;
    let typing = app.tab.reader.mode == Mode::Prompt
        || app.cmdline.is_some()
        || app.picker.is_some()
        || app.finder.is_some()
        || app.grep.is_some()
        || app.tab_list.is_some()
        || app.note.is_some()
        || app.outline_focused();
    let hidden = app.vim && matches!(app.tab.reader.mode, Mode::Normal | Mode::Label);
    if app.tab.anim.is_none() && app.help.is_none() && !typing && !hidden && c.line >= top {
        let row = c.line - top;
        if row < text.height as usize && c.col < text.width {
            f.set_cursor_position((text.x + c.col, text.y + row as u16));
        }
    }
}

fn draw_status(f: &mut Frame, area: Rect, app: &App) {
    let (badge, color) = match (app.outline_focused(), app.tab.reader.mode) {
        _ if app.picker.is_some() => (" PICK ", Color::Cyan),
        _ if app.finder.is_some() => (" FIND ", Color::Cyan),
        _ if app.grep.is_some() => (" SEARCH ", Color::Cyan),
        _ if app.tab_list.is_some() => (" TABS ", Color::Cyan),
        _ if app.note.is_some() => (" NOTE ", Color::Yellow),
        (true, _) => (" OUTLINE ", Color::Green),
        (
            _,
            Mode::Visual {
                kind: VisualKind::Char,
                ..
            },
        ) => (" VISUAL ", Color::Magenta),
        (
            _,
            Mode::Visual {
                kind: VisualKind::Line,
                ..
            },
        ) => (" V-LINE ", Color::Magenta),
        (_, Mode::Prompt) => (" SEARCH ", Color::Yellow),
        (_, Mode::Label) => (" JUMP ", Color::Magenta),
        (_, Mode::Cursor) if app.vim => (" CURSOR ", Color::Cyan),
        _ => (" NORMAL ", app.background.accent()),
    };
    let base = app.background.status();
    let dim = base.patch(theme::muted());
    let badge_style = base.fg(color).add_modifier(Modifier::BOLD);

    let file = super::open::file_name(app.tab.path());
    let l = &app.tab.layout;
    let cursor = app.tab.reader.cursor;
    let section = l
        .heading_at(cursor.line)
        .map(|h| format!("  §{}", h.title))
        .unwrap_or_default();
    let total = l.lines.len().max(1);
    // Reading in normal mode: where the screen is. With a cursor: its line.
    let right = if app.vim && app.tab.reader.mode == Mode::Normal {
        let top = app.display_top();
        let shown = (top + app.text_area.height as usize).min(total);
        match l.page_of(top) {
            Some((page, pages)) => format!("{}  p. {page}/{pages} ", app.pending),
            None => format!("{}  {}% ", app.pending, shown * 100 / total),
        }
    } else {
        format!(
            "{}  {}/{}  {}% ",
            app.pending,
            cursor.line + 1,
            total,
            (cursor.line + 1) * 100 / total
        )
    };
    let left = format!(" {file}{section}");

    let room = (area.width as usize)
        .saturating_sub(badge.width() + right.width())
        .saturating_sub(1);
    let review = if app.tab.has_changes {
        format!(
            " {} ",
            super::review::mode_name(app.tab.review).to_uppercase()
        )
    } else {
        String::new()
    };
    let room = room.saturating_sub(review.width());
    let left = truncate(&left, room);
    let pad = room.saturating_sub(left.width()) + 1;
    let line = Line::from(vec![
        Span::styled(badge, badge_style),
        Span::styled(review, badge_style.fg(Color::Green)),
        Span::styled(left, dim),
        Span::styled(" ".repeat(pad), base),
        Span::styled(right, dim),
    ]);
    f.render_widget(Paragraph::new(line).style(base), area);
}

fn draw_message(f: &mut Frame, area: Rect, app: &mut App) {
    if let Some(c) = &app.cmdline {
        let text = format!(":{}", c.edit.text);
        let width = text.width() as u16;
        f.render_widget(Paragraph::new(text), area);
        f.set_cursor_position((area.x + width.min(area.width.saturating_sub(1)), area.y));
        return;
    }
    if let Some(p) = &app.tab.reader.search.prompt {
        let text = format!("{}{}", if p.forward { '/' } else { '?' }, p.edit.text);
        let width = text.width() as u16;
        f.render_widget(Paragraph::new(text), area);
        f.set_cursor_position((area.x + width.min(area.width.saturating_sub(1)), area.y));
        return;
    }
    if let Some(s) = &app.tab.reader.labels {
        let text = if s.structural {
            "Jump: press a label".to_string()
        } else {
            format!("Jump: {}", s.pattern)
        };
        f.render_widget(Paragraph::new(text), area);
        return;
    }
    if let Some(m) = &app.message {
        let color = if app.message_is_error {
            Color::Red
        } else {
            Color::Green
        };
        f.render_widget(
            Paragraph::new(m.as_str()).style(Style::default().fg(color)),
            area,
        );
    }
}

/// The longest prefix of `s` at most `width` columns wide.
fn truncate(s: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > width {
            break;
        }
        used += w;
        out.push(c);
    }
    out
}

/// Clear `area`, including wide characters that start just left of it and
/// would otherwise spill over its left border.
pub(super) fn clear(f: &mut Frame, area: Rect) {
    let buf = f.buffer_mut();
    if area.x > buf.area.x {
        for y in area.y..area.bottom() {
            if let Some(cell) = buf.cell_mut((area.x - 1, y)) {
                if cell.symbol().width() > 1 {
                    cell.set_symbol(" ");
                }
            }
        }
    }
    f.render_widget(Clear, area);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_vim_shows_them() {
        // number: every line its own number.
        assert_eq!(line_number(9, 4, true, false), 10);
        // relativenumber: the distance, 0 on the cursor line.
        assert_eq!(line_number(9, 4, false, true), 5);
        assert_eq!(line_number(1, 4, false, true), 3);
        assert_eq!(line_number(4, 4, false, true), 0);
        // Both: the cursor line shows its own number.
        assert_eq!(line_number(4, 4, true, true), 5);
        assert_eq!(line_number(6, 4, true, true), 2);
    }

    #[test]
    fn gutter_fits_the_largest_number() {
        assert_eq!(gutter_width(0), 4);
        assert_eq!(gutter_width(999), 4);
        assert_eq!(gutter_width(1000), 5);
        assert_eq!(gutter_width(12345), 6);
    }
}

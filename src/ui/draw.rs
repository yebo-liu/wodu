//! Drawing the screen: the text column, status row, message row, outline
//! and help.

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, Borders, Clear, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap,
    },
    Frame,
};
use unicode_width::UnicodeWidthStr;

use super::App;
use crate::keymap::{Action, Keymap};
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

    if app.show_help {
        draw_help(f, app);
    }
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
    if app.tab.anim.is_none() && !app.show_help && !typing && !hidden && c.line >= top {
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

/// The `?` page: what every key does, by what one wants to do.
const VIM_HELP: &[(&str, &str)] = &[
    (
        "Read",
        "j k scroll   h l page   Ctrl-d Ctrl-u half   gg G   { } paragraph",
    ),
    (
        "",
        "]s [s heading   ]f [f figure   ]t [t table   ]a [a comment, highlight",
    ),
    (
        "",
        "]r [r citation   ]n [n note   ]c [c change   ]e [e equation   ]u [u link",
    ),
    (
        "Selected",
        "Enter open, or follow a link (Ctrl-o comes back)   y copy   Esc clear",
    ),
    (
        "",
        "gd reference entry   gr where cited   gz in Zotero   gx link or DOI",
    ),
    (
        "",
        "gr elsewhere in a Markdown note: the notes that link to it",
    ),
    (
        "",
        "f a letter on every link, citation, comment, figure: press one",
    ),
    (
        "Search",
        "/ search   n N next/previous   * # word   Esc clears",
    ),
    (
        "Marks",
        "ma set   `a go   dma delete   dM all   Ctrl-o Ctrl-i back/forward",
    ),
    (
        "Cursor",
        "c cursor: h j k l w b e 0 $ f t, v select, y copy, K details, Esc back",
    ),
    (
        "",
        "C V jump by label to cursor / selection   giw gi( gi\" in a selection",
    ),
    (
        "Highlight",
        "select, then zy yellow  zr red  zg green  zb blue  zp zm zo zs   za + note",
    ),
    (
        "",
        "]a selects one: Enter note, zy zr… colour, dd remove   :highlights copies",
    ),
    (
        "Fold",
        "zc zo za close/open/toggle   zM zR all   zm zr one level   zt zz zb",
    ),
    (
        "",
        "Enter opens the properties or a callout closed at the top",
    ),
    (
        "Files",
        "Space f f or Space Space find a file   Space f b in this folder   :e path",
    ),
    (
        "",
        "Space f s search inside the files   Space f S in this folder only",
    ),
    (
        "",
        "Space f i a conversation with Claude Code   (wodu claude: the last one)",
    ),
    (
        "",
        "In these lists: Ctrl-f by name or inside   Ctrl-t documents or conversations",
    ),
    (
        "",
        "finding: letters in order   'word exact   !word without   ^start  end$",
    ),
    (
        "Tabs",
        "Space , list: type, Enter go, Ctrl-x close   Space b b last tab   J K step",
    ),
    (
        "",
        "Space b j by letter   (wodu --last: the tabs of last time)",
    ),
    (
        "",
        "q or Space b d close   Space b u undo that   Space b o others   :qa all",
    ),
    (
        "Outline",
        "o opens it: j k choose, l show, Enter go, Esc to the text, o close",
    ),
    (
        "",
        "h folds the heading, l opens it   M folds all, R opens all",
    ),
    (
        "Review",
        "]v [v next change, comment or note   Space f v the list of them all",
    ),
    (
        "",
        "R opens it on the right   Space r r markup/final/original",
    ),
    (
        "",
        "Ctrl-h left, Ctrl-l right, Ctrl-w w other side, Ctrl-w c close",
    ),
    ("Command", ": lists every command: type what it does, Enter"),
    (
        "",
        ":42  :set nu  :set tw=80  :w notes.md  :marks  :noh  :q",
    ),
    (
        "Space",
        "/ keys   e outline   m marks   o open in its app   p settings   q close",
    ),
    (
        "",
        "f h headings   f g captions   f c citations   f a comments   f n notes",
    ),
    (
        "",
        "f l links   f e equations   f j jumps   f / grep   f w word   f r again",
    ),
    (
        "",
        "y y citekey   y r references   y d whole document   r t light/dark",
    ),
    (
        "",
        "r reading   z Zotero & citations   u toggles   w windows: wait for the list",
    ),
    (
        "Lists",
        "type to filter   Ctrl-j/k move   Enter go   Esc: a letter picks, / type",
    ),
    (
        "Other",
        "? this page   mouse: click, drag, wheel   5j 3l 2]a: counts work",
    ),
];

fn draw_help(f: &mut Frame, app: &mut App) {
    let lines: Vec<Line> = if app.vim {
        VIM_HELP
            .iter()
            .map(|(group, keys)| {
                Line::from(vec![
                    Span::styled(
                        format!("{group:<10}"),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(*keys),
                ])
            })
            .collect()
    } else {
        preset_help(&app.keymap)
            .into_iter()
            .map(Line::from)
            .collect()
    };
    let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 4;
    let height = lines.len() as u16 + 2;
    let screen = f.area();
    let area = Rect {
        x: screen.x + screen.width.saturating_sub(width) / 2,
        y: screen.y + screen.height.saturating_sub(height) / 2,
        width: width.min(screen.width),
        height: height.min(screen.height),
    };
    clear(f, area);
    // Scroll when the screen is too short for the whole list.
    let overflow = height.saturating_sub(area.height);
    app.help_scroll = app.help_scroll.min(overflow);
    let title = if overflow > 0 {
        " Keys (j/k scroll, any other key closes) "
    } else {
        " Keys (any key closes) "
    };
    let help = Paragraph::new(lines)
        .scroll((app.help_scroll, 0))
        .block(
            Block::default()
                .title(title)
                .borders(Borders::ALL)
                .border_style(theme::accent()),
        )
        .wrap(Wrap { trim: false });
    f.render_widget(help, area);
}

/// Help for the single-key presets, from the active keymap.
fn preset_help(keymap: &Keymap) -> Vec<String> {
    let groups: &[(&str, &[(Action, &str)])] = &[
        (
            "Navigation",
            &[
                (Action::ScrollUp, "Scroll up"),
                (Action::ScrollDown, "Scroll down"),
                (Action::PageUp, "Page up"),
                (Action::PageDown, "Page down"),
                (Action::HalfPageUp, "Half page up"),
                (Action::HalfPageDown, "Half page down"),
                (Action::GotoStart, "Go to start"),
                (Action::GotoEnd, "Go to end"),
            ],
        ),
        (
            "Search",
            &[
                (Action::EnterSearch, "Search"),
                (Action::SearchNext, "Next match"),
                (Action::SearchPrevious, "Previous match"),
                (Action::ToggleSearchState, "Hide or show highlights"),
            ],
        ),
        (
            "Other",
            &[
                (Action::ToggleOutline, "Outline"),
                (Action::FindFile, "Find a file"),
                (Action::FindInFolder, "Find a file in this folder"),
                (Action::NextTab, "Next tab"),
                (Action::PreviousTab, "Previous tab"),
                (Action::Copy, "Copy the document"),
                (Action::ToggleHelp, "Help"),
                (Action::Quit, "Close the tab, or quit"),
            ],
        ),
    ];
    let mut out = Vec::new();
    for (title, actions) in groups {
        out.push(format!("{title}:"));
        for (action, desc) in *actions {
            let keys = keymap.keys_for_action(*action);
            if !keys.is_empty() {
                out.push(format!("  {:<16} {desc}", keys.join(", ")));
            }
        }
        out.push(String::new());
    }
    out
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

    #[test]
    fn the_help_page_lists_the_space_menu() {
        use crate::vim::{hints::hints, KeyMode, PendingKind};
        let page: Vec<&str> = VIM_HELP
            .iter()
            .skip_while(|(group, _)| *group != "Space")
            .flat_map(|(_, keys)| keys.split("   "))
            .collect();
        let all: Vec<&str> = VIM_HELP.iter().map(|(_, keys)| *keys).collect();
        let all = all.join("   ");
        for group in [None, Some('f'), Some('b'), Some('y')] {
            for hint in hints(PendingKind::Leader { group }, KeyMode::Normal) {
                let keys = match group {
                    Some(g) => format!("{g} {}", hint.keys),
                    None => hint.keys.to_string(),
                };
                let listed = page.iter().any(|k| k.starts_with(&format!("{keys} ")));
                let elsewhere = all.contains(&format!("Space {keys} "));
                let opens_a_group = group.is_none() && hint.desc.starts_with('+');
                let in_group = opens_a_group && all.contains(&format!("   {keys} "));
                assert!(listed || elsewhere || in_group, "{keys}: {}", hint.desc);
            }
        }
    }

    #[test]
    fn the_help_page_fits_eighty_columns() {
        for (_, keys) in VIM_HELP {
            assert!(keys.width() + 10 + 2 <= 88, "{} {keys}", keys.width());
        }
    }
}

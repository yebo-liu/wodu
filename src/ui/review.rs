//! Review: Markup / Final / Original, the annotation sidebar, the `K` popup
//! and `gx`. See `docs/superpowers/specs/2026-12-15-review-view-design.md`.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Tabs, Wrap},
    Frame,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::App;
use crate::document::view::{view_in_place, with_notes, ViewMode};
use crate::document::{Citation, CitedItem, Document, NoteKind, Revision, RevisionKind};
use crate::layout::wrap::shown_address;
use crate::layout::{Anchor, AnchorKind, DocLayout, TextPos};
use crate::reader::review::{self, Selection, Target};
use crate::vim::{Command, ReviewKind, WindowCmd};

/// Sidebar width when the screen is wide enough.
const SIDEBAR_WIDTH: u16 = 42;
/// The narrowest sidebar worth showing.
const MIN_SIDEBAR: u16 = 24;
/// The text keeps at least this many columns next to the sidebar.
const MIN_TEXT: u16 = 40;

/// The document as `mode` reads it, with its notes at the end. Element
/// indices are the same in every mode.
pub fn derive(source: &Document, mode: ViewMode) -> Document {
    with_notes(view_in_place(source, mode))
}

/// True when any run is a tracked insertion or deletion.
pub fn has_changes(doc: &Document) -> bool {
    use crate::document::DocumentElement as E;
    doc.elements.iter().any(|e| match e {
        E::Paragraph { runs } => runs.iter().any(|r| r.meta.change.is_some()),
        E::List { items, .. } => items
            .iter()
            .any(|i| i.runs.iter().any(|r| r.meta.change.is_some())),
        _ => false,
    })
}

pub fn mode_name(mode: ViewMode) -> &'static str {
    match mode {
        ViewMode::Markup => "markup",
        ViewMode::Final => "final",
        ViewMode::Original => "original",
    }
}

pub fn parse_mode(s: &str) -> Option<ViewMode> {
    match s.trim().to_ascii_lowercase().as_str() {
        "markup" | "m" => Some(ViewMode::Markup),
        "final" | "f" => Some(ViewMode::Final),
        "original" | "o" => Some(ViewMode::Original),
        _ => None,
    }
}

/// Columns for the sidebar on a screen `total` wide; 0 when it does not fit.
pub fn sidebar_width(total: u16) -> u16 {
    let w = SIDEBAR_WIDTH.min(total / 3).max(MIN_SIDEBAR);
    if total.saturating_sub(w) < MIN_TEXT {
        0
    } else {
        w
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// Comments, changes and notes together, as Word's reviewing pane.
    All,
    Comments,
    Changes,
    Citations,
    Notes,
    /// The reader's own highlights.
    Own,
}

impl Tab {
    const ALL: [Tab; 6] = [
        Tab::All,
        Tab::Comments,
        Tab::Changes,
        Tab::Citations,
        Tab::Notes,
        Tab::Own,
    ];

    fn name(self) -> &'static str {
        match self {
            Tab::All => "All",
            Tab::Comments => "Comments",
            Tab::Changes => "Changes",
            Tab::Citations => "Citations",
            Tab::Notes => "Notes",
            Tab::Own => "Own",
        }
    }

    fn takes(self, doc: &Document, a: &Anchor) -> bool {
        match (self, a.kind) {
            (Tab::All, _) => [Tab::Comments, Tab::Changes, Tab::Notes, Tab::Own]
                .iter()
                .any(|t| t.takes(doc, a)),
            (Tab::Comments, AnchorKind::Comment) => {
                doc.comments.get(a.id).is_some_and(|c| c.parent.is_none())
            }
            (Tab::Changes, AnchorKind::Insert | AnchorKind::Delete) => true,
            (Tab::Citations, AnchorKind::Citation) => {
                doc.citations.get(a.id).is_some_and(|c| !c.bibliography)
            }
            (Tab::Notes, AnchorKind::Note) => true,
            (Tab::Own, AnchorKind::Own) => true,
            _ => false,
        }
    }
}

/// The review sidebar's state.
#[derive(Debug, Clone)]
pub struct Sidebar {
    pub tab: Tab,
    /// The selected entry while focused (it follows the cursor otherwise).
    pub selected: usize,
    pub focused: bool,
    /// `Ctrl-w` typed in the sidebar, waiting for its window key.
    pub ctrl_w: bool,
    pub state: ListState,
}

/// One sidebar entry.
pub struct Entry {
    pub anchor: Anchor,
    pub lines: Vec<Line<'static>>,
}

/// The `K` popup.
#[derive(Debug, Clone)]
pub struct Popup {
    pub title: String,
    pub lines: Vec<Line<'static>>,
    pub scroll: u16,
    /// The cited works listed, if any, with the line each starts on.
    pub works: Vec<CitedItem>,
    pub work_lines: Vec<usize>,
    /// The work `Enter`, `z`, `d` and `y` act on.
    pub selected: usize,
    /// Text columns and rows the popup had when last drawn.
    pub view: (usize, usize),
}

/// Entries of `tab`, in document order, laid out for `width` columns.
pub fn entries(doc: &Document, l: &DocLayout, tab: Tab, width: usize) -> Vec<Entry> {
    l.anchors
        .iter()
        .filter(|a| tab.takes(doc, a))
        .map(|a| Entry {
            anchor: *a,
            lines: match tab {
                Tab::All => named_lines(doc, l, a, width),
                _ => entry_lines(doc, l, a, width),
            },
        })
        .collect()
}

pub fn count(doc: &Document, l: &DocLayout, tab: Tab) -> usize {
    l.anchors.iter().filter(|a| tab.takes(doc, a)).count()
}

/// The entry at or before `t`: the one the cursor is in or has passed.
pub fn current(anchors: impl Iterator<Item = Anchor>, t: TextPos) -> usize {
    let mut cur = 0;
    for (i, a) in anchors.enumerate() {
        if a.start <= t {
            cur = i;
        } else {
            break;
        }
    }
    cur
}

fn dim() -> Style {
    crate::theme::muted()
}

/// What kind of mark `a` is, for a list that mixes them: its sign, its name
/// and its colour.
pub(super) fn kind_name(
    doc: &Document,
    l: &DocLayout,
    a: &Anchor,
) -> (String, &'static str, Color) {
    match a.kind {
        AnchorKind::Insert => ("✎".into(), "Inserted", Color::Green),
        AnchorKind::Delete => ("✎".into(), "Deleted", Color::Red),
        AnchorKind::Comment => {
            let done = doc.comments.get(a.id).is_some_and(|c| c.done);
            let sign = if done { "✓" } else { "❝" };
            (sign.into(), "Comment", Color::Yellow)
        }
        AnchorKind::Note => {
            let note = doc.notes.get(a.id);
            let name = match note.map(|n| n.kind) {
                Some(NoteKind::Endnote) => "Endnote",
                _ => "Footnote",
            };
            let number = note.map(|n| superscript(n.number)).unwrap_or_default();
            (number, name, Color::Blue)
        }
        AnchorKind::Citation => ("•".into(), "Citation", Color::Cyan),
        AnchorKind::Link => ("•".into(), "Link", Color::Blue),
        AnchorKind::Own => {
            let (r, g, b) = l.own[a.id].ink.rgb();
            ("■".into(), "Highlight", Color::Rgb(r, g, b))
        }
    }
}

/// An entry of the tab that shows every kind: what it is and who made it,
/// then its text.
fn named_lines(doc: &Document, l: &DocLayout, a: &Anchor, width: usize) -> Vec<Line<'static>> {
    let (sign, name, color) = kind_name(doc, l, a);
    let by = match a.kind {
        AnchorKind::Insert | AnchorKind::Delete => who(&l.changes[a.id]),
        AnchorKind::Comment => {
            let c = &doc.comments[a.id];
            by_whom(&c.author, &c.date)
        }
        AnchorKind::Own => short_date(&l.own[a.id].made),
        _ => String::new(),
    };
    let head = format!("{sign} {name}");
    let bold = Style::default().add_modifier(Modifier::BOLD);
    let mut spans = match a.kind {
        // Its colour is one to write on, not to write in.
        AnchorKind::Own => vec![
            Span::styled(format!("{sign} "), Style::default().fg(color)),
            Span::styled(truncate(name, width.saturating_sub(2)), bold),
        ],
        _ => vec![Span::styled(truncate(&head, width), bold.fg(color))],
    };
    let room = width.saturating_sub(head.width() + 3);
    if !by.is_empty() && room > 3 {
        // Without the year when the whole date does not fit.
        let by = match by.rsplit_once(' ') {
            Some((short, _)) if by.width() > room && by.contains(" · ") => short,
            _ => &by,
        };
        spans.push(Span::styled(format!(" · {}", truncate(by, room)), dim()));
    }
    let mut out = vec![Line::from(spans)];
    match a.kind {
        // The same as in its own tab, below the line that names its author.
        AnchorKind::Comment | AnchorKind::Own => {
            out.extend(entry_lines(doc, l, a, width).into_iter().skip(1))
        }
        AnchorKind::Insert | AnchorKind::Delete => {
            let text = changed_text(l, a);
            for s in wrap_text(&text, width.saturating_sub(2), 2) {
                out.push(Line::styled(format!("  {s}"), Style::default().fg(color)));
            }
            out.push(Line::raw(""));
        }
        AnchorKind::Note => {
            let text = &doc.notes[a.id].text;
            for s in wrap_text(text, width.saturating_sub(2), 3) {
                out.push(Line::raw(format!("  {s}")));
            }
            out.push(Line::raw(""));
        }
        _ => return entry_lines(doc, l, a, width),
    }
    out
}

/// The text a change covers, or words for it when there is nothing to see.
pub(super) fn changed_text(l: &DocLayout, a: &Anchor) -> String {
    let text = anchor_text(l, a);
    if text.trim().is_empty() {
        "(space or line break)".into()
    } else {
        text
    }
}

fn entry_lines(doc: &Document, l: &DocLayout, a: &Anchor, width: usize) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    match a.kind {
        AnchorKind::Comment => {
            let c = &doc.comments[a.id];
            let mut head = Style::default().add_modifier(Modifier::BOLD);
            let mut body = Style::default();
            let mark = if c.done {
                head = head.patch(dim());
                body = dim();
                "✓"
            } else {
                "•"
            };
            out.push(Line::styled(
                truncate(
                    &format!("{mark} {} · {}", c.author, short_date(&c.date)),
                    width,
                ),
                head,
            ));
            for s in wrap_text(&c.text, width.saturating_sub(2), 3) {
                out.push(Line::styled(format!("  {s}"), body));
            }
            for r in doc.comments.iter().filter(|r| r.parent == Some(a.id)) {
                let text = format!("{}: {}", r.author, r.text);
                for (n, s) in wrap_text(&text, width.saturating_sub(4), 2)
                    .into_iter()
                    .enumerate()
                {
                    let lead = if n == 0 { "  ↳ " } else { "    " };
                    out.push(Line::styled(format!("{lead}{s}"), body));
                }
            }
        }
        AnchorKind::Insert | AnchorKind::Delete => {
            let rev = &l.changes[a.id];
            let (sign, color) = match rev.kind {
                RevisionKind::Insert => ("+ ", Color::Green),
                RevisionKind::Delete => ("− ", Color::Red),
            };
            let text = changed_text(l, a);
            out.push(Line::from(vec![
                Span::styled(sign, Style::default().fg(color)),
                Span::styled(
                    truncate(&text, width.saturating_sub(2)),
                    Style::default().fg(color),
                ),
            ]));
            out.push(Line::styled(
                truncate(&format!("  {}", who(rev)), width),
                dim(),
            ));
        }
        AnchorKind::Citation => {
            let c = &doc.citations[a.id];
            let shown = if c.text.trim().is_empty() {
                anchor_text(l, a)
            } else {
                c.text.clone()
            };
            out.push(Line::styled(
                truncate(&shown, width),
                crate::theme::accent(),
            ));
            if let Some(item) = c.items.first() {
                let more = match c.items.len() {
                    1 => String::new(),
                    n => format!(" (+{} more)", n - 1),
                };
                let title = item.title.clone().unwrap_or_default();
                out.push(Line::styled(
                    truncate(&format!("  {title}{more}"), width),
                    dim(),
                ));
            }
        }
        AnchorKind::Note => {
            let n = &doc.notes[a.id];
            let text = format!("{} {}", superscript(n.number), n.text);
            for s in wrap_text(&text, width, 2) {
                out.push(Line::raw(s));
            }
        }
        AnchorKind::Link => {
            out.push(Line::raw(truncate(&shown_address(&l.links[a.id]), width)));
        }
        AnchorKind::Own => {
            let h = &l.own[a.id];
            let (sign, _, color) = kind_name(doc, l, a);
            let date = truncate(&short_date(&h.made), width.saturating_sub(2));
            out.push(Line::from(vec![
                Span::styled(format!("{sign} "), Style::default().fg(color)),
                Span::styled(date, dim()),
            ]));
            // With a note, its words only say what it is about.
            let (rows, style) = match h.note.is_empty() {
                true => (3, Style::default()),
                false => (1, dim()),
            };
            for s in wrap_text(&h.words(), width.saturating_sub(2), rows) {
                out.push(Line::styled(format!("  {s}"), style));
            }
            for s in wrap_text(&h.note, width.saturating_sub(2), 4) {
                out.push(Line::raw(format!("  {s}")));
            }
        }
    }
    out.push(Line::raw(""));
    out
}

/// Whether `block` is a figure, or a diagram drawn as one.
fn is_picture(block: &crate::layout::Block) -> bool {
    block.kind == crate::layout::BlockKind::Figure
}

/// What `y` copies for the selected item: a comment with its author (only
/// its text for `yy`), a citation's full references, a link's address, a
/// note's text, the changed text, or a figure's, table's, equation's or
/// heading's own line.
pub(super) fn item_text(
    doc: &Document,
    l: &DocLayout,
    sel: Selection,
    anchors: &[Anchor],
    comment_only: bool,
) -> Option<String> {
    let a = anchors.first();
    let text = match (sel.target, a) {
        (_, Some(a)) if a.kind == AnchorKind::Own => {
            let h = l.own.get(a.id)?;
            match comment_only && !h.note.is_empty() {
                true => h.note.clone(),
                false => h.text.join("\n\n"),
            }
        }
        (Target::Review(ReviewKind::Comment), Some(a)) => {
            let c = doc.comments.get(a.id)?;
            if comment_only {
                c.text.clone()
            } else {
                format!("{}: {}", c.author, c.text)
            }
        }
        (Target::Review(ReviewKind::Citation), Some(a)) => {
            let c = doc.citations.get(a.id)?;
            let refs: Vec<String> = c.items.iter().map(reference).collect();
            if refs.is_empty() {
                c.text.clone()
            } else {
                refs.join("\n")
            }
        }
        (Target::Review(ReviewKind::Link), Some(a)) => shown_address(l.links.get(a.id)?),
        (Target::Review(ReviewKind::Note), Some(a)) => doc.notes.get(a.id)?.text.clone(),
        (Target::Review(ReviewKind::Change), Some(a)) => anchor_text(l, a),
        _ => {
            let block = l.blocks.get(sel.at.block)?;
            // A diagram is its code.
            let code = block.source.as_deref().filter(|_| is_picture(block));
            code.unwrap_or(&block.text).trim().to_string()
        }
    };
    Some(text).filter(|t| !t.trim().is_empty())
}

/// The text an anchor covers, on one line (the first block only when it
/// spans several).
pub(super) fn anchor_text(l: &DocLayout, a: &Anchor) -> String {
    let Some(block) = l.blocks.get(a.start.block) else {
        return String::new();
    };
    let end = if a.end.block == a.start.block {
        (a.end.ch + 1).min(block.len)
    } else {
        block.len
    };
    let start = a.start.ch.min(end);
    let mut s: String = block.chars[start..end]
        .iter()
        .map(|&c| if c == '\n' || c == '\t' { ' ' } else { c })
        .collect();
    if a.end.block != a.start.block {
        s.push_str(" …");
    }
    s
}

pub(super) fn who(rev: &Revision) -> String {
    by_whom(&rev.author, &rev.date)
}

fn by_whom(author: &str, date: &str) -> String {
    let date = short_date(date);
    match (author.is_empty(), date.is_empty()) {
        (false, false) => format!("{author} · {date}"),
        (false, true) => author.into(),
        (true, _) => date,
    }
}

/// "2023-01-25T10:31:00Z" → "25 Jan 2023"; other text is kept.
pub fn short_date(date: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let d = date.get(..10).unwrap_or(date);
    let mut parts = d.split('-');
    let parsed = (|| {
        let y: u32 = parts.next()?.parse().ok()?;
        let m: usize = parts.next()?.parse().ok()?;
        let day: u32 = parts.next()?.parse().ok()?;
        let month = MONTHS.get(m.checked_sub(1)?)?;
        Some(format!("{day} {month} {y}"))
    })();
    parsed.unwrap_or_else(|| date.to_string())
}

pub fn superscript(n: usize) -> String {
    const DIGITS: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    n.to_string()
        .chars()
        .map(|c| DIGITS[c.to_digit(10).unwrap_or(0) as usize])
        .collect()
}

/// Cut `s` to `width` columns, ending in `…` when cut.
pub fn truncate(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if w + cw + 1 > width {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

/// Word-wrap `s` (newlines become spaces) to `width`, at most `max` lines;
/// the last line ends in `…` when text is left over.
pub fn wrap_text(s: &str, width: usize, max: usize) -> Vec<String> {
    let width = width.max(4);
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        if !cur.is_empty() && cur.width() + 1 + word.width() > width {
            lines.push(truncate(&std::mem::take(&mut cur), width));
            if lines.len() == max {
                let last = lines.pop().unwrap_or_default();
                lines.push(truncate(&format!("{last}…"), width));
                return lines;
            }
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(truncate(&cur, width));
    }
    lines
}

/// "Doe, J., Roe, R. & Poe, P. (2019). Title. Journal, 12(2), 143–147. https://doi.org/…"
pub fn reference(item: &CitedItem) -> String {
    if let Some(r) = &item.reference {
        return r.clone();
    }
    if let (Some(key), None, true) = (&item.citekey, &item.title, item.authors.is_empty()) {
        return format!("@{key}");
    }
    let mut s = String::new();
    let n = item.authors.len();
    let authors = match n {
        0 => String::new(),
        1 => item.authors[0].clone(),
        2..=6 => format!(
            "{} & {}",
            item.authors[..n - 1].join("; "),
            item.authors[n - 1]
        ),
        _ => format!("{} et al.", item.authors[..6].join("; ")),
    };
    s.push_str(&authors);
    if let Some(y) = &item.year {
        s.push_str(&format!(" ({y})"));
    }
    if !s.is_empty() {
        s.push_str(if s.ends_with('.') { " " } else { ". " });
    }
    if let Some(t) = &item.title {
        s.push_str(t.trim_end_matches('.'));
        s.push_str(". ");
    }
    if let Some(c) = &item.container {
        s.push_str(c);
        if let Some(v) = &item.volume {
            s.push_str(&format!(", {v}"));
        }
        if let Some(i) = &item.issue {
            s.push_str(&format!("({i})"));
        }
        if let Some(p) = &item.pages {
            s.push_str(&format!(", {p}"));
        }
        s.push_str(". ");
    }
    if let Some(d) = &item.doi {
        s.push_str(&doi_url(d));
    } else if let Some(u) = &item.url {
        s.push_str(u);
    }
    s.trim().to_string()
}

/// A DOI as a URL (left alone when it already is one).
pub fn doi_url(doi: &str) -> String {
    let d = doi.trim();
    if d.starts_with("http://") || d.starts_with("https://") {
        d.to_string()
    } else {
        format!("https://doi.org/{}", d.trim_start_matches("doi:"))
    }
}

/// Where `gx` goes for these anchors: a link's URL, or the first cited work
/// with a DOI or URL.
pub fn open_target(doc: &Document, l: &DocLayout, anchors: &[Anchor]) -> Option<String> {
    for a in anchors {
        match a.kind {
            AnchorKind::Link => return l.links.get(a.id).cloned(),
            AnchorKind::Citation => {
                let c: &Citation = doc.citations.get(a.id)?;
                let target = c
                    .items
                    .iter()
                    .find_map(|i| i.doi.as_deref().map(doi_url).or_else(|| i.url.clone()));
                if target.is_some() {
                    return target;
                }
            }
            _ => {}
        }
    }
    None
}

/// The popup for anchors under the cursor, innermost first.
pub fn popup(doc: &Document, l: &DocLayout, anchors: &[Anchor]) -> Option<Popup> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut kinds: Vec<&str> = Vec::new();
    let bold = Style::default().add_modifier(Modifier::BOLD);
    let mut seen_threads = Vec::new();
    let mut works = Vec::new();
    let mut work_lines = Vec::new();
    for a in anchors {
        if !lines.is_empty() {
            lines.push(Line::raw(""));
        }
        match a.kind {
            AnchorKind::Comment => {
                let mut root = a.id;
                while let Some(p) = doc.comments.get(root).and_then(|c| c.parent) {
                    root = p;
                }
                if seen_threads.contains(&root) {
                    continue;
                }
                seen_threads.push(root);
                kinds.push("Comment");
                let thread = std::iter::once(root).chain(
                    (0..doc.comments.len()).filter(|&i| doc.comments[i].parent == Some(root)),
                );
                for (n, i) in thread.enumerate() {
                    let c = &doc.comments[i];
                    let lead = if n == 0 { "" } else { "↳ " };
                    let done = if c.done { "  ✓ resolved" } else { "" };
                    lines.push(Line::from(vec![
                        Span::styled(format!("{lead}{}", c.author), bold),
                        Span::styled(format!(" · {}{done}", short_date(&c.date)), dim()),
                    ]));
                    for p in c.text.lines() {
                        lines.push(Line::raw(format!("{}{p}", if n == 0 { "" } else { "  " })));
                    }
                }
            }
            AnchorKind::Insert | AnchorKind::Delete => {
                let rev = &l.changes[a.id];
                let (what, color) = match rev.kind {
                    RevisionKind::Insert => ("Inserted", Color::Green),
                    RevisionKind::Delete => ("Deleted", Color::Red),
                };
                kinds.push("Change");
                lines.push(Line::from(vec![
                    Span::styled(what, bold.fg(color)),
                    Span::styled(format!(" by {}", who(rev)), dim()),
                ]));
                lines.push(Line::styled(anchor_text(l, a), Style::default().fg(color)));
            }
            AnchorKind::Citation => {
                let c = &doc.citations[a.id];
                kinds.push("Citation");
                if c.bibliography {
                    lines.push(Line::styled("Bibliography", bold));
                    continue;
                }
                let shown = if c.text.trim().is_empty() {
                    anchor_text(l, a)
                } else {
                    c.text.clone()
                };
                lines.push(Line::styled(shown, bold.patch(crate::theme::accent())));
                if c.items.is_empty() {
                    lines.push(Line::styled("No details stored with this citation", dim()));
                }
                for item in &c.items {
                    work_lines.push(lines.len());
                    works.push(item.clone());
                    lines.push(Line::raw(format!("• {}", reference(item))));
                }
            }
            AnchorKind::Note => {
                let n = &doc.notes[a.id];
                let kind = match n.kind {
                    NoteKind::Footnote => "Footnote",
                    NoteKind::Endnote => "Endnote",
                };
                kinds.push(kind);
                lines.push(Line::styled(format!("{kind} {}", n.number), bold));
                for p in n.text.lines() {
                    lines.push(Line::raw(p.to_string()));
                }
            }
            AnchorKind::Link => {
                kinds.push("Link");
                lines.push(Line::styled("Link", bold));
                let address = shown_address(&l.links[a.id]);
                lines.push(Line::styled(address, crate::theme::accent()));
            }
            AnchorKind::Own => {
                let h = &l.own[a.id];
                let (sign, name, color) = kind_name(doc, l, a);
                kinds.push(name);
                lines.push(Line::from(vec![
                    Span::styled(format!("{sign} "), Style::default().fg(color)),
                    Span::styled(short_date(&h.made), dim()),
                ]));
                lines.push(Line::styled(h.words(), dim()));
                lines.extend(h.note.lines().map(|p| Line::raw(p.to_string())));
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    kinds.dedup();
    if !works.is_empty() {
        lines.push(Line::raw(""));
        let keys = if works.len() > 1 {
            "j/k choose · Enter open · z Zotero · d reference list · y copy"
        } else {
            "Enter open · z Zotero · d reference list · y copy"
        };
        lines.push(Line::styled(keys, dim()));
    }
    Some(Popup {
        title: format!(" {} ", kinds.join(" · ")),
        lines,
        scroll: 0,
        works,
        work_lines,
        selected: 0,
        view: (1, 1),
    })
}

/// Start the system opener on `target` (`WODU_OPENER` overrides it).
pub fn open_external(target: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let mut cmd = if let Some(opener) = crate::config::env_var("OPENER") {
        let mut c = Command::new(opener);
        c.arg(target);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(target);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", "", target]);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(target);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open {target}: {e}"))
}

impl Popup {
    /// Scroll so the selected work is in view.
    fn show_selected(&mut self) {
        let Some(&line) = self.work_lines.get(self.selected) else {
            return;
        };
        let (w, h) = self.view;
        let rows = |l: &Line| l.width().max(1).div_ceil(w.max(1));
        let before: usize = self.lines[..line].iter().map(rows).sum();
        let own = rows(&self.lines[line]);
        let scroll = self.scroll as usize;
        if before < scroll {
            self.scroll = before as u16;
        } else if before + own > scroll + h {
            self.scroll = (before + own).saturating_sub(h) as u16;
        }
    }
}

impl App {
    /// Open a cited work's DOI or URL.
    fn open_work(&mut self, item: &CitedItem) {
        let target = item
            .doi
            .as_deref()
            .map(doi_url)
            .or_else(|| item.url.clone());
        match target {
            Some(url) => match open_external(&url) {
                Ok(()) => self.message = Some(format!("Opening {url}")),
                Err(e) => self.error(e),
            },
            None => self.message = Some("This work has no DOI or URL".into()),
        }
    }

    /// Show a cited work in Zotero.
    fn zotero_open(&mut self, item: &CitedItem) {
        let name = item
            .title
            .clone()
            .or_else(|| item.authors.first().cloned())
            .unwrap_or_else(|| "this work".into());
        match crate::zotero::find(item) {
            Ok(Some(url)) => match open_external(&url) {
                Ok(()) => {
                    self.message = Some(format!("Showing in Zotero: {}", truncate(&name, 60)))
                }
                Err(e) => self.error(e),
            },
            Ok(None) => {
                self.message = Some(format!(
                    "Not in your Zotero library: {}",
                    truncate(&name, 60)
                ))
            }
            Err(e) => self.error(e),
        }
    }

    /// Jump to a cited work's entry in the reference list.
    fn goto_reference(&mut self, item: &CitedItem) {
        match review::bibliography_entry(&self.tab.document, &self.tab.layout, item) {
            Some(t) => self.tab.reader.goto_text(&self.tab.layout, t, true),
            None => self.message = Some("Not found in the reference list".into()),
        }
    }

    /// `gd`: from a citation to its reference-list entry, from a note
    /// reference to the note.
    fn goto_target(&mut self) {
        let t = self.tab.layout.text_pos(self.tab.reader.cursor);
        for a in review::at(&self.tab.layout, t) {
            match a.kind {
                AnchorKind::Note => {
                    if let Some(to) = review::note_entry(&self.tab.document, &self.tab.layout, a.id)
                    {
                        self.tab.reader.goto_text(&self.tab.layout, to, true);
                        return;
                    }
                }
                AnchorKind::Citation => {
                    let Some(c) = self.tab.document.citations.get(a.id) else {
                        continue;
                    };
                    if c.bibliography {
                        continue;
                    }
                    let found = c.items.iter().find_map(|item| {
                        review::bibliography_entry(&self.tab.document, &self.tab.layout, item)
                    });
                    match found {
                        Some(to) => self.tab.reader.goto_text(&self.tab.layout, to, true),
                        None => self.message = Some("Not found in the reference list".into()),
                    }
                    return;
                }
                AnchorKind::Link if self.tab.layout.links[a.id].starts_with('#') => {
                    self.message = Some("Links to bookmarks are not followed yet".into());
                    return;
                }
                _ => {}
            }
        }
        self.message = Some("Nothing to go to here (gd works on citations and notes)".into());
    }

    /// `gz`: the cited work in Zotero; with several works, choose in the popup.
    fn open_in_zotero(&mut self) {
        let t = self.tab.layout.text_pos(self.tab.reader.cursor);
        let anchors = review::at(&self.tab.layout, t);
        let citation = anchors.iter().find(|a| {
            a.kind == AnchorKind::Citation
                && self
                    .tab
                    .document
                    .citations
                    .get(a.id)
                    .is_some_and(|c| !c.bibliography && !c.items.is_empty())
        });
        let Some(a) = citation else {
            self.message = Some("No cited work here".into());
            return;
        };
        let items = &self.tab.document.citations[a.id].items;
        if items.len() == 1 {
            let item = items[0].clone();
            return self.zotero_open(&item);
        }
        self.tab.popup = popup(&self.tab.document, &self.tab.layout, &[*a]);
        self.message = Some("Choose a work with j/k, then z".into());
    }

    /// A command the reader passed on.
    pub(super) fn app_command(&mut self, cmd: Command) {
        match cmd {
            Command::CycleReview => {
                let next = match self.tab.review {
                    ViewMode::Markup => ViewMode::Final,
                    ViewMode::Final => ViewMode::Original,
                    ViewMode::Original => ViewMode::Markup,
                };
                self.set_review(next);
                self.message = Some(format!("Review: {}", mode_name(next)));
            }
            Command::ToggleSidebar => self.toggle_sidebar(),
            Command::Popup => {
                let t = self.tab.layout.text_pos(self.tab.reader.cursor);
                let anchors = review::at(&self.tab.layout, t);
                self.look_up_citekeys(&anchors);
                match popup(&self.tab.document, &self.tab.layout, &anchors) {
                    Some(p) => self.tab.popup = Some(p),
                    None => self.message = Some("Nothing to show here".into()),
                }
            }
            Command::OpenLink => {
                let t = self.tab.layout.text_pos(self.tab.reader.cursor);
                let anchors = review::at(&self.tab.layout, t);
                // A citation of several works that can be opened: choose one.
                self.look_up_citekeys(&anchors);
                let choice = anchors.iter().find(|a| {
                    a.kind == AnchorKind::Link
                        || (a.kind == AnchorKind::Citation
                            && self.tab.document.citations.get(a.id).is_some_and(|c| {
                                c.items
                                    .iter()
                                    .filter(|i| i.doi.is_some() || i.url.is_some())
                                    .count()
                                    > 1
                            }))
                });
                if let Some(a) = choice.filter(|a| a.kind == AnchorKind::Citation) {
                    self.tab.popup = popup(&self.tab.document, &self.tab.layout, &[*a]);
                    self.message = Some("Choose a work with j/k, then Enter".into());
                    return;
                }
                match open_target(&self.tab.document, &self.tab.layout, &anchors) {
                    Some(link) => self.follow(&link),
                    None => self.message = Some("No link here".into()),
                }
            }
            Command::Window(w) => self.window(w),
            Command::GotoTarget => self.goto_target(),
            Command::References => self.references(),
            Command::Activate => self.activate(),
            Command::YankItem { comment } => self.yank_item(comment),
            Command::OpenInZotero => self.open_in_zotero(),
            Command::Leader(cmd) => self.leader(cmd),
            Command::Highlight(ink) => self.highlight(ink),
            Command::HighlightWithNote => self.highlight_with_note(),
            Command::DeleteHighlight => {
                let again = self.deleting.take();
                self.delete_highlight(again);
            }
            _ => {}
        }
    }

    /// `Enter`, or a hint chosen with `f`: the selected item's default
    /// action. A link opens, a citation, comment, change or note shows its
    /// details, anything else comes to the top of the screen.
    fn activate(&mut self) {
        let Some((sel, _)) = self.tab.reader.selected(&self.tab.layout) else {
            // A closed callout or the properties at the top open.
            let l = &self.tab.layout;
            let here = l.text_pos(self.tab.reader.cursor).block;
            let fold = l.blocks.get(here).filter(|b| {
                b.kind == crate::layout::BlockKind::Fold
                    && self.tab.reader.folds.contains(&b.element)
            });
            if fold.is_some() {
                let open = Command::Fold(crate::vim::Fold::Open);
                self.tab.reader.apply(&self.tab.layout, open);
                return;
            }
            self.message = Some("Nothing selected: ]a ]r ]f ]s or f select something".into());
            return;
        };
        if let Some(id) = self.own_selected().map(|(_, h)| h.id) {
            return self.open_note(id);
        }
        match sel.target {
            Target::Review(ReviewKind::Link) => self.app_command(Command::OpenLink),
            Target::Review(
                ReviewKind::Citation | ReviewKind::Comment | ReviewKind::Change | ReviewKind::Note,
            ) => self.app_command(Command::Popup),
            _ => {
                let block = self.tab.layout.blocks.get(sel.at.block);
                let code = block
                    .filter(|b| is_picture(b))
                    .and_then(|b| b.source.clone());
                if let Some(code) = code {
                    return self.open_diagram(&code);
                }
                self.tab.reader.preview(&self.tab.layout, sel.at);
                if self.tab.reader.refold {
                    self.sync_layout();
                    self.tab.reader.preview(&self.tab.layout, sel.at);
                }
                self.tab.reader.park(&self.tab.layout);
            }
        }
    }

    /// The picture of a diagram in the app that shows pictures, where a large
    /// one can be looked at closely.
    fn open_diagram(&mut self, code: &str) {
        use crate::mermaid::picture::{pictures, Paper};
        let made = pictures(&[code], Paper::White).pop().flatten();
        let opened = match made {
            Some(file) => open_external(&file.to_string_lossy()),
            None => Err("The diagram has no picture".to_string()),
        };
        match opened {
            Ok(()) => self.message = Some("Opened the diagram".into()),
            Err(e) => self.error(e),
        }
    }

    /// `y` / `yy` in normal mode: copy the selected item, or the paragraph at
    /// the top of the screen when nothing is selected.
    fn yank_item(&mut self, comment_only: bool) {
        let l = &self.tab.layout;
        let text = match self.tab.reader.selected(l) {
            Some((sel, anchors)) => item_text(&self.tab.document, l, sel, &anchors, comment_only),
            None => {
                let at = l.text_pos(self.tab.reader.cursor);
                l.blocks
                    .get(at.block)
                    .map(|b| b.text.trim().to_string())
                    .filter(|t| !t.is_empty())
            }
        };
        match text {
            Some(text) => {
                let n = text.chars().count();
                self.message = Some(match self.copy(&text) {
                    Ok(()) => format!("{n} characters copied"),
                    Err(e) => e,
                });
            }
            None => self.message = Some("Nothing to copy here".into()),
        }
    }

    /// Read the document as `mode`. Element and block indices do not change
    /// between modes, so the cursor, marks and folds stay put.
    pub(super) fn set_review(&mut self, mode: ViewMode) {
        if mode == self.tab.review {
            return;
        }
        self.tab.review = mode;
        // Character positions differ between views: the selection would
        // point at other text.
        self.tab.reader.selection = None;
        self.tab.document = derive(&self.tab.source, mode);
        self.tab.relayout_needed = true;
    }

    fn toggle_sidebar(&mut self) {
        if self.tab.sidebar.take().is_some() {
            return;
        }
        let tab = Tab::ALL
            .into_iter()
            .find(|&t| count(&self.tab.document, &self.tab.layout, t) > 0);
        match tab {
            Some(tab) => {
                self.tab.sidebar = Some(Sidebar {
                    tab,
                    selected: 0,
                    focused: false,
                    ctrl_w: false,
                    state: ListState::default(),
                })
            }
            None => {
                self.message = Some("No comments, changes, citations, notes or highlights".into());
            }
        }
    }

    /// Show the sidebar on `tab`; again on the same tab hides it.
    pub(super) fn sidebar_on(&mut self, tab: Tab) {
        if self.tab.sidebar.as_ref().is_some_and(|s| s.tab == tab) {
            self.tab.sidebar = None;
            return;
        }
        if count(&self.tab.document, &self.tab.layout, tab) == 0 {
            self.message = Some(format!("No {} here", tab.name().to_lowercase()));
            return;
        }
        let t = self.tab.layout.text_pos(self.tab.reader.cursor);
        let anchors = self
            .tab
            .layout
            .anchors
            .iter()
            .filter(|a| tab.takes(&self.tab.document, a))
            .copied();
        self.tab.sidebar = Some(Sidebar {
            tab,
            selected: current(anchors, t),
            focused: false,
            ctrl_w: false,
            state: ListState::default(),
        });
    }

    /// The full references of the works cited under the cursor.
    pub(super) fn cited_references(&self) -> Vec<String> {
        let t = self.tab.layout.text_pos(self.tab.reader.cursor);
        review::at(&self.tab.layout, t)
            .iter()
            .filter(|a| a.kind == AnchorKind::Citation)
            .filter_map(|a| self.tab.document.citations.get(a.id))
            .flat_map(|c| c.items.iter().map(reference))
            .collect()
    }

    /// From the text: to the outline on its left, the review sidebar on its
    /// right, or whichever is open.
    fn window(&mut self, w: WindowCmd) {
        let outline = self.tab.outline_bar.is_some();
        let to_outline = match w {
            WindowCmd::Close => {
                // The review sidebar first, as it was opened for a moment.
                if self.tab.sidebar.take().is_none() {
                    self.tab.outline_bar = None;
                }
                return;
            }
            WindowCmd::Left => {
                if !outline {
                    return;
                }
                true
            }
            WindowCmd::Right => false,
            WindowCmd::Next | WindowCmd::Previous => self.tab.sidebar.is_none() && outline,
        };
        if to_outline {
            return self.focus_outline();
        }
        let Some(s) = &mut self.tab.sidebar else {
            self.message = Some("No sidebar (R opens it, o the outline)".into());
            return;
        };
        s.selected = s.state.selected().unwrap_or(0);
        s.focused = true;
    }

    /// A key for the popup; it always takes the key.
    pub(super) fn popup_key(&mut self, key: KeyEvent) {
        let Some(p) = &mut self.tab.popup else { return };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if !p.works.is_empty() {
            let item = p.works[p.selected.min(p.works.len() - 1)].clone();
            match key.code {
                KeyCode::Char('j') | KeyCode::Down if p.works.len() > 1 => {
                    p.selected = (p.selected + 1).min(p.works.len() - 1);
                    p.show_selected();
                    return;
                }
                KeyCode::Char('k') | KeyCode::Up if p.works.len() > 1 => {
                    p.selected = p.selected.saturating_sub(1);
                    p.show_selected();
                    return;
                }
                KeyCode::Enter | KeyCode::Char('o' | 'x') => {
                    self.tab.popup = None;
                    return self.open_work(&item);
                }
                KeyCode::Char('z') => {
                    self.tab.popup = None;
                    return self.zotero_open(&item);
                }
                KeyCode::Char('d') if !ctrl => {
                    self.tab.popup = None;
                    return self.goto_reference(&item);
                }
                KeyCode::Char('y') => {
                    self.tab.popup = None;
                    let text = reference(&item);
                    self.message = Some(match self.copy(&text) {
                        Ok(()) => "Copied the reference".into(),
                        Err(e) => e,
                    });
                    return;
                }
                _ => {}
            }
        }
        let Some(p) = &mut self.tab.popup else { return };
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => p.scroll = p.scroll.saturating_add(1),
            KeyCode::Char('k') | KeyCode::Up => p.scroll = p.scroll.saturating_sub(1),
            KeyCode::Char('d') if ctrl => p.scroll = p.scroll.saturating_add(10),
            KeyCode::Char('u') if ctrl => p.scroll = p.scroll.saturating_sub(10),
            KeyCode::Char('g') => p.scroll = 0,
            _ => self.tab.popup = None,
        }
    }

    /// A key while the sidebar has focus.
    pub(super) fn sidebar_key(&mut self, key: KeyEvent) -> bool {
        let width = self.sidebar_entry_width();
        let Some(s) = &mut self.tab.sidebar else {
            return false;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if std::mem::take(&mut s.ctrl_w) {
            match key.code {
                KeyCode::Char('w' | 'h' | 'p') => s.focused = false,
                KeyCode::Char('c' | 'q' | 'o') => self.tab.sidebar = None,
                _ => {}
            }
            return false;
        }
        let list = entries(&self.tab.document, &self.tab.layout, s.tab, width);
        let last = list.len().saturating_sub(1);
        match key.code {
            KeyCode::Char('w') if ctrl => s.ctrl_w = true,
            // LazyVim's window keys: back to the text.
            KeyCode::Char('h') if ctrl => s.focused = false,
            KeyCode::Char('l') if ctrl => {}
            KeyCode::Char('j') | KeyCode::Down => s.selected = (s.selected + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => s.selected = s.selected.saturating_sub(1),
            KeyCode::Char('d') if ctrl => s.selected = (s.selected + 10).min(last),
            KeyCode::Char('u') if ctrl => s.selected = s.selected.saturating_sub(10),
            KeyCode::Char('g') | KeyCode::Home => s.selected = 0,
            KeyCode::Char('G') | KeyCode::End => s.selected = last,
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Tab => {
                self.switch_tab(true);
            }
            KeyCode::Char('h') | KeyCode::Left | KeyCode::BackTab => {
                self.switch_tab(false);
            }
            KeyCode::Enter | KeyCode::Char('o') | KeyCode::Char(' ') => {
                if let Some(e) = list.get(s.selected) {
                    let at = e.anchor.start;
                    self.tab.reader.goto_text(&self.tab.layout, at, true);
                }
            }
            KeyCode::Char('K') => {
                if let Some(e) = list.get(s.selected) {
                    self.tab.popup = popup(&self.tab.document, &self.tab.layout, &[e.anchor]);
                }
            }
            KeyCode::Esc => s.focused = false,
            KeyCode::Char('q') | KeyCode::Char('R') => self.tab.sidebar = None,
            KeyCode::Char(':') => {
                s.focused = false;
                self.open_cmdline("");
            }
            _ => {}
        }
        false
    }

    /// A click at screen cell (`x`, `y`): over a sidebar entry, move the
    /// text cursor to it. True when the click was on the sidebar.
    pub(super) fn sidebar_click(&mut self, x: u16, y: u16) -> bool {
        let area = self.tab.sidebar_area;
        if self.tab.sidebar.is_none() || !area.contains(ratatui::layout::Position { x, y }) {
            return false;
        }
        let width = self.sidebar_entry_width();
        let Some(s) = &mut self.tab.sidebar else {
            return false;
        };
        // Below the border and the tab row.
        let Some(mut row) = y.checked_sub(area.y + 2).map(usize::from) else {
            return true;
        };
        let list = entries(&self.tab.document, &self.tab.layout, s.tab, width);
        for (i, e) in list.iter().enumerate().skip(s.state.offset()) {
            if row < e.lines.len() {
                s.selected = i;
                let at = e.anchor.start;
                self.tab.reader.goto_text(&self.tab.layout, at, true);
                return true;
            }
            row -= e.lines.len();
        }
        true
    }

    fn switch_tab(&mut self, forward: bool) {
        let t = self.tab.layout.text_pos(self.tab.reader.cursor);
        let Some(s) = &mut self.tab.sidebar else {
            return;
        };
        let i = Tab::ALL.iter().position(|&x| x == s.tab).unwrap_or(0);
        for step in 1..=Tab::ALL.len() {
            let j = if forward {
                (i + step) % Tab::ALL.len()
            } else {
                (i + Tab::ALL.len() - step) % Tab::ALL.len()
            };
            let tab = Tab::ALL[j];
            if count(&self.tab.document, &self.tab.layout, tab) > 0 {
                s.tab = tab;
                let anchors = self
                    .tab
                    .layout
                    .anchors
                    .iter()
                    .filter(|a| tab.takes(&self.tab.document, a))
                    .copied();
                s.selected = current(anchors, t);
                s.state = ListState::default();
                return;
            }
        }
    }

    /// Columns for the sidebar's entries: inside its border, after the mark
    /// of the selected one.
    fn sidebar_entry_width(&self) -> usize {
        self.tab.sidebar_area.width.saturating_sub(3).max(1) as usize
    }

    pub(super) fn draw_sidebar(&mut self, f: &mut Frame, area: Rect) {
        self.tab.sidebar_area = area;
        let width = self.sidebar_entry_width();
        let t = self.tab.layout.text_pos(self.tab.reader.cursor);
        let doc = &self.tab.document;
        let l = &self.tab.layout;
        let Some(s) = &mut self.tab.sidebar else {
            return;
        };
        let list = entries(doc, l, s.tab, width);
        let selected = if s.focused {
            s.selected.min(list.len().saturating_sub(1))
        } else {
            current(list.iter().map(|e| e.anchor), t)
        };
        s.selected = selected;

        let border = if s.focused {
            crate::theme::accent()
        } else {
            crate::theme::faint()
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(border)
            .title(Span::styled(" Review ", crate::theme::title(s.focused)));
        let inner = block.inner(area);
        f.render_widget(block, area);
        if inner.height < 2 {
            return;
        }

        // The reader's own have a tab once there are some.
        let counts: Vec<(Tab, usize)> = Tab::ALL
            .iter()
            .map(|&t| (t, count(doc, l, t)))
            .filter(|&(t, n)| t != Tab::Own || n > 0 || t == s.tab)
            .collect();
        let full: Vec<String> = counts
            .iter()
            .map(|(t, n)| format!("{} {n}", t.name()))
            .collect();
        // With a dot between each.
        let fits = |v: &[String]| {
            v.iter().map(|s| s.width() + 1).sum::<usize>() <= inner.width as usize + 1
        };
        let titles: Vec<String> = if fits(&full) {
            full
        } else {
            let short: Vec<String> = counts
                .iter()
                .map(|(t, n)| format!("{} {n}", &t.name()[..3]))
                .collect();
            // Else only the open one says how many.
            let open: Vec<String> = counts
                .iter()
                .map(|(t, n)| match *t == s.tab {
                    true => format!("{} {n}", t.name()),
                    false => t.name()[..3].to_string(),
                })
                .collect();
            if fits(&short) {
                short
            } else if fits(&open) {
                open
            } else {
                counts
                    .iter()
                    .map(|(t, _)| t.name()[..1].to_string())
                    .collect()
            }
        };
        let index = Tab::ALL.iter().position(|&x| x == s.tab).unwrap_or(0);
        let tabs = Tabs::new(titles)
            .select(index)
            .style(dim())
            .highlight_style(crate::theme::accent().add_modifier(Modifier::BOLD))
            .divider("·")
            .padding("", "");
        f.render_widget(tabs, Rect { height: 1, ..inner });

        let rows = Rect {
            y: inner.y + 1,
            height: inner.height - 1,
            ..inner
        };
        if list.is_empty() {
            f.render_widget(Paragraph::new(Line::styled("Nothing here", dim())), rows);
            return;
        }
        let items: Vec<ListItem> = list.into_iter().map(|e| ListItem::new(e.lines)).collect();
        let highlight = self.background.selection(s.focused);
        let widget = List::new(items)
            .highlight_style(highlight)
            .highlight_symbol("▸")
            .highlight_spacing(ratatui::widgets::HighlightSpacing::Always);
        s.state.select(Some(selected));
        f.render_stateful_widget(widget, rows, &mut s.state);
    }

    pub(super) fn draw_popup(&mut self, f: &mut Frame, area: Rect) {
        let cursor_row = self
            .tab
            .reader
            .cursor
            .line
            .saturating_sub(self.tab.reader.top) as u16;
        let Some(p) = &mut self.tab.popup else { return };
        let width = area.width.saturating_sub(4).clamp(20, 84);
        let inner_w = width.saturating_sub(2).max(1) as usize;
        let needed: usize = p
            .lines
            .iter()
            .map(|l| l.width().max(1).div_ceil(inner_w))
            .sum::<usize>()
            + 2;
        let height = (needed as u16).min(area.height.saturating_sub(2)).max(3);
        p.view = (inner_w, height.saturating_sub(2).max(1) as usize);
        let x = area.x + (area.width.saturating_sub(width)) / 2;
        let below = area.y + cursor_row + 2;
        let y = if below + height <= area.bottom() {
            below
        } else {
            area.y + (area.height.saturating_sub(height)) / 2
        };
        let rect = Rect {
            x,
            y,
            width,
            height,
        };
        super::draw::clear(f, rect);
        let mut lines = p.lines.clone();
        if p.works.len() > 1 {
            if let (Some(&i), Some(item)) = (p.work_lines.get(p.selected), p.works.get(p.selected))
            {
                lines[i] = Line::styled(
                    format!("▸ {}", reference(item)),
                    Style::default().add_modifier(Modifier::BOLD),
                );
            }
        }
        let widget = Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((p.scroll, 0))
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(crate::theme::accent())
                    .title(p.title.clone()),
            );
        f.render_widget(widget, rect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn y_copies_what_the_selected_item_is() {
        use crate::document::{Comment, DocumentElement, FormattedRun, RunMeta};
        use crate::layout::test_util::{doc, opts, para, run};
        let meta = |comments: Vec<usize>, link: Option<&str>| RunMeta {
            comments,
            link: link.map(String::from),
            ..RunMeta::default()
        };
        let mut d = doc(vec![
            DocumentElement::Paragraph {
                runs: vec![
                    run("see "),
                    FormattedRun {
                        meta: meta(vec![0], None),
                        ..run("this")
                    },
                    run(" and "),
                    FormattedRun {
                        meta: meta(vec![], Some("https://example.org")),
                        ..run("that")
                    },
                ],
            },
            para("Figure 1. A map."),
        ]);
        d.comments.push(Comment {
            id: 0,
            author: "Ann".into(),
            date: String::new(),
            text: "Check.".into(),
            parent: None,
            done: false,
        });
        let l = DocLayout::build(&d, 60, &opts());
        let find = |kind: AnchorKind| *l.anchors.iter().find(|a| a.kind == kind).unwrap();
        let comment = find(AnchorKind::Comment);
        let link = find(AnchorKind::Link);
        let sel = |kind, at| Selection {
            target: Target::Review(kind),
            at,
        };
        let c = sel(ReviewKind::Comment, comment.start);
        assert_eq!(
            item_text(&d, &l, c, &[comment], false).as_deref(),
            Some("Ann: Check.")
        );
        assert_eq!(
            item_text(&d, &l, c, &[comment], true).as_deref(),
            Some("Check.")
        );
        let u = sel(ReviewKind::Link, link.start);
        assert_eq!(
            item_text(&d, &l, u, &[link], false).as_deref(),
            Some("https://example.org")
        );
        let fig = sel(ReviewKind::Figure, TextPos { block: 1, ch: 0 });
        assert_eq!(
            item_text(&d, &l, fig, &[], false).as_deref(),
            Some("Figure 1. A map.")
        );
    }

    #[test]
    fn dates_read_as_day_month_year() {
        assert_eq!(short_date("2023-01-25T10:31:00Z"), "25 Jan 2023");
        assert_eq!(short_date("2026-12-01"), "1 Dec 2026");
        assert_eq!(short_date("yesterday"), "yesterday");
        assert_eq!(short_date(""), "");
    }

    #[test]
    fn sidebar_leaves_room_for_text() {
        assert_eq!(sidebar_width(200), 42);
        assert_eq!(sidebar_width(100), 33);
        assert_eq!(sidebar_width(70), 24);
        assert_eq!(sidebar_width(60), 0);
    }

    #[test]
    fn wrapping_caps_lines_with_an_ellipsis() {
        let w = wrap_text("one two three four five six seven", 10, 2);
        assert_eq!(w.len(), 2);
        assert!(w[1].ends_with('…'), "{w:?}");
        assert_eq!(wrap_text("short text", 20, 3), vec!["short text"]);
        assert!(wrap_text("", 10, 2).is_empty());
    }

    #[test]
    fn references_read_like_a_bibliography() {
        let item = CitedItem {
            authors: vec!["Bono, R. K.".into(), "Tarduno, J. A.".into()],
            title: Some("Young inner core".into()),
            year: Some("2019".into()),
            container: Some("Nature Geoscience".into()),
            volume: Some("12".into()),
            issue: Some("2".into()),
            pages: Some("143-147".into()),
            doi: Some("10.1038/s41561-018-0288-0".into()),
            ..CitedItem::default()
        };
        assert_eq!(
            reference(&item),
            "Bono, R. K. & Tarduno, J. A. (2019). Young inner core. Nature Geoscience, 12(2), \
             143-147. https://doi.org/10.1038/s41561-018-0288-0"
        );
        let many = CitedItem {
            authors: (1..=7).map(|i| format!("A{i}")).collect(),
            title: Some("T".into()),
            ..CitedItem::default()
        };
        assert_eq!(reference(&many), "A1; A2; A3; A4; A5; A6 et al. T.");
        assert_eq!(doi_url("https://doi.org/10.1/x"), "https://doi.org/10.1/x");
        assert_eq!(doi_url("doi:10.1/x"), "https://doi.org/10.1/x");
    }

    #[test]
    fn superscripts() {
        assert_eq!(superscript(12), "¹²");
        assert_eq!(superscript(0), "⁰");
    }

    #[test]
    fn current_entry_is_the_last_one_started() {
        let a = |ch| Anchor {
            kind: AnchorKind::Note,
            id: 0,
            start: TextPos { block: 0, ch },
            end: TextPos { block: 0, ch },
        };
        let v = [a(2), a(5), a(9)];
        let t = |ch| TextPos { block: 0, ch };
        assert_eq!(current(v.iter().copied(), t(0)), 0);
        assert_eq!(current(v.iter().copied(), t(5)), 1);
        assert_eq!(current(v.iter().copied(), t(7)), 1);
        assert_eq!(current(v.iter().copied(), t(20)), 2);
    }
}

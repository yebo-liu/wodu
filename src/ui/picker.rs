//! The leader menu's pickers: a list along the bottom of the screen that
//! typing filters, like Telescope's ivy layout. The document above shows
//! the selected entry; Enter stays there. As in LazyVim's pickers, Esc
//! stops typing (then `j`/`k` move) and a second Esc goes back.

use std::collections::BTreeSet;

use crossterm::event::KeyEvent;
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    Frame,
};

use super::grep::About;
use super::listbox::{Frames, ListAct, ListBox};
use super::review::{
    anchor_text, changed_text, kind_name, reference, short_date, superscript, who,
};
use super::App;
use crate::document::formats::is_markdown;
use crate::document::{CitedItem, Document};
use crate::layout::wrap::shown_address;
use crate::layout::{Anchor, AnchorKind, BlockKind, DocLayout, Pos, TextPos};
use crate::reader::{review as marks_of, targets};
use crate::vim::PickKind;

/// One entry.
#[derive(Debug, Clone)]
pub struct PickItem {
    pub pos: TextPos,
    pub label: String,
    /// Dim text after the label.
    pub detail: String,
    /// What typing filters on, lower-cased, one char per char of `label`
    /// first.
    hay: Vec<char>,
    /// Go to the first match in the block rather than to `pos` (grep).
    seek: bool,
}

impl PickItem {
    fn new(pos: TextPos, label: String, detail: String) -> Self {
        let hay = fold(&label).chain([' ']).chain(fold(&detail)).collect();
        PickItem {
            pos,
            label,
            detail,
            hay,
            seek: false,
        }
    }

    /// Like `new`, but also matching `more` (text not shown).
    fn searching(pos: TextPos, label: String, detail: String, more: &str) -> Self {
        let mut item = Self::new(pos, label, detail);
        item.hay.push(' ');
        item.hay.extend(fold(more));
        item
    }
}

impl PickItem {
    /// Its line in the list: matches in bold yellow, the detail dim.
    fn line(&self, width: usize, words: &[Vec<char>]) -> Line<'static> {
        let chars: Vec<char> = self
            .label
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let hit = matched(&self.label, words);
        // A long paragraph shows from a little before its first match.
        let mut start = 0;
        if self.seek && chars.len() > width {
            if let Some(first) = hit.iter().position(|&h| h) {
                start = first.saturating_sub(width / 3);
            }
        }
        let mut spans = Vec::new();
        if start > 0 {
            spans.push(Span::styled("…", crate::theme::muted()));
        }
        let shown: String = chars.iter().skip(start).take(width + 1).collect();
        spans.extend(label_spans(&shown, &hit[start..]));
        if !self.detail.is_empty() {
            spans.push(Span::styled(
                format!("  {}", self.detail),
                crate::theme::muted(),
            ));
        }
        Line::from(spans)
    }
}

/// Where the reader was when the picker opened.
#[derive(Debug, Clone)]
struct Origin {
    cursor: TextPos,
    top: TextPos,
    folds: BTreeSet<usize>,
    /// The cursor and top line on screen, and the layout's size: exact
    /// while the layout is the same (a text position cannot name a blank
    /// line or a picture row).
    screen: Option<(Pos, usize, (u16, u16))>,
}

/// What a picker lists, kept so that `Space s R` can list it again.
#[derive(Debug, Clone)]
pub enum Source {
    Kind(PickKind),
    /// `gr`: the citations of the works listed at these reference-list
    /// blocks, or of these works.
    CitedAt(Vec<usize>, Vec<CitedItem>),
}

#[derive(Debug)]
pub struct Picker {
    pub title: &'static str,
    pub source: Source,
    list: ListBox,
    pub items: Vec<PickItem>,
    /// The items that match the query, as indices into `items`.
    pub shown: Vec<usize>,
    /// Show nothing until something is typed (grep).
    needs_query: bool,
    /// The items are in document order, so the selection can start at
    /// the cursor (not so for marks and jumps).
    positional: bool,
    origin: Origin,
}

/// Lower case, with line breaks and tabs as spaces: one char for one char.
pub(super) fn fold(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().map(|c| match c {
        '\n' | '\t' | '\r' => ' ',
        c => c.to_lowercase().next().unwrap_or(c),
    })
}

/// The words of a query, folded.
pub(super) fn words(query: &str) -> Vec<Vec<char>> {
    query
        .split_whitespace()
        .map(|w| fold(w).collect())
        .collect()
}

pub(super) fn find(hay: &[char], word: &[char]) -> Option<usize> {
    if word.is_empty() {
        return Some(0);
    }
    hay.windows(word.len()).position(|w| w == word)
}

/// Every character of `label` that a query word matches.
pub(super) fn matched(label: &str, words: &[Vec<char>]) -> Vec<bool> {
    let hay: Vec<char> = fold(label).collect();
    let mut hit = vec![false; hay.len()];
    for w in words.iter().filter(|w| !w.is_empty()) {
        let mut from = 0;
        while let Some(i) = find(&hay[from..], w) {
            let start = from + i;
            hit[start..start + w.len()].fill(true);
            from = start + 1;
        }
    }
    hit
}

/// `label` with what was found in bold yellow.
pub(super) fn label_spans(label: &str, hit: &[bool]) -> Vec<Span<'static>> {
    let strong = crate::theme::accent().add_modifier(Modifier::BOLD);
    let chars: Vec<(char, bool)> = label.chars().zip(hit.iter().copied()).collect();
    chars
        .chunk_by(|a, b| a.1 == b.1)
        .map(|run| {
            let text: String = run.iter().map(|(c, _)| c).collect();
            let style = if run[0].1 { strong } else { Style::default() };
            Span::styled(text, style)
        })
        .collect()
}

/// Text on one line: runs of white space become one space.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Picker {
    fn new(title: &'static str, items: Vec<PickItem>, needs_query: bool, origin: Origin) -> Self {
        let mut p = Picker {
            title,
            source: Source::Kind(PickKind::Headings),
            list: ListBox::default(),
            items,
            shown: Vec::new(),
            needs_query,
            positional: true,
            origin,
        };
        p.refilter();
        p
    }

    /// Show the items that match the query. With no query the selection
    /// starts at the item the cursor is in or has passed; with one, at the
    /// first match from the cursor on, as `/` would find it.
    fn refilter(&mut self) {
        let words = words(&self.list.query);
        self.shown = if self.needs_query && words.is_empty() {
            Vec::new()
        } else {
            (0..self.items.len())
                .filter(|&i| words.iter().all(|w| find(&self.items[i].hay, w).is_some()))
                .collect()
        };
        let at = self.origin.cursor;
        let pos = |&i: &usize| self.items[i].pos;
        let selected = if !self.positional {
            0
        } else if words.is_empty() {
            self.shown.iter().rposition(|i| pos(i) <= at).unwrap_or(0)
        } else {
            // A grep match counts from where it is in its paragraph, and
            // the one under the cursor is passed over, as `/` does.
            let after = |&i: &usize| {
                let item = &self.items[i];
                match words.first().filter(|_| item.seek) {
                    Some(w) => {
                        let ch = find(&item.hay, w).unwrap_or(0);
                        TextPos { ch, ..item.pos } > at
                    }
                    None => item.pos >= at,
                }
            };
            self.shown.iter().position(after).unwrap_or(0)
        };
        self.list.reset(selected, self.shown.len());
    }

    fn current(&self) -> Option<&PickItem> {
        self.items.get(*self.shown.get(self.list.selected)?)
    }

    /// Where the selected item takes the cursor.
    fn target(&self) -> Option<TextPos> {
        let item = self.current()?;
        if !item.seek {
            return Some(item.pos);
        }
        let first = words(&self.list.query).into_iter().next()?;
        let ch = find(&item.hay, &first)?;
        Some(TextPos { ch, ..item.pos })
    }
}

/// What a picker is called, and the noun for "No … in this document".
fn title(kind: PickKind) -> (&'static str, &'static str) {
    match kind {
        PickKind::Headings => ("Headings", "headings"),
        PickKind::Equations => ("Equations", "equations"),
        PickKind::Citations => ("Citations", "citations"),
        PickKind::Comments => ("Comments", "comments"),
        PickKind::Notes => ("Notes", "notes"),
        PickKind::Review => ("Changes, comments and notes", "changes, comments or notes"),
        PickKind::Links => ("Links", "links"),
        PickKind::Missing => (
            "Cited, not in the reference list",
            "citations missing from the reference list",
        ),
        PickKind::Text => ("Grep", "text"),
        PickKind::Marks => ("Marks", "marks"),
        PickKind::Jumps => ("Jumps", "jumps"),
        PickKind::Captions => ("Captions", "figure or table captions"),
    }
}

/// The citations among `anchors`: their text, and the first work's title.
fn citation_items<'a>(
    doc: &Document,
    l: &DocLayout,
    anchors: impl Iterator<Item = &'a Anchor>,
) -> Vec<PickItem> {
    anchors
        .filter_map(|a| {
            let c = doc.citations.get(a.id).filter(|c| !c.bibliography)?;
            let label = if c.text.trim().is_empty() {
                anchor_text(l, a)
            } else {
                one_line(&c.text)
            };
            let detail = match c.items.first() {
                Some(first) => {
                    let title = first.title.clone().unwrap_or_default();
                    match c.items.len() {
                        1 => title,
                        n => format!("{title} (+{} more)", n - 1),
                    }
                }
                None => String::new(),
            };
            let all: Vec<String> = c.items.iter().map(reference).collect();
            Some(PickItem::searching(
                a.start,
                label,
                one_line(&detail),
                &all.join(" "),
            ))
        })
        .collect()
}

fn comment_item(doc: &Document, l: &DocLayout, a: &Anchor) -> Option<PickItem> {
    let c = doc.comments.get(a.id).filter(|c| c.parent.is_none())?;
    let done = if c.done { " ✓" } else { "" };
    Some(PickItem::searching(
        a.start,
        format!("{}: {}", c.author, one_line(&c.text)),
        format!("{}{done}", short_date(&c.date)),
        &anchor_text(l, a),
    ))
}

/// One of the reader's highlights: its note and what it is about, or only
/// that.
fn own_item(l: &DocLayout, a: &Anchor) -> Option<PickItem> {
    let h = l.own.get(a.id)?;
    let (label, detail) = match h.note.is_empty() {
        true => (h.words(), String::new()),
        false => (one_line(&h.note), h.words()),
    };
    Some(PickItem::new(a.start, label, detail))
}

fn note_item(doc: &Document, a: &Anchor) -> Option<PickItem> {
    let n = doc.notes.get(a.id)?;
    Some(PickItem::new(
        a.start,
        format!("{} {}", superscript(n.number), one_line(&n.text)),
        String::new(),
    ))
}

/// The items of a picker that reads only the document.
pub fn items(kind: PickKind, doc: &Document, l: &DocLayout) -> Vec<PickItem> {
    let block = |block| TextPos { block, ch: 0 };
    let from_targets = |t: Vec<targets::Target>| {
        t.into_iter()
            .map(|t| PickItem::new(t.pos, t.label, String::new()))
            .collect()
    };
    let anchors = |kind: AnchorKind| l.anchors.iter().filter(move |a| a.kind == kind);
    match kind {
        // From the blocks: `l.headings` leaves out headings in closed folds.
        PickKind::Headings => l
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| match b.kind {
                BlockKind::Heading(level) if !b.text.trim().is_empty() => {
                    let indent = "  ".repeat(level.saturating_sub(1) as usize);
                    let label = format!("{indent}{}", one_line(&b.text));
                    Some(PickItem::new(block(i), label, String::new()))
                }
                _ => None,
            })
            .collect(),
        PickKind::Captions => {
            let mut all = targets::figures(l);
            all.extend(targets::tables(l));
            all.sort_by_key(|t| t.pos);
            from_targets(all)
        }
        PickKind::Equations => from_targets(targets::equations(l)),
        PickKind::Citations => citation_items(doc, l, anchors(AnchorKind::Citation)),
        PickKind::Missing => anchors(AnchorKind::Citation)
            .filter_map(|a| Some((a, doc.citations.get(a.id)?)))
            .flat_map(|(a, c)| {
                c.items.iter().filter(|i| i.is_missing()).map(move |i| {
                    let written = i.reference.as_deref().unwrap_or_default();
                    let written = written
                        .strip_suffix(crate::document::parsing::text_citations::NOT_FOUND)
                        .unwrap_or(written)
                        .trim();
                    PickItem::new(a.start, written.to_string(), one_line(&c.text))
                })
            })
            .collect(),
        PickKind::Comments => l
            .anchors
            .iter()
            .filter_map(|a| match a.kind {
                AnchorKind::Comment => comment_item(doc, l, a),
                AnchorKind::Own => own_item(l, a),
                _ => None,
            })
            .collect(),
        PickKind::Notes => anchors(AnchorKind::Note)
            .filter_map(|a| note_item(doc, a))
            .collect(),
        PickKind::Review => l
            .anchors
            .iter()
            .filter_map(|a| {
                let item = match a.kind {
                    AnchorKind::Comment => comment_item(doc, l, a),
                    AnchorKind::Note => note_item(doc, a),
                    AnchorKind::Own => own_item(l, a),
                    AnchorKind::Insert | AnchorKind::Delete => Some(PickItem::new(
                        a.start,
                        one_line(&changed_text(l, a)),
                        who(l.changes.get(a.id)?),
                    )),
                    AnchorKind::Citation | AnchorKind::Link => None,
                }?;
                // Say what each one is, so that typing "comment" lists those.
                let (sign, name, _) = kind_name(doc, l, a);
                // A note's number is its sign.
                let text = item.label.strip_prefix(&sign).unwrap_or(&item.label);
                let label = format!("{sign} {name}  {}", text.trim_start());
                Some(PickItem::searching(
                    item.pos,
                    label,
                    item.detail,
                    &anchor_text(l, a),
                ))
            })
            .collect(),
        PickKind::Links => anchors(AnchorKind::Link)
            .map(|a| {
                let url = l
                    .links
                    .get(a.id)
                    .map_or_else(String::new, |l| shown_address(l));
                PickItem::new(a.start, one_line(&anchor_text(l, a)), url)
            })
            .collect(),
        PickKind::Text => l
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.text.trim().is_empty())
            .map(|(i, b)| PickItem {
                seek: true,
                ..PickItem::new(block(i), b.text.clone(), String::new())
            })
            .collect(),
        PickKind::Marks | PickKind::Jumps => Vec::new(),
    }
}

impl App {
    pub(super) fn open_picker(&mut self, kind: PickKind) {
        self.open_source(Source::Kind(kind), "");
    }

    /// A picker with `query` already typed.
    pub(super) fn open_picker_with(&mut self, kind: PickKind, query: &str) {
        self.open_source(Source::Kind(kind), query);
    }

    /// `Space s R`: the last picker again, with what was typed in it.
    pub(super) fn resume_picker(&mut self) {
        match self.tab.last_picker.clone() {
            Some((source, query)) => self.open_source(source, &query),
            None => self.message = Some("No list to resume".into()),
        }
    }

    /// `gr`: where the work under the cursor is cited, as LSP's references;
    /// where there is none in a note, the notes that link to it.
    pub(super) fn references(&mut self) {
        let t = self.tab.layout.text_pos(self.tab.reader.cursor);
        match marks_of::works_at(&self.tab.document, &self.tab.layout, t) {
            Some((entries, works)) => self.open_source(Source::CitedAt(entries, works), ""),
            None if is_markdown(self.tab.path()) && !crate::piped::is_piped(self.tab.path()) => {
                let note = super::open::absolute(self.tab.path());
                self.open_mentions(About::LinksTo(note));
            }
            None => {
                self.message = Some("No citation or reference-list entry here".into());
            }
        }
    }

    fn open_source(&mut self, source: Source, query: &str) {
        if self.text_area.height < 3 {
            self.message = Some("The window is too small for a list".into());
            return;
        }
        let l = &self.tab.layout;
        let line_of = |t: TextPos| super::command::line_preview(l, l.screen_pos(t).line);
        let (items, (title, noun), needs_query) = match &source {
            Source::Kind(PickKind::Marks) => {
                let mut marks: Vec<_> = self.tab.reader.marks.map.iter().collect();
                marks.sort();
                let items = marks
                    .into_iter()
                    .map(|(&c, &t)| {
                        PickItem::new(t, format!("{c}  {}", line_of(t).trim()), String::new())
                    })
                    .collect();
                (items, title(PickKind::Marks), false)
            }
            Source::Kind(PickKind::Jumps) => {
                let items = self
                    .tab
                    .reader
                    .jumps
                    .entries()
                    .iter()
                    .rev()
                    .map(|&t| PickItem::new(t, line_of(t).trim().to_string(), String::new()))
                    .collect();
                (items, title(PickKind::Jumps), false)
            }
            Source::Kind(kind) => (
                items(*kind, &self.tab.document, l),
                title(*kind),
                *kind == PickKind::Text,
            ),
            Source::CitedAt(entries, works) => {
                let cites = marks_of::citing(&self.tab.document, l, entries, works);
                (
                    citation_items(&self.tab.document, l, cites.iter()),
                    ("Cited at", "citations of this work"),
                    false,
                )
            }
        };
        if items.is_empty() {
            self.message = Some(format!("No {noun} in this document"));
            return;
        }
        let origin = Origin {
            cursor: l.text_pos(self.tab.reader.cursor),
            top: l.text_pos(Pos {
                line: self.tab.reader.top,
                col: 0,
            }),
            folds: self.tab.reader.folds.clone(),
            screen: Some((
                self.tab.reader.cursor,
                self.tab.reader.top,
                self.tab.layout_key,
            )),
        };
        let mut p = Picker::new(title, items, needs_query, origin);
        p.positional = !matches!(
            source,
            Source::Kind(PickKind::Marks) | Source::Kind(PickKind::Jumps)
        );
        p.source = source;
        p.list.query = query.to_string();
        p.refilter();
        self.picker = Some(p);
        if !query.is_empty() {
            self.preview_picked();
        }
    }

    /// A key while a picker is open.
    pub(super) fn picker_key(&mut self, key: KeyEvent) {
        let Some(p) = &mut self.picker else { return };
        match p.list.key(key, p.shown.len()) {
            ListAct::Nothing => return,
            ListAct::Close => return self.close_picker(false),
            ListAct::Accept => return self.close_picker(true),
            ListAct::Typed => p.refilter(),
            ListAct::Moved => {}
        }
        self.preview_picked();
    }

    /// Show the selected entry in the document, or where the reader was
    /// when nothing is selected.
    fn preview_picked(&mut self) {
        let Some(p) = &self.picker else { return };
        match p.target() {
            Some(t) => {
                self.tab.reader.preview(&self.tab.layout, t);
                if self.tab.reader.refold {
                    self.sync_layout();
                    self.tab.reader.preview(&self.tab.layout, t);
                }
            }
            None => {
                let (cursor, top) = (p.origin.cursor, p.origin.top);
                self.tab.reader.restore_view(&self.tab.layout, cursor, top);
            }
        }
    }

    /// Close the picker, going to the selected entry or back to where the
    /// reader was. Folds the previews opened close again on Esc.
    fn close_picker(&mut self, accept: bool) {
        let Some(p) = self.picker.take() else { return };
        self.tab.last_picker = Some((p.source.clone(), p.list.query.clone()));
        self.last_grep = None;
        let to = p.target().filter(|_| accept);
        // Close the folds the previews opened; the choice opens its own.
        if self.tab.reader.folds != p.origin.folds {
            self.tab.reader.folds = p.origin.folds.clone();
            self.tab.reader.refold = true;
            self.sync_layout();
        }
        if let Some(to) = to {
            self.tab
                .reader
                .jump_from(&self.tab.layout, p.origin.cursor, to);
            if self.tab.reader.refold {
                self.sync_layout();
                self.tab.reader.preview(&self.tab.layout, to);
            }
            return;
        }
        match p.origin.screen {
            Some((cursor, top, key)) if key == self.tab.layout_key => {
                self.tab.reader.restore_exact(&self.tab.layout, cursor, top)
            }
            _ => self
                .tab
                .reader
                .restore_view(&self.tab.layout, p.origin.cursor, p.origin.top),
        }
    }

    /// The picker along the bottom of `area`: title, prompt, list.
    pub(super) fn draw_picker(&mut self, f: &mut Frame, area: Rect) {
        let background = self.background;
        let Some(p) = &mut self.picker else { return };
        let waiting = p.needs_query && p.list.query.trim().is_empty();
        let count = if waiting {
            String::new()
        } else {
            format!(" {}/{}", p.shown.len(), p.items.len())
        };
        let frames = Frames {
            title: format!("{}{count}", p.title),
            rows: if p.needs_query {
                usize::MAX
            } else {
                p.items.len()
            },
            empty: if waiting {
                "Type to search the text"
            } else {
                "No matches"
            },
            foot: None,
            background,
        };
        let words = words(&p.list.query);
        let (items, shown) = (&p.items, &p.shown);
        p.list.draw(f, area, shown.len(), frames, |row, width| {
            items[shown[row]].line(width, &words)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(labels: &[&str], at: usize) -> Picker {
        let items = labels
            .iter()
            .enumerate()
            .map(|(i, s)| PickItem::new(TextPos { block: i, ch: 0 }, s.to_string(), String::new()))
            .collect();
        let origin = Origin {
            cursor: TextPos { block: at, ch: 0 },
            top: TextPos::default(),
            folds: BTreeSet::new(),
            screen: None,
        };
        Picker::new("T", items, false, origin)
    }

    fn shown(p: &Picker) -> Vec<&str> {
        p.shown.iter().map(|&i| p.items[i].label.as_str()).collect()
    }

    #[test]
    fn every_word_must_match_in_any_case() {
        let mut p = picker(&["Figure 1. Map", "Figure 2. Ages", "Table 1. Map data"], 0);
        p.list.query = "map FIG".into();
        p.refilter();
        assert_eq!(shown(&p), vec!["Figure 1. Map"]);
        p.list.query = "map".into();
        p.refilter();
        assert_eq!(shown(&p), vec!["Figure 1. Map", "Table 1. Map data"]);
    }

    #[test]
    fn marks_and_jumps_start_at_the_top() {
        let mut p = picker(&["d", "a", "c"], 2);
        assert_eq!(p.current().unwrap().label, "c");
        p.positional = false;
        p.refilter();
        assert_eq!(p.current().unwrap().label, "d");
    }

    #[test]
    fn selection_starts_near_the_cursor() {
        let p = picker(&["a", "b", "c", "d"], 2);
        assert_eq!(p.current().unwrap().label, "c");
        // With a query: the first match from the cursor on, else the first.
        let mut p = picker(&["x1", "y", "x2", "y", "x3"], 3);
        p.list.query = "x".into();
        p.refilter();
        assert_eq!(p.current().unwrap().label, "x3");
        let mut p = picker(&["x1", "y", "y"], 2);
        p.list.query = "x".into();
        p.refilter();
        assert_eq!(p.current().unwrap().label, "x1");
    }

    #[test]
    fn grep_goes_to_the_first_match_and_waits_for_a_query() {
        let item = PickItem {
            seek: true,
            ..PickItem::new(
                TextPos { block: 4, ch: 0 },
                "The large igneous\nprovince".into(),
                String::new(),
            )
        };
        let origin = Origin {
            cursor: TextPos::default(),
            top: TextPos::default(),
            folds: BTreeSet::new(),
            screen: None,
        };
        let mut p = Picker::new("Grep", vec![item], true, origin);
        assert!(p.shown.is_empty());
        assert_eq!(p.target(), None);
        p.list.query = "igneous province".into();
        p.refilter();
        assert_eq!(p.target(), Some(TextPos { block: 4, ch: 10 }));
    }

    #[test]
    fn grep_starts_after_the_match_under_the_cursor() {
        let grep = |text: &str, block| PickItem {
            seek: true,
            ..PickItem::new(TextPos { block, ch: 0 }, text.into(), String::new())
        };
        let origin = Origin {
            cursor: TextPos { block: 1, ch: 5 },
            top: TextPos::default(),
            folds: BTreeSet::new(),
            screen: None,
        };
        let items = vec![
            grep("a plume", 0),
            grep("the plume and", 1),
            grep("plume", 2),
        ];
        let mut p = Picker::new("Grep", items, true, origin.clone());
        p.list.query = "plume".into();
        p.refilter();
        // Block 1's match starts at 4, before the cursor: the next one.
        assert_eq!(p.target(), Some(TextPos { block: 2, ch: 0 }));
        let items = vec![grep("a plume", 0), grep("the cat, plume", 1)];
        let mut p = Picker::new("Grep", items, true, origin);
        p.list.query = "plume".into();
        p.refilter();
        assert_eq!(p.target(), Some(TextPos { block: 1, ch: 9 }));
    }

    #[test]
    fn matches_are_marked_wherever_they_occur() {
        let hit = matched("abcab", &words("AB"));
        assert_eq!(hit, vec![true, true, false, true, true]);
        assert!(matched("abc", &[]).iter().all(|h| !h));
    }
}

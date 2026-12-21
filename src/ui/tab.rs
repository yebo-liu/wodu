//! Tabs: what each open document keeps to itself, moving between documents,
//! and the bar that names them.

use std::path::{Path, PathBuf};

use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::figures::Figures;
use super::outline::Outline;
use super::review::{self, Popup, Sidebar};
use super::{picker, Animation, App, Startup};
use crate::document::view::ViewMode;
use crate::document::{generate_outline, Document, DocumentMetadata, OutlineItem};
use crate::layout::{DocLayout, Pos};
use crate::reader::{place, ReaderState};
use crate::state::{DocumentState, StateManager, Tabs};
use crate::theme::Background;

/// Letters on the tabs (`Space b j`), first tab first.
const LETTERS: &str = "asdfghjklqwertyuiopzxcvbnm";
/// The widest a name gets in the bar.
const MAX_NAME: usize = 32;

/// A tab that was closed: its file, its place from the left, and where the
/// reader was in it.
pub(super) struct Closed {
    pub(super) path: PathBuf,
    pub(super) at: usize,
    pub(super) saved: Option<DocumentState>,
}

/// One open document and where the reader is in it.
pub struct DocTab {
    /// The document as loaded, with every tracked change.
    pub(super) source: Document,
    /// `source` as the review mode reads it, with notes at the end.
    pub(super) document: Document,
    pub(super) review: ViewMode,
    /// The document has tracked changes (the status bar shows the mode).
    pub(super) has_changes: bool,
    pub(super) sidebar: Option<Sidebar>,
    /// Where the sidebar was drawn last.
    pub(super) sidebar_area: Rect,
    pub(super) popup: Option<Popup>,
    /// What the last picker listed and what was typed in it (`Space f r`).
    pub(super) last_picker: Option<(picker::Source, String)>,
    pub(super) layout: DocLayout,
    /// (text width, text height) the layout was built for.
    pub(super) layout_key: (u16, u16),
    /// The settings shared by all tabs that the layout was built with.
    pub(super) look: Option<Look>,
    pub(super) reader: ReaderState,
    /// The outline sidebar, when it is open.
    pub(super) outline_bar: Option<Outline>,
    pub(super) outline: Vec<OutlineItem>,
    pub(super) anim: Option<Animation>,
    pub(super) figures: Figures,
    pub(super) startup: Option<Startup>,
    /// The review mode or a setting changed: rebuild the layout.
    pub(super) relayout_needed: bool,
    /// No document yet: what wodu shows until the first file opens.
    pub(super) blank: bool,
    /// The place among the files named on the command line.
    pub(super) order: Option<usize>,
    /// The documents links led here from, the last one last, and those
    /// `Ctrl-o` came back from.
    pub(super) older: Vec<DocTab>,
    pub(super) newer: Vec<DocTab>,
    /// The file as it was when it was read.
    pub(super) stamp: Option<Stamp>,
    pub(super) seat: Seat,
}

/// Which tab this is, whatever document is in it, and when it was last the
/// one in front: the higher, the later.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Seat {
    pub id: u64,
    pub fronted: u64,
}

/// When a file was changed, and its size.
pub(super) type Stamp = (std::time::SystemTime, u64);

pub(super) fn stamp(path: &Path) -> Option<Stamp> {
    let m = path.metadata().ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Documents a tab remembers on each side.
const MOST_VISITED: usize = 20;

/// Shared settings a layout depends on, besides its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Look {
    pub color: bool,
    pub background: Background,
    pub images: bool,
    pub latex: bool,
    pub diagrams: bool,
}

impl DocTab {
    pub(super) fn new(
        source: Document,
        figures: Figures,
        mut reader: ReaderState,
        review: ViewMode,
        startup: Startup,
    ) -> Self {
        reader.folds = source.closed_at_first().collect();
        DocTab {
            outline: generate_outline(&source),
            has_changes: review::has_changes(&source),
            document: review::derive(&source, review),
            source,
            review,
            sidebar: None,
            sidebar_area: Rect::default(),
            popup: None,
            last_picker: None,
            layout: DocLayout::default(),
            layout_key: (0, 0),
            look: None,
            reader,
            outline_bar: None,
            anim: None,
            figures,
            startup: Some(startup),
            relayout_needed: false,
            blank: false,
            order: None,
            older: Vec::new(),
            newer: Vec::new(),
            stamp: None,
            seat: Seat::default(),
        }
    }

    /// A tab without a document.
    pub(super) fn blank(reader: ReaderState, review: ViewMode) -> Self {
        let nothing = Document {
            title: String::new(),
            metadata: DocumentMetadata {
                file_path: String::new(),
                file_size: 0,
                word_count: 0,
                page_count: 0,
                created: None,
                modified: None,
                author: None,
            },
            elements: Vec::new(),
            image_options: Default::default(),
            comments: Vec::new(),
            notes: Vec::new(),
            citations: Vec::new(),
            extra: Default::default(),
        };
        DocTab {
            blank: true,
            ..Self::new(
                nothing,
                Figures::default(),
                reader,
                review,
                Startup::default(),
            )
        }
    }

    pub(super) fn path(&self) -> &Path {
        Path::new(&self.document.metadata.file_path)
    }

    /// The reading position and marks to remember for this document. None
    /// when it was never shown: what is saved already still holds.
    pub(super) fn saved_state(&self, cmd_history: &[String]) -> Option<DocumentState> {
        if self.blank || self.startup.is_some() {
            return None;
        }
        let l = &self.layout;
        let folds: Vec<usize> = self.reader.folds.iter().copied().collect();
        let mut state = DocumentState {
            last_search: self
                .reader
                .search
                .query
                .as_ref()
                .map(|q| q.text.clone())
                .unwrap_or_default(),
            mark_texts: self
                .reader
                .marks
                .map
                .iter()
                .map(|(&m, t)| (m, place::snippet_of(l, t.block)))
                .collect(),
            marks: self.reader.marks.map.clone(),
            search_history: self.reader.search.history.clone(),
            fold_texts: folds
                .iter()
                .map(|&e| {
                    let block = l.sections.iter().find(|s| s.element == e);
                    block.map_or(String::new(), |s| place::snippet_of(l, s.block))
                })
                .collect(),
            folds,
            command_history: cmd_history.to_vec(),
            ..DocumentState::default()
        };
        if !l.is_empty() {
            let pos = l.text_pos(self.reader.cursor);
            let top = l.text_pos(Pos {
                line: self.reader.top,
                col: 0,
            });
            state.review = review::mode_name(self.review).to_string();
            state.pos = Some(pos);
            state.pos_text = place::snippet_of(l, pos.block);
            state.top_pos = Some(top);
            state.top_text = place::snippet_of(l, top.block);
            state.scroll_offset = l.blocks.get(pos.block).map_or(0, |b| b.element);
        }
        Some(state)
    }
}

/// `saved` with its block and heading numbers as the file has them now: each
/// place is found again by its text. Marks and folds whose text is gone are
/// dropped.
pub(super) fn relocate(l: &DocLayout, mut saved: DocumentState) -> DocumentState {
    use crate::layout::BlockKind;
    for (pos, text) in [
        (&mut saved.pos, &saved.pos_text),
        (&mut saved.top_pos, &saved.top_text),
    ] {
        if let Some(p) = pos {
            if let Some(block) = place::find(l, p.block, text) {
                p.block = block;
            }
        }
    }
    let texts = std::mem::take(&mut saved.mark_texts);
    saved.marks = std::mem::take(&mut saved.marks)
        .into_iter()
        .filter_map(|(m, mut t)| {
            let text = texts.get(&m).map_or("", String::as_str);
            t.block = place::find(l, t.block, text)?;
            Some((m, t))
        })
        .collect();
    let texts = std::mem::take(&mut saved.fold_texts);
    saved.folds = std::mem::take(&mut saved.folds)
        .into_iter()
        .enumerate()
        .filter_map(|(i, element)| {
            let near = l
                .blocks
                .partition_point(|b| b.element < element)
                .min(l.blocks.len().saturating_sub(1));
            let text = texts.get(i).map_or("", String::as_str);
            let heading = |b: &crate::layout::Block| {
                matches!(b.kind, BlockKind::Heading(_) | BlockKind::Fold)
            };
            let block = place::find_among(l, near, text, heading)?;
            Some(l.blocks[block].element)
        })
        .collect();
    saved
}

impl DocTab {
    /// [`relocate`] for this tab. The texts are looked for in the review mode
    /// they were saved in: blocks have the same numbers in every mode, but
    /// not the same words.
    pub(super) fn relocated(&self, saved: DocumentState) -> DocumentState {
        match review::parse_mode(&saved.review) {
            Some(mode) if self.has_changes && mode != self.review => {
                let then = review::derive(&self.source, mode);
                let options = crate::layout::LayoutOptions::default();
                let l = DocLayout::build(&then, self.layout.width.max(20), &options);
                relocate(&l, saved)
            }
            _ => relocate(&self.layout, saved),
        }
    }
}

impl App {
    pub(super) fn tab_count(&self) -> usize {
        self.before.len() + 1 + self.after.len()
    }

    /// Every tab, left to right.
    pub(super) fn tabs(&self) -> impl Iterator<Item = &DocTab> {
        self.before
            .iter()
            .chain(std::iter::once(&self.tab))
            .chain(&self.after)
    }

    /// A seat for a new tab.
    pub(super) fn new_seat(&mut self) -> Seat {
        self.seats += 1;
        Seat {
            id: self.seats,
            fronted: 0,
        }
    }

    /// The tab in front is the last one used.
    pub(super) fn count_front(&mut self) {
        self.fronted += 1;
        self.tab.seat.fronted = self.fronted;
    }

    /// Say so when there is no other tab to go to.
    pub(super) fn only_one_tab(&mut self) -> bool {
        let only = self.tab_count() == 1;
        if only {
            self.message = Some("Only one tab (Space f f opens a file)".into());
        }
        only
    }

    /// `Space b b`: back to the tab used before this one.
    pub(super) fn last_tab(&mut self) {
        if self.only_one_tab() {
            return;
        }
        let here = self.tab.seat.id;
        let others = self.tabs().enumerate().filter(|(_, t)| t.seat.id != here);
        if let Some((i, _)) = others.max_by_key(|(_, t)| t.seat.fronted) {
            self.go_to_tab(i);
        }
    }

    /// `Space b o`: close every tab but the one in front.
    pub(super) fn close_other_tabs(&mut self) {
        if self.only_one_tab() {
            return;
        }
        let front = self.before.len();
        let others: Vec<DocTab> = self.before.drain(..).chain(self.after.drain(..)).collect();
        // The leftmost comes back first, so that each finds its place.
        for (i, tab) in others.iter().enumerate().rev() {
            self.remember_closed(tab, i + usize::from(i >= front));
        }
        self.save_tabs(&others.iter().collect::<Vec<_>>());
        self.message = Some(match others.len() {
            1 => "Closed the other tab".into(),
            n => format!("Closed {n} other tabs"),
        });
    }

    /// Put tab `index` (from the left) in front.
    pub(super) fn go_to_tab(&mut self, index: usize) {
        self.look_at(index);
        self.count_front();
    }

    /// Put the tab with this id in front, without counting it as used.
    pub(super) fn look_at_tab(&mut self, id: u64) {
        let found = self.tabs().position(|t| t.seat.id == id);
        if let Some(index) = found {
            self.look_at(index);
        }
    }

    fn look_at(&mut self, index: usize) {
        let index = index.min(self.tab_count() - 1);
        if index == self.before.len() {
            return;
        }
        self.leave_tab();
        let scrolloff = self.tab.reader.scrolloff;
        while index < self.before.len() {
            let Some(previous) = self.before.pop() else {
                break;
            };
            self.after
                .insert(0, std::mem::replace(&mut self.tab, previous));
        }
        while index > self.before.len() {
            let next = self.after.remove(0);
            self.before.push(std::mem::replace(&mut self.tab, next));
        }
        self.tab.reader.scrolloff = scrolloff;
        self.sync_layout();
    }

    /// Drop what belongs to the moment, not to the document.
    fn leave_tab(&mut self) {
        self.tab.anim = None;
        self.tab.popup = None;
        self.parser = Default::default();
        self.pending.clear();
    }

    pub(super) fn next_tab(&mut self) {
        self.step_tab(1);
    }

    pub(super) fn previous_tab(&mut self) {
        self.step_tab(self.tab_count() - 1);
    }

    fn step_tab(&mut self, by: usize) {
        if self.only_one_tab() {
            return;
        }
        self.go_to_tab((self.before.len() + by) % self.tab_count());
    }

    /// Show `tab`: in place of a blank one, else in a new tab after the one
    /// in front.
    pub(super) fn show_in_front(&mut self, mut tab: DocTab) {
        self.leave_tab();
        tab.reader.scrolloff = self.tab.reader.scrolloff;
        let old = std::mem::replace(&mut self.tab, tab);
        if !old.blank {
            self.before.push(old);
        }
        self.tab.seat = self.new_seat();
        self.count_front();
        self.sync_layout();
    }

    /// Show `tab` in place of the one in front, which `Ctrl-o` goes back to.
    pub(super) fn visit(&mut self, mut tab: DocTab) {
        self.leave_tab();
        self.save_tabs(&[&self.tab]);
        tab.reader.scrolloff = self.tab.reader.scrolloff;
        tab.order = self.tab.order;
        tab.seat = self.tab.seat;
        let mut old = std::mem::replace(&mut self.tab, tab);
        self.tab.older = std::mem::take(&mut old.older);
        old.newer.clear();
        // An open outline stays open from note to note.
        if old.outline_bar.is_some() && !self.tab.outline.is_empty() {
            self.tab.outline_bar = Some(Outline::default());
        }
        self.tab.older.push(old);
        if self.tab.older.len() > MOST_VISITED {
            self.tab.older.remove(0);
        }
        self.sync_layout();
    }

    /// `Ctrl-o` and `Ctrl-i` past the ends of this document's jumps: the
    /// document before or after it in this tab. False when there is none.
    pub(super) fn step_visited(&mut self, back: bool) -> bool {
        let from = match back {
            true => &mut self.tab.older,
            false => &mut self.tab.newer,
        };
        let Some(mut to) = from.pop() else {
            return false;
        };
        self.leave_tab();
        self.save_tabs(&[&self.tab]);
        to.older = std::mem::take(&mut self.tab.older);
        to.newer = std::mem::take(&mut self.tab.newer);
        to.reader.scrolloff = self.tab.reader.scrolloff;
        to.order = self.tab.order;
        to.seat = self.tab.seat;
        let left = std::mem::replace(&mut self.tab, to);
        match back {
            true => self.tab.newer.push(left),
            false => self.tab.older.push(left),
        }
        self.message = Some(super::open::file_name(self.tab.path()));
        self.sync_layout();
        true
    }

    /// Put `tab` behind the one in front, by its place on the command line.
    pub(super) fn put_behind(&mut self, mut tab: DocTab) {
        tab.seat = self.new_seat();
        let at = self
            .after
            .iter()
            .position(|t| t.order > tab.order)
            .unwrap_or(self.after.len());
        self.after.insert(at, tab);
    }

    /// Put `tab` where it was among those opened again with it, behind the
    /// one in front unless it is to be in front itself.
    pub(super) fn put_among(&mut self, mut tab: DocTab, front: bool) {
        if self.tab.blank {
            return self.show_in_front(tab);
        }
        tab.seat = self.new_seat();
        let at = self.tabs().position(|t| t.order > tab.order);
        let at = at.unwrap_or(self.tab_count());
        self.insert(at, tab);
        if front {
            self.go_to_tab(at);
        }
    }

    /// Put `tab` in front, as the one at `at` from the left.
    pub(super) fn put_at(&mut self, at: usize, mut tab: DocTab) {
        if self.tab.blank {
            return self.show_in_front(tab);
        }
        tab.seat = self.new_seat();
        let at = at.min(self.tab_count());
        self.insert(at, tab);
        self.go_to_tab(at);
    }

    /// The tab in front stays there.
    fn insert(&mut self, at: usize, tab: DocTab) {
        match at.checked_sub(self.before.len() + 1) {
            Some(after) => self.after.insert(after, tab),
            None => self.before.insert(at, tab),
        }
    }

    /// The files in tabs that can be opened again.
    pub(super) fn open_tabs(&self) -> Tabs {
        let lasts = |t: &&DocTab| !t.blank && !crate::piped::is_piped(t.path());
        let before = self.before.iter().filter(lasts).count();
        let files: Vec<PathBuf> = self
            .tabs()
            .filter(lasts)
            .map(|t| super::open::absolute(t.path()))
            .collect();
        Tabs {
            front: before.min(files.len().saturating_sub(1)),
            files,
        }
    }

    /// The tabs of the window that ended last, but for files that are gone
    /// or open here; when that leaves none, of the one before it.
    fn last_tabs(&self) -> Vec<(PathBuf, bool)> {
        let windows = match self.persist {
            true => StateManager::load().unwrap_or_default().windows,
            false => self.windows.clone(),
        };
        let open: Vec<PathBuf> = self
            .tabs()
            .filter(|t| !t.blank)
            .map(|t| super::open::absolute(t.path()))
            .collect();
        for Tabs { files, front } in windows.into_iter().rev() {
            let files = files.into_iter().enumerate();
            let mut left: Vec<(PathBuf, bool)> = files
                .map(|(i, file)| (file, i == front))
                .filter(|(file, _)| file.exists() && !open.contains(file))
                .collect();
            if !left.iter().any(|t| t.1) {
                if let Some(first) = left.first_mut() {
                    first.1 = true;
                }
            }
            if !left.is_empty() {
                return left;
            }
        }
        Vec::new()
    }

    /// Open the tabs of last time, after those that are open.
    pub(super) fn reopen_tabs(&mut self) {
        let last = self.last_tabs();
        if last.is_empty() {
            self.message = Some("No closed window to reopen".into());
            // Nothing is open behind the finder it was asked in.
            if self.tab.blank {
                self.open_finder(super::Scope::Library);
            }
            return;
        }
        let first = self
            .tabs()
            .filter_map(|t| t.order)
            .max()
            .map_or(0, |n| n + 1);
        for (nth, (file, front)) in last.into_iter().enumerate() {
            let nth = first + nth;
            self.open_path(&file, super::Goes::Reopened { nth, front });
        }
    }

    /// What `Ctrl-r` in the finder would open.
    pub(super) fn reopen_hint(&self) -> Option<String> {
        let last = self.last_tabs();
        let names: Vec<String> = last.iter().map(|t| super::open::file_name(&t.0)).collect();
        (!names.is_empty()).then(|| {
            let these = names.join(", ");
            match names.len() {
                1 => format!("Ctrl-r reopens {these}"),
                n => format!("Ctrl-r reopens the last {n} tabs: {these}"),
            }
        })
    }

    /// Close the tab in front; true when it was the last, to quit.
    pub(super) fn close_tab(&mut self) -> bool {
        if self.tab.blank {
            return true;
        }
        let at = self.before.len();
        let next = if !self.after.is_empty() {
            self.after.remove(0)
        } else if let Some(previous) = self.before.pop() {
            previous
        } else if self.opener.is_loading() {
            DocTab::blank(self.new_reader(), self.default_review)
        } else {
            // Saved with the rest when wodu ends.
            return true;
        };
        self.leave_tab();
        self.save_tabs(&[&self.tab]);
        let scrolloff = self.tab.reader.scrolloff;
        let closed = std::mem::replace(&mut self.tab, next);
        self.remember_closed(&closed, at);
        if self.tab_list.is_none() {
            let name = super::open::file_name(closed.path());
            self.message = Some(format!("Closed {name} (Space b u reopens it)"));
            self.message_is_error = false;
        }
        self.tab.reader.scrolloff = scrolloff;
        // Closed from the list of tabs, the next is only looked at.
        if self.tab_list.is_none() {
            self.count_front();
        }
        self.sync_layout();
        false
    }

    fn remember_closed(&mut self, tab: &DocTab, at: usize) {
        self.closed.push(Closed {
            path: super::open::absolute(tab.path()),
            at,
            saved: tab.saved_state(&self.cmd_history),
        });
    }

    /// `Space b u`: open the tab closed last again, where it was and at the
    /// line it was at. Again, the one closed before it.
    pub(super) fn undo_close(&mut self) {
        while let Some(closed) = self.closed.pop() {
            let path = closed.path.clone();
            let open = self.tabs().any(|t| super::open::absolute(t.path()) == path);
            if open {
                continue;
            }
            if path.exists() {
                self.coming_back.push(closed);
            }
            return self.open_path(&path, super::Goes::Back);
        }
        self.message = Some("No closed tab to reopen".into());
    }

    /// The names in the bar: file names, with as much of the folder as it
    /// takes to tell two alike apart.
    pub(super) fn tab_names(&self) -> Vec<String> {
        let paths: Vec<PathBuf> = self
            .tabs()
            .map(|t| super::open::absolute(t.path()))
            .collect();
        names(&paths.iter().map(PathBuf::as_path).collect::<Vec<_>>())
    }

    /// `Space b j`: show a letter on each tab.
    pub(super) fn label_tabs(&mut self) {
        if self.only_one_tab() {
            return;
        }
        // A name, its letter, the spaces around them and the bar after.
        let names = self.tab_names();
        let wide: usize = names.iter().map(|n| n.width().min(MAX_NAME) + 5).sum();
        let all_fit = wide <= self.tab_bar.width as usize + 1 && names.len() <= LETTERS.len();
        if all_fit {
            self.tab_letters = true;
            self.message = Some("Tab: press its letter".into());
        } else {
            self.open_tab_list(true);
        }
    }

    /// The key after `Space b j`.
    pub(super) fn tab_letter(&mut self, c: char) {
        match LETTERS.chars().position(|l| l == c) {
            Some(i) if i < self.tab_count() => self.go_to_tab(i),
            _ => self.message = Some(format!("No tab {c}")),
        }
    }

    /// The tab under a click at (`x`, `y`).
    pub(super) fn tab_at(&self, x: u16, y: u16) -> Option<usize> {
        if self.tab_bar.height == 0 || y != self.tab_bar.y {
            return None;
        }
        self.tab_cells
            .iter()
            .find(|(start, end, _)| (*start..*end).contains(&x))
            .map(|&(_, _, i)| i)
    }

    pub(super) fn draw_tabs(&mut self, f: &mut Frame, area: Rect) {
        self.tab_bar = area;
        self.tab_cells.clear();
        if area.height == 0 || area.width == 0 {
            return;
        }
        let front = self.before.len();
        let width = area.width as usize;
        let letters = self.tab_letters;
        let texts: Vec<String> = self
            .tab_names()
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let mark = match (letters, LETTERS.chars().nth(i)) {
                    (true, Some(c)) => format!("{c} "),
                    _ if i == front => "▸ ".into(),
                    _ => String::new(),
                };
                let room = MAX_NAME.min(width.saturating_sub(4)).max(1);
                format!(" {mark}{} ", shorten(name, room))
            })
            .collect();
        // Start far enough right that the tab in front shows whole.
        let size = |i: usize| texts[i].width() + 1;
        let mut first = 0;
        while first < front && (first..=front).map(size).sum::<usize>() > width + 1 {
            first += 1;
        }
        let dim = Style::default().fg(Color::DarkGray);
        let mut spans = Vec::new();
        let mut x = area.x;
        for (i, text) in texts.into_iter().enumerate().skip(first) {
            let style = if i == front {
                self.background.status().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            let end = x.saturating_add(text.width() as u16).min(area.right());
            if x >= area.right() {
                break;
            }
            self.tab_cells.push((x, end, i));
            spans.push(Span::styled(text, style));
            spans.push(Span::styled("│", dim));
            x = end + 1;
        }
        f.render_widget(Paragraph::new(Line::from(spans)), area);
    }
}

/// Names for `paths` that differ: file names, then with one folder more for
/// as long as two are the same.
fn names(paths: &[&Path]) -> Vec<String> {
    let name = |path: &Path, parts: usize| {
        let all: Vec<String> = path
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        let from = all.len().saturating_sub(parts);
        all[from..].iter().collect::<PathBuf>()
    };
    let deepest = paths
        .iter()
        .map(|p| p.components().count())
        .max()
        .unwrap_or(1);
    let mut parts = vec![1; paths.len()];
    for _ in 1..deepest {
        let now: Vec<PathBuf> = paths.iter().zip(&parts).map(|(p, &n)| name(p, n)).collect();
        for (i, n) in parts.iter_mut().enumerate() {
            let twin = (0..now.len()).any(|j| j != i && now[j] == now[i] && paths[j] != paths[i]);
            if twin {
                *n += 1;
            }
        }
    }
    paths
        .iter()
        .zip(&parts)
        .map(|(p, &n)| name(p, n).to_string_lossy().to_string())
        .collect()
}

/// `name` in at most `room` columns: the middle goes, the end (with the
/// extension) stays.
fn shorten(name: &str, room: usize) -> String {
    if name.width() <= room {
        return name.to_string();
    }
    let tail_room = (room / 3).min(10);
    let mut tail = Vec::new();
    let mut used = 0;
    for c in name.chars().rev() {
        let w = c.width().unwrap_or(0);
        if used + w > tail_room {
            break;
        }
        used += w;
        tail.push(c);
    }
    let mut out = String::new();
    let mut head = 0;
    for c in name.chars() {
        let w = c.width().unwrap_or(0);
        if head + w + 1 + used > room {
            break;
        }
        head += w;
        out.push(c);
    }
    out.push('…');
    out.extend(tail.iter().rev());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_util::*;
    use crate::layout::TextPos;

    #[test]
    fn names_differ_by_their_folders() {
        let n = |p: &[&str]| names(&p.iter().map(Path::new).collect::<Vec<_>>());
        assert_eq!(n(&["/a/x.docx", "/b/y.md"]), ["x.docx", "y.md"]);
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(
            n(&["/a/r.docx", "/b/r.docx", "/b/z.docx"]),
            [
                format!("a{sep}r.docx"),
                format!("b{sep}r.docx"),
                "z.docx".into()
            ]
        );
        assert_eq!(
            n(&["/a/c/r.docx", "/b/c/r.docx"]),
            [format!("a{sep}c{sep}r.docx"), format!("b{sep}c{sep}r.docx")]
        );
        // The same file twice stays short.
        assert_eq!(n(&["/a/r.docx", "/a/r.docx"]), ["r.docx", "r.docx"]);
    }

    #[test]
    fn long_names_keep_their_ends() {
        assert_eq!(shorten("paper.docx", 10), "paper.docx");
        let s = shorten("geodynamics-of-large-plumes.docx", 20);
        assert_eq!(s.width(), 20);
        assert!(s.starts_with("geodyn") && s.ends_with(".docx"), "{s}");
        assert!(shorten("板块重建与超大陆旋回.docx", 12).width() <= 12);
        assert_eq!(shorten("abc", 1).width(), 1);
    }

    #[test]
    fn places_move_with_their_text() {
        let body = vec![
            heading(1, "One", None),
            para("first"),
            heading(1, "Two", None),
            para("second"),
        ];
        let before = DocLayout::build(&doc(body.clone()), 40, &opts());
        let at = |block| TextPos { block, ch: 2 };
        let saved = DocumentState {
            pos: Some(at(3)),
            pos_text: place::snippet_of(&before, 3),
            top_pos: Some(at(2)),
            top_text: place::snippet_of(&before, 2),
            marks: [('a', at(1)), ('b', at(0))].into(),
            mark_texts: [
                ('a', place::snippet_of(&before, 1)),
                ('b', "gone from the file".into()),
            ]
            .into(),
            folds: vec![2],
            fold_texts: vec![place::snippet_of(&before, 2)],
            ..DocumentState::default()
        };
        let mut edited = vec![para("new"), para("also new")];
        edited.extend(body);
        let after = DocLayout::build(&doc(edited), 40, &opts());
        let moved = relocate(&after, saved);
        assert_eq!(moved.pos, Some(at(5)));
        assert_eq!(moved.top_pos, Some(at(4)));
        assert_eq!(moved.marks, [('a', at(3))].into());
        assert_eq!(moved.folds, vec![4]);
    }

    #[test]
    fn places_from_an_older_version_keep_their_numbers() {
        let l = DocLayout::build(&doc(vec![heading(1, "One", None), para("x")]), 40, &opts());
        let at = TextPos { block: 1, ch: 0 };
        let saved = DocumentState {
            pos: Some(at),
            marks: [('a', at)].into(),
            folds: vec![0],
            ..DocumentState::default()
        };
        let same = relocate(&l, saved);
        assert_eq!(same.pos, Some(at));
        assert_eq!(same.marks, [('a', at)].into());
        assert_eq!(same.folds, vec![0]);
    }
}

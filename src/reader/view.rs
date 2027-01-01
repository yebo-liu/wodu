//! Reader state: cursor, viewport, mode, marks, jumps and search, and how
//! each [`Command`] changes them.

use std::collections::BTreeSet;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::labels::{self, LabelSession, Then};
use super::marks::{JumpList, Marks};
use super::review::{Selection, Target};
use super::search::{Prompt, SearchState};
use super::{fold, review, select, text};
use crate::layout::Anchor;
use crate::layout::{search, DocLayout, Pos, Query, TextPos};
use crate::vim::line_edit::{Edit, LineEdit};
use crate::vim::{
    Command, FindKind, Motion, ReviewKind, Scroll, TextObject, VisualKind, YankTarget,
};

/// `want_col` value that keeps the cursor at the end of each line (after `$`).
const END_COL: u16 = u16::MAX;

/// What the screen has to do after a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    None,
    Quit,
    /// Copy this text to the clipboard.
    Yank(String),
    Message(String),
    OpenOutline,
    ToggleHelp,
    CopyDocument,
    /// A page move from `from_top`: animate it if smooth scrolling is on.
    Animate {
        from_top: usize,
    },
    /// Open the `:` command line.
    CommandLine,
    /// A command for the app: review mode, sidebar, popup, links, windows.
    App(Command),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Reading: the view scrolls and the cursor is hidden (it stays on the
    /// selected item or near the top of the screen).
    Normal,
    /// `c`: the cursor shows and Vim's motions move it.
    Cursor,
    Visual {
        kind: VisualKind,
        anchor: Pos,
    },
    /// Typing a search (`/` or `?`).
    Prompt,
    /// Choosing a label (`C`, `V`, `f`).
    Label,
}

#[derive(Debug, Clone)]
pub struct ReaderState {
    pub cursor: Pos,
    /// Column `j`/`k` aim for.
    pub want_col: u16,
    /// First visible line.
    pub top: usize,
    /// Visible text rows.
    pub height: u16,
    pub scrolloff: u16,
    pub mode: Mode,
    /// The item selected in normal mode (`]a`, `]s`, `f`).
    pub selection: Option<Selection>,
    /// Normal mode reads without a cursor (the `vim` preset). Off for the
    /// `default` and `less` presets, whose normal mode keeps its cursor.
    pub reading: bool,
    pub marks: Marks,
    pub jumps: JumpList,
    pub search: SearchState,
    /// Search matches are highlighted.
    pub highlight: bool,
    /// The label jump in progress, in `Mode::Label`.
    pub labels: Option<LabelSession>,
    /// Element indices of closed headings (the layout's `folds`).
    pub folds: BTreeSet<usize>,
    /// `folds` changed: the app rebuilds the layout with them, then calls
    /// [`ReaderState::refolded`]. The app clears the flag.
    pub refold: bool,
    /// Where to go once the layout shows the folds opened to reach it, and
    /// whether to land on the first non-blank of its line (`'x`).
    target: Option<(TextPos, bool)>,
    last_find: Option<(FindKind, char)>,
}

impl ReaderState {
    pub fn new(scrolloff: u16) -> Self {
        Self {
            cursor: Pos::default(),
            want_col: 0,
            top: 0,
            height: 1,
            scrolloff,
            mode: Mode::Normal,
            selection: None,
            reading: false,
            marks: Marks::default(),
            jumps: JumpList::default(),
            search: SearchState {
                forward: true,
                ..SearchState::default()
            },
            highlight: true,
            labels: None,
            folds: BTreeSet::new(),
            refold: false,
            target: None,
            last_find: None,
        }
    }

    /// A reader for a preset; `reading` for the `vim` preset, whose normal
    /// mode reads without a cursor.
    pub fn reader(scrolloff: u16, reading: bool) -> Self {
        Self {
            reading,
            ..Self::new(scrolloff)
        }
    }

    /// Scrolloff in use: never more than half the window.
    fn so(&self) -> usize {
        (self.scrolloff as usize).min((self.height as usize).saturating_sub(1) / 2)
    }

    /// The selection and the anchors it covers (none for a heading, figure,
    /// table or equation). None when nothing is selected or the layout no
    /// longer has it.
    pub fn selected(&self, l: &DocLayout) -> Option<(Selection, Vec<Anchor>)> {
        let sel = self.selection?;
        l.blocks.get(sel.at.block)?;
        let anchors = match sel.target {
            Target::Review(kind) => review::at(l, sel.at)
                .into_iter()
                .filter(|a| review::kinds(kind).contains(&a.kind))
                .collect(),
            Target::Heading => Vec::new(),
        };
        Some((sel, anchors))
    }

    /// In normal mode, put the hidden cursor where actions start: on the
    /// selection while it is on screen, else (dropping the selection) on the
    /// first line of text below the top margin.
    pub fn park(&mut self, l: &DocLayout) {
        if !self.reading || self.mode != Mode::Normal || l.is_empty() {
            return;
        }
        let bottom = (self.top + self.height as usize).min(l.lines.len());
        if let Some(sel) = self.selection {
            let pos = l.screen_pos(sel.at);
            if (self.top..bottom).contains(&pos.line) && l.blocks.get(sel.at.block).is_some() {
                self.cursor = pos;
                self.want_col = pos.col;
                return;
            }
            self.selection = None;
        }
        let (lo, hi) = self.cursor_band(l);
        let line = (lo..=hi)
            .find(|&i| l.lines[i].block.is_some())
            .unwrap_or(lo);
        self.cursor = first_non_blank(l, line);
        self.want_col = self.cursor.col;
    }

    /// Select the item at the cursor after a `]x` or heading move.
    fn select_here(&mut self, l: &DocLayout, mut target: Target) {
        // In a closed fold that is about to open, the cursor waits outside.
        let mut at = match self.target {
            Some((target, _)) => target,
            None => l.text_pos(self.cursor),
        };
        // `]v` stops at several kinds: the selection is of the one found.
        if target == Target::Review(ReviewKind::Any) {
            let found = review::at(l, at)
                .into_iter()
                .filter(|a| review::kinds(ReviewKind::Any).contains(&a.kind))
                .find_map(|a| review::kind_of(a.kind));
            target = Target::Review(found.unwrap_or(ReviewKind::Any));
        }
        if target == Target::Heading {
            at.ch = 0;
        }
        self.selection = Some(Selection { target, at });
    }

    /// The lines `h` / `l` move by where the document records no pages: a
    /// screen less two lines, which stay in sight.
    fn screen_step(&self) -> usize {
        (self.height as usize).saturating_sub(2).max(1)
    }

    /// The page the screen with `top` as its first line is on, and how many
    /// there are, both from 1: Word's pages when the document records them,
    /// else screens as `h` / `l` turn them. Screens are counted back from
    /// the end, so the pages left are the times `l` takes to reach it, and
    /// each `l` adds one wherever the screen was scrolled to.
    pub fn page_at(&self, l: &DocLayout, top: usize) -> (usize, usize) {
        if let Some(page) = l.page_of(top) {
            return page;
        }
        let step = self.screen_step();
        let full = l.lines.len().saturating_sub(self.height as usize);
        let pages = full.div_ceil(step) + 1;
        (pages - (full - top.min(full)).div_ceil(step), pages)
    }

    /// `h` / `l`: one page back or forward: Word's pages when the document
    /// records them, else one screen less two lines.
    fn page(&mut self, l: &DocLayout, forward: bool, count: Option<usize>) -> Outcome {
        let n = count.unwrap_or(1).max(1);
        let h = self.height as usize;
        let full = l.lines.len().saturating_sub(h);
        let from_top = self.top;
        let starts = &l.page_starts;
        self.top = if !starts.is_empty() {
            // The page the top line is on; back from inside a page goes to
            // its start first.
            let here = starts.partition_point(|&s| s <= self.top).max(1) - 1;
            let target = if forward {
                (here + n).min(starts.len())
            } else if self.top > starts[here] {
                here.saturating_sub(n - 1)
            } else {
                here.saturating_sub(n)
            };
            starts.get(target).copied().unwrap_or(full).min(full)
        } else {
            let step = self.screen_step() * n;
            if forward {
                (self.top + step).min(full)
            } else {
                self.top.saturating_sub(step)
            }
        };
        self.park(l);
        if self.top != from_top {
            Outcome::Animate { from_top }
        } else {
            Outcome::None
        }
    }

    pub fn set_height(&mut self, l: &DocLayout, height: u16) {
        self.height = height.max(1);
        self.clamp_view(l);
    }

    /// The current selection, ordered, while in visual mode.
    pub fn selection(&self) -> Option<(Pos, Pos, VisualKind)> {
        let mode = match (&self.mode, &self.labels) {
            (Mode::Label, Some(s)) => s.prev,
            _ => self.mode,
        };
        match mode {
            Mode::Visual { kind, anchor } => {
                let (a, b) = if anchor <= self.cursor {
                    (anchor, self.cursor)
                } else {
                    (self.cursor, anchor)
                };
                Some((a, b, kind))
            }
            _ => None,
        }
    }

    /// Index of the search match under the cursor.
    pub fn current_match(&self, l: &DocLayout) -> Option<usize> {
        self.search.current_at(l.text_pos(self.cursor))
    }

    /// Keep the cursor's source position (and its row on screen) across a
    /// relayout for a new width.
    pub fn relayout(&mut self, old: &DocLayout, new: &DocLayout) {
        // Labels point at screen cells of the old layout.
        self.cancel_labels();
        let row = self.cursor.line.saturating_sub(self.top);
        let map = |p: Pos| new.screen_pos(old.text_pos(p));
        self.cursor = map(self.cursor);
        if let Mode::Visual { kind, anchor } = self.mode {
            self.mode = Mode::Visual {
                kind,
                anchor: map(anchor),
            };
        }
        if let Some(p) = self.search.prompt.as_mut() {
            p.origin = new.screen_pos(old.text_pos(p.origin));
            p.origin_top = p.origin.line.saturating_sub(row);
        }
        if self.want_col != END_COL {
            self.want_col = self.cursor.col;
        }
        self.top = self.cursor.line.saturating_sub(row);
        self.clamp_view(new);
    }

    /// After the folds changed: keep the cursor's row on screen, then go to
    /// the position that opened a fold, if any. The app calls it with the
    /// layout built for the old folds and the one built for `folds`:
    ///
    /// ```ignore
    /// if r.refold {
    ///     r.refold = false;
    ///     opts.folds = r.folds.iter().copied().collect();
    ///     let new = DocLayout::build(&doc, width, &opts);
    ///     r.refolded(&old, &new);
    /// }
    /// ```
    pub fn refolded(&mut self, old: &DocLayout, new: &DocLayout) {
        self.relayout(old, new);
        if let Some((t, line_start)) = self.target.take() {
            self.goto_text(new, t, false);
            if line_start {
                self.cursor = first_non_blank(new, self.cursor.line);
                self.want_col = self.cursor.col;
            }
            self.clamp_view(new);
        }
    }

    /// Move to a source position, optionally recording a jump. A position in
    /// a closed fold opens the folds hiding it: the cursor waits on the closed
    /// heading until [`ReaderState::refolded`] moves it there.
    pub fn goto_text(&mut self, l: &DocLayout, t: TextPos, jump: bool) {
        if jump {
            self.record_jump(l);
        }
        if let Some(block) = l.blocks.get(t.block).filter(|b| b.hidden) {
            for i in fold::containing(l, block.element) {
                self.folds.remove(&l.sections[i].element);
            }
            self.refold = true;
            self.target = Some((t, false));
        }
        self.cursor = l.screen_pos(t);
        self.want_col = self.cursor.col;
        self.clamp_view(l);
    }

    /// Show `t` near the top of the screen without recording a jump: a
    /// picker's preview. A position in a closed fold opens it; call again
    /// once the layout shows it open (`refold` is set until then).
    pub fn preview(&mut self, l: &DocLayout, t: TextPos) {
        self.goto_text(l, t, false);
        if !self.refold {
            // From the block's first line: a figure's picture is above the
            // line the cursor stops on.
            let first = l
                .blocks
                .get(t.block)
                .map_or(self.cursor.line, |b| b.lines.start.min(self.cursor.line));
            self.top = first.saturating_sub(self.so());
            self.clamp_view(l);
        }
    }

    /// Put the cursor at `cursor` with `top` the first line shown, as before
    /// a picker's previews moved them.
    pub fn restore_view(&mut self, l: &DocLayout, cursor: TextPos, top: TextPos) {
        self.goto_text(l, cursor, false);
        self.top = l.screen_pos(top).line.min(self.cursor.line);
        self.clamp_view(l);
    }

    /// Put the cursor and top line back exactly, in the layout they were in.
    pub fn restore_exact(&mut self, l: &DocLayout, cursor: Pos, top: usize) {
        self.cursor = cursor;
        self.want_col = cursor.col;
        self.top = top;
        self.clamp_view(l);
    }

    /// A picker's choice: go to `to`, the jump list remembering `from`,
    /// where the cursor was before the previews moved it.
    pub fn jump_from(&mut self, l: &DocLayout, from: TextPos, to: TextPos) {
        self.cursor = l.screen_pos(from);
        self.record_jump(l);
        self.preview(l, to);
    }

    /// Jump to a heading line and show it at the top (outline selection).
    pub fn goto_heading(&mut self, l: &DocLayout, line: usize) {
        self.record_jump(l);
        self.cursor = first_non_blank(l, line);
        self.want_col = self.cursor.col;
        self.top = line.saturating_sub(self.so());
        self.clamp_view(l);
    }

    /// Mouse click: put the cursor on the clicked cell.
    pub fn click(&mut self, l: &DocLayout, p: Pos) {
        if self.mode == Mode::Prompt || l.is_empty() {
            return;
        }
        self.mode = Mode::Normal;
        self.cursor = l.snap(p.line, p.col);
        self.want_col = self.cursor.col;
    }

    /// Mouse drag: select from the cursor to the dragged-to cell.
    pub fn drag(&mut self, l: &DocLayout, p: Pos) {
        if self.mode == Mode::Prompt || l.is_empty() {
            return;
        }
        if !matches!(self.mode, Mode::Visual { .. }) {
            self.mode = Mode::Visual {
                kind: VisualKind::Char,
                anchor: self.cursor,
            };
        }
        self.cursor = l.snap(p.line, p.col);
        self.want_col = self.cursor.col;
        self.clamp_view(l);
    }

    fn record_jump(&mut self, l: &DocLayout) {
        let here = l.text_pos(self.cursor);
        self.marks.last_jump = Some(here);
        self.jumps.push(here);
    }

    /// Lines the cursor covers: a figure counts from the cursor to its last row.
    fn extent(&self, l: &DocLayout) -> (usize, usize) {
        let line = self.cursor.line;
        match l.figure_at(line) {
            Some((_, f)) => (line, f.first_line + f.rows as usize - 1),
            // Or to that of the pictures beside it in a table.
            None => (line, l.pictures_end(line).unwrap_or(line)),
        }
    }

    /// Scroll so the cursor is visible with `scrolloff` lines around it.
    fn clamp_view(&mut self, l: &DocLayout) {
        if l.is_empty() {
            self.top = 0;
            return;
        }
        let so = self.so();
        let h = self.height as usize;
        let (c0, c1) = self.extent(l);
        if c0 < self.top + so {
            self.top = c0.saturating_sub(so);
        } else {
            let need = (c1 + so).min(l.last_line());
            if need >= self.top + h {
                self.top = (need + 1 - h).min(c0.saturating_sub(so));
            }
        }
        self.top = self.top.min(l.last_line());
    }

    /// After the view scrolled, bring the cursor back inside it.
    fn follow_cursor(&mut self, l: &DocLayout) {
        let (lo, hi) = self.cursor_band(l);
        if self.cursor.line < lo {
            self.cursor = l.snap(lo, self.want_col);
        } else if self.cursor.line > hi {
            self.cursor = l.snap(hi, self.want_col);
        }
    }

    /// Lines the cursor may sit on without scrolling.
    fn cursor_band(&self, l: &DocLayout) -> (usize, usize) {
        let so = self.so();
        let last = l.last_line();
        let bottom = (self.top + self.height as usize - 1).min(last);
        let lo = if self.top == 0 { 0 } else { self.top + so };
        let hi = if bottom == last {
            last
        } else {
            bottom.saturating_sub(so)
        };
        (lo.min(hi), hi)
    }

    /// Apply one command.
    pub fn apply(&mut self, l: &DocLayout, cmd: Command) -> Outcome {
        match cmd {
            Command::Quit => return Outcome::Quit,
            Command::ToggleHelp => return Outcome::ToggleHelp,
            Command::ToggleOutline => return Outcome::OpenOutline,
            Command::CopyDocument => return Outcome::CopyDocument,
            Command::CommandLine => return Outcome::CommandLine,
            Command::CycleReview
            | Command::References
            | Command::ToggleSidebar
            | Command::Popup
            | Command::OpenLink
            | Command::GotoTarget
            | Command::OpenInZotero
            | Command::Window(_)
            | Command::Leader(_) => return Outcome::App(cmd),
            Command::Flash { visual } if !l.is_empty() => {
                return self.start_labels(l, if visual { Then::Visual } else { Then::Cursor })
            }
            Command::Hints if !l.is_empty() => {
                return self.start_labels(l, Then::Select(Vec::new()))
            }
            Command::Activate
            | Command::YankItem { .. }
            | Command::Highlight(_)
            | Command::HighlightWithNote
            | Command::DeleteHighlight => return Outcome::App(cmd),
            _ if l.is_empty() => return Outcome::None,
            _ => {}
        }
        match cmd {
            Command::Move { motion, count } if self.reading && self.mode == Mode::Normal => {
                self.normal_move(l, motion, count)
            }
            Command::Move { motion, count } => self.do_move(l, motion, count),
            Command::Scroll { scroll, count } => {
                let out = self.do_scroll(l, scroll, count);
                if !matches!(
                    scroll,
                    Scroll::CursorCenter | Scroll::CursorTop | Scroll::CursorBottom
                ) {
                    self.park(l);
                }
                out
            }
            Command::Yank { target, count } => {
                let out = self.yank(l, target, count);
                self.park(l);
                out
            }
            Command::SelectObject(obj) => self.select_object(l, obj),
            Command::Visual(kind) => {
                self.mode = match self.mode {
                    Mode::Visual { kind: k, .. } if k == kind => Mode::Normal,
                    Mode::Visual { anchor, .. } => Mode::Visual { kind, anchor },
                    _ => Mode::Visual {
                        kind,
                        anchor: self.cursor,
                    },
                };
                Outcome::None
            }
            Command::SwapVisualEnds => {
                if let Mode::Visual { kind, anchor } = self.mode {
                    self.mode = Mode::Visual {
                        kind,
                        anchor: self.cursor,
                    };
                    self.cursor = anchor;
                    self.want_col = anchor.col;
                    self.clamp_view(l);
                }
                Outcome::None
            }
            Command::StartSearch { forward } => {
                self.search.prompt = Some(Prompt {
                    edit: LineEdit::new(),
                    forward,
                    origin: self.cursor,
                    origin_top: self.top,
                    origin_want: self.want_col,
                    saved: (self.search.query.clone(), self.search.matches.clone()),
                });
                self.mode = Mode::Prompt;
                Outcome::None
            }
            Command::SearchNext { reverse, count } => {
                if self.search.query.is_none() {
                    return Outcome::Message("No previous search".into());
                }
                let forward = self.search.forward != reverse;
                self.search_step(l, forward, count.unwrap_or(1))
            }
            Command::SearchWord { forward, count } => {
                let Some(word) = text::word_under(l, self.cursor) else {
                    return Outcome::Message("No word under cursor".into());
                };
                let mut q = Query::word(&word);
                q.case_sensitive = false;
                self.search.push_history(&word);
                self.search.set_query(l, q);
                self.search.forward = forward;
                self.search_step(l, forward, count.unwrap_or(1))
            }
            Command::SetMark(c) => {
                self.marks.set(c, l.text_pos(self.cursor));
                Outcome::None
            }
            Command::JumpMark { mark, exact } => {
                let Some(t) = self.marks.get(mark) else {
                    return Outcome::Message(format!("Mark not set: {mark}"));
                };
                self.goto_text(l, t, true);
                if !exact {
                    self.cursor = first_non_blank(l, self.cursor.line);
                    self.want_col = self.cursor.col;
                    if let Some((_, line_start)) = self.target.as_mut() {
                        *line_start = true;
                    }
                }
                Outcome::None
            }
            Command::JumpOlder { count } => {
                let here = l.text_pos(self.cursor);
                match self.jumps.older(here, count.unwrap_or(1)) {
                    Some(t) => self.goto_text(l, t, false),
                    None => return Outcome::Message("Already at oldest position".into()),
                }
                Outcome::None
            }
            Command::JumpNewer { count } => {
                match self.jumps.newer(count.unwrap_or(1)) {
                    Some(t) => self.goto_text(l, t, false),
                    None => return Outcome::Message("Already at newest position".into()),
                }
                Outcome::None
            }
            Command::ClearHighlight => {
                self.highlight = !self.highlight;
                Outcome::None
            }
            Command::Escape => {
                match self.mode {
                    Mode::Visual { .. } | Mode::Cursor => {
                        self.mode = Mode::Normal;
                        self.park(l);
                    }
                    _ => {
                        self.highlight = false;
                        self.selection = None;
                        self.park(l);
                    }
                }
                Outcome::None
            }
            Command::Fold(f) => match fold::apply(l, &mut self.folds, self.cursor.line, f) {
                Ok(()) => {
                    self.refold = true;
                    Outcome::None
                }
                Err(e) => Outcome::Message(e),
            },
            Command::Page { forward, count } => self.page(l, forward, count),
            Command::EnterCursor => {
                self.mode = Mode::Cursor;
                Outcome::None
            }
            Command::DeleteMark(c) => {
                self.marks.remove(c);
                Outcome::None
            }
            Command::DeleteAllMarks => {
                self.marks.clear();
                Outcome::None
            }
            Command::SearchSelection => {
                let Some((a, b, kind)) = self.selection() else {
                    return Outcome::None;
                };
                let text = select::visual_range(l, a, b, kind)
                    .map(|(s, e)| select::text(l, s, e))
                    .unwrap_or_default();
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                self.mode = Mode::Normal;
                if text.is_empty() {
                    return Outcome::None;
                }
                let mut q = Query::new(&text);
                q.case_sensitive = false;
                self.search.push_history(&text);
                self.search.set_query(l, q);
                self.search.forward = true;
                self.highlight = true;
                self.search_step(l, true, 1)
            }
            Command::Flash { .. }
            | Command::Hints
            | Command::Activate
            | Command::YankItem { .. }
            | Command::Highlight(_)
            | Command::HighlightWithNote
            | Command::DeleteHighlight => Outcome::None,
            Command::Quit
            | Command::ToggleHelp
            | Command::ToggleOutline
            | Command::CopyDocument
            | Command::CommandLine
            | Command::CycleReview
            | Command::References
            | Command::ToggleSidebar
            | Command::Popup
            | Command::OpenLink
            | Command::GotoTarget
            | Command::OpenInZotero
            | Command::Window(_)
            | Command::Leader(_) => Outcome::None,
        }
    }

    /// A move in normal mode: `]x` and heading moves select what they reach;
    /// `{` `}` bring the previous or next paragraph to the top; the rest move
    /// the hidden cursor and the view follows.
    fn normal_move(&mut self, l: &DocLayout, motion: Motion, count: Option<usize>) -> Outcome {
        match motion {
            Motion::Review { kind, forward } => {
                let start = TextPos::default();
                let count = match count.unwrap_or(1) {
                    // Nothing comes before an item that starts the document,
                    // so it is not "next" from there: it counts here.
                    n if self.selection.is_none()
                        && self.top == 0
                        && forward
                        && l.text_pos(self.cursor) == start
                        && review::next(l, TextPos { block: 0, ch: 1 }, kind, false, 1)
                            == Some(start) =>
                    {
                        if n == 1 {
                            self.goto_text(l, start, true);
                            self.select_here(l, Target::Review(kind));
                            return Outcome::None;
                        }
                        Some(n - 1)
                    }
                    n => Some(n),
                };
                // With nothing selected, look from the top of the screen, not
                // from the parked cursor below the margin.
                if self.selection.is_none() && self.top > 0 {
                    self.cursor = l.snap(self.top - 1, END_COL);
                }
                let out = self.do_move(l, motion, count);
                if out == Outcome::None {
                    self.select_here(l, Target::Review(kind));
                }
                out
            }
            Motion::SectionFwd | Motion::SectionBack => {
                let from = self.cursor;
                let out = self.do_move(l, motion, count);
                if self.cursor != from {
                    self.select_here(l, Target::Heading);
                }
                out
            }
            Motion::ParaFwd | Motion::ParaBack => {
                let n = count.unwrap_or(1).max(1);
                let from = l.snap(self.top + self.so(), 0);
                let to = if motion == Motion::ParaFwd {
                    text::para_fwd(l, from, n)
                } else {
                    text::para_back(l, from, n)
                };
                let full = l.lines.len().saturating_sub(self.height as usize);
                self.top = to.line.saturating_sub(self.so()).min(full);
                self.selection = None;
                self.park(l);
                Outcome::None
            }
            _ => {
                self.selection = None;
                self.do_move(l, motion, count)
            }
        }
    }

    fn do_move(&mut self, l: &DocLayout, motion: Motion, count: Option<usize>) -> Outcome {
        if let Motion::Review { kind, forward } = motion {
            let here = l.text_pos(self.cursor);
            let n = count.unwrap_or(1);
            return match review::next(l, here, kind, forward, n) {
                Some(t) => {
                    self.goto_text(l, t, true);
                    Outcome::None
                }
                None => Outcome::Message(format!("No more {}", review::plural(kind))),
            };
        }
        let from = self.cursor;
        let Some(target) = self.motion_target(l, motion, count) else {
            return Outcome::None;
        };
        if is_jump(motion) && target != from {
            self.record_jump(l);
        }
        self.cursor = target;
        match motion {
            Motion::Up | Motion::Down => {}
            Motion::LineEnd => self.want_col = END_COL,
            _ => self.want_col = target.col,
        }
        self.clamp_view(l);
        Outcome::None
    }

    /// Where a motion leads from the cursor, without moving it.
    fn motion_target(
        &mut self,
        l: &DocLayout,
        motion: Motion,
        count: Option<usize>,
    ) -> Option<Pos> {
        let n = count.unwrap_or(1).max(1);
        let from = self.cursor;
        let last = l.last_line();
        let pos = match motion {
            Motion::Review { kind, forward } => {
                let t = review::next(l, l.text_pos(from), kind, forward, n)?;
                l.screen_pos(t)
            }
            Motion::Left | Motion::Right => {
                let cells = &l.lines[from.line].cells;
                let i = l.cell_index(from)?;
                let j = if motion == Motion::Left {
                    i.saturating_sub(n)
                } else {
                    (i + n).min(cells.len() - 1)
                };
                Pos {
                    line: from.line,
                    col: cells[j].col,
                }
            }
            Motion::Down => {
                let mut line = from.line;
                for _ in 0..n {
                    line = line_down(l, line);
                }
                l.snap(line, self.want_col)
            }
            Motion::Up => {
                let mut line = from.line;
                for _ in 0..n {
                    line = line_up(l, line);
                }
                l.snap(line, self.want_col)
            }
            Motion::LineStart => l.snap(from.line, 0),
            Motion::FirstNonBlank => first_non_blank(l, from.line),
            Motion::LineEnd => {
                let mut line = from.line;
                for _ in 1..n {
                    line = line_down(l, line);
                }
                l.snap(line, END_COL)
            }
            Motion::WordFwd { big } => text::word_fwd(l, from, big, n),
            Motion::WordBack { big } => text::word_back(l, from, big, n),
            Motion::WordEnd { big } => text::word_end(l, from, big, n),
            Motion::WordEndBack { big } => text::word_end_back(l, from, big, n),
            Motion::Find { kind, c } => {
                self.last_find = Some((kind, c));
                text::find_char(l, from, kind, c, n, false)?
            }
            Motion::RepeatFind { reverse } => {
                let (kind, c) = self.last_find?;
                let kind = if reverse { kind.reversed() } else { kind };
                text::find_char(l, from, kind, c, n, true)?
            }
            Motion::SentenceFwd => text::sentence_fwd(l, from, n),
            Motion::SentenceBack => text::sentence_back(l, from, n),
            // Land on the text, not on a heading marker or bullet.
            Motion::ParaFwd => first_non_blank(l, text::para_fwd(l, from, n).line),
            Motion::ParaBack => first_non_blank(l, text::para_back(l, from, n).line),
            Motion::SectionFwd => first_non_blank(l, text::section_fwd(l, from, n).line),
            Motion::SectionBack => first_non_blank(l, text::section_back(l, from, n).line),
            Motion::FileStart => first_non_blank(l, stop_line(l, count.map_or(0, |c| c - 1))),
            Motion::FileEnd => first_non_blank(l, stop_line(l, count.map_or(last, |c| c - 1))),
            Motion::Percent => {
                let pct = count?.min(100);
                let line = (pct * l.lines.len()).div_ceil(100).saturating_sub(1);
                first_non_blank(l, stop_line(l, line))
            }
            Motion::WindowTop | Motion::WindowMiddle | Motion::WindowBottom => {
                let so = self.so();
                let bottom = (self.top + self.height as usize - 1).min(last);
                let line = match motion {
                    Motion::WindowTop => {
                        let lo = if self.top == 0 { 0 } else { self.top + so };
                        (self.top + n - 1).max(lo).min(bottom)
                    }
                    Motion::WindowBottom => {
                        let hi = if bottom == last {
                            last
                        } else {
                            bottom.saturating_sub(so)
                        };
                        bottom.saturating_sub(n - 1).min(hi).max(self.top)
                    }
                    _ => (self.top + bottom) / 2,
                };
                first_non_blank(l, stop_line(l, line))
            }
        };
        Some(pos)
    }

    fn do_scroll(&mut self, l: &DocLayout, scroll: Scroll, count: Option<usize>) -> Outcome {
        let n = count.unwrap_or(1).max(1);
        let h = self.height as usize;
        let last = l.last_line();
        // Top that puts the last line at the bottom of the window.
        let full = l.lines.len().saturating_sub(h);
        let from_top = self.top;
        match scroll {
            Scroll::LineDown => {
                self.top = (self.top + n).min(last);
                self.follow_cursor(l);
            }
            Scroll::LineUp => {
                self.top = self.top.saturating_sub(n);
                self.follow_cursor(l);
            }
            Scroll::HalfDown | Scroll::HalfUp => {
                let amount = count.unwrap_or((h / 2).max(1));
                let line = if scroll == Scroll::HalfDown {
                    if self.top < full {
                        self.top = (self.top + amount).min(full);
                    }
                    (self.cursor.line + amount).min(last)
                } else {
                    self.top = self.top.saturating_sub(amount);
                    self.cursor.line.saturating_sub(amount)
                };
                self.cursor = l.snap(line, self.want_col);
                self.follow_cursor(l);
            }
            Scroll::PageDown => {
                if self.top < full {
                    self.top = (self.top + h.saturating_sub(2).max(1) * n).min(full);
                    let (lo, _) = self.cursor_band(l);
                    self.cursor = l.snap(lo, self.want_col);
                } else {
                    self.cursor = l.snap(last, self.want_col);
                }
            }
            Scroll::PageUp => {
                if self.top > 0 {
                    self.top = self.top.saturating_sub(h.saturating_sub(2).max(1) * n);
                    let (_, hi) = self.cursor_band(l);
                    self.cursor = l.snap(hi, self.want_col);
                } else {
                    self.cursor = l.snap(0, self.want_col);
                }
            }
            Scroll::CursorCenter => self.top = self.cursor.line.saturating_sub(h / 2),
            Scroll::CursorTop => self.top = self.cursor.line.saturating_sub(self.so()),
            Scroll::CursorBottom => {
                self.top = (self.cursor.line + self.so() + 1).saturating_sub(h);
            }
        }
        self.top = self.top.min(last);
        let paging = matches!(
            scroll,
            Scroll::HalfDown | Scroll::HalfUp | Scroll::PageDown | Scroll::PageUp
        );
        if paging && self.top != from_top {
            Outcome::Animate { from_top }
        } else {
            Outcome::None
        }
    }

    fn yank(&mut self, l: &DocLayout, target: YankTarget, count: Option<usize>) -> Outcome {
        let n = count.unwrap_or(1).max(1);
        let range = match target {
            YankTarget::Selection => match self.mode {
                Mode::Visual { kind, anchor } => {
                    let r = select::visual_range(l, anchor, self.cursor, kind);
                    let start = anchor.min(self.cursor);
                    self.mode = Mode::Normal;
                    self.cursor = start;
                    self.want_col = start.col;
                    self.clamp_view(l);
                    r
                }
                _ => None,
            },
            YankTarget::Line => {
                let mut last = self.cursor.line;
                for _ in 1..n {
                    last = line_down(l, last);
                }
                select::line_range(l, self.cursor.line, last)
            }
            YankTarget::Object(obj) => select::object_range(l, l.text_pos(self.cursor), obj),
            YankTarget::Motion(motion) => {
                let saved_find = self.last_find;
                let target = self.motion_target(l, motion, count);
                if !matches!(motion, Motion::Find { .. }) {
                    self.last_find = saved_find;
                }
                let target = match target {
                    Some(t) => t,
                    None => return Outcome::None,
                };
                let from = self.cursor;
                if linewise(motion) {
                    select::line_range(l, from.line.min(target.line), from.line.max(target.line))
                } else {
                    let (a, b) = if target < from {
                        (target, from)
                    } else {
                        (from, target)
                    };
                    let ta = l.text_pos(a);
                    let mut tb = l.text_pos(b);
                    if !inclusive(motion) {
                        tb = select::before(l, tb);
                    }
                    if target < from {
                        self.cursor = target;
                        self.want_col = target.col;
                    }
                    (ta <= tb).then_some((ta, tb))
                }
            }
        };
        let text = range
            .map(|(a, b)| select::text(l, a, b))
            .unwrap_or_default();
        if text.is_empty() {
            Outcome::None
        } else {
            Outcome::Yank(text)
        }
    }

    fn select_object(&mut self, l: &DocLayout, obj: TextObject) -> Outcome {
        let Some((a, b)) = select::object_range(l, l.text_pos(self.cursor), obj) else {
            return Outcome::None;
        };
        let kind = match self.mode {
            Mode::Visual { kind, .. } => kind,
            _ => VisualKind::Char,
        };
        self.mode = Mode::Visual {
            kind,
            anchor: l.screen_pos(a),
        };
        self.cursor = l.screen_pos(b);
        self.want_col = self.cursor.col;
        self.clamp_view(l);
        Outcome::None
    }

    /// Move `n` matches forward or backward from the cursor.
    fn search_step(&mut self, l: &DocLayout, forward: bool, n: usize) -> Outcome {
        let Some(q) = self.search.query.clone() else {
            return Outcome::None;
        };
        if self.search.matches.is_empty() {
            return Outcome::Message(format!("Pattern not found: {}", q.text));
        }
        let mut from = l.text_pos(self.cursor);
        if !forward {
            // Inside a match, `N`/`#` go to the one before it, not to its start.
            if let Some(i) = self.search.current_at(from) {
                from.ch = self.search.matches[i].start;
            }
        }
        let mut wrapped = false;
        let mut target = None;
        for _ in 0..n.max(1) {
            let Some((i, w)) = self.search.find(from, forward) else {
                break;
            };
            wrapped |= w;
            let m = self.search.matches[i];
            from = TextPos {
                block: m.block,
                ch: m.start,
            };
            target = Some(from);
        }
        let Some(t) = target else {
            return Outcome::None;
        };
        self.highlight = true;
        self.goto_text(l, t, true);
        if wrapped {
            Outcome::Message(if forward {
                "search hit BOTTOM, continuing at TOP".into()
            } else {
                "search hit TOP, continuing at BOTTOM".into()
            })
        } else {
            Outcome::None
        }
    }

    /// A key while the search prompt is open.
    pub fn prompt_key(&mut self, l: &DocLayout, key: KeyEvent) -> Outcome {
        let Some(mut p) = self.search.prompt.take() else {
            self.mode = Mode::Normal;
            return Outcome::None;
        };
        match p.edit.key(key, &self.search.history) {
            Edit::Cancel => return self.cancel_prompt(p),
            Edit::Accept => return self.accept_prompt(l, p),
            Edit::Changed => self.incremental(l, &p),
            Edit::Unchanged => {}
        }
        self.search.prompt = Some(p);
        Outcome::None
    }

    /// Show the first match of the text typed so far.
    fn incremental(&mut self, l: &DocLayout, p: &Prompt) {
        self.cursor = p.origin;
        self.top = p.origin_top;
        self.want_col = p.origin_want;
        if p.edit.text.is_empty() {
            self.search.matches.clear();
            return;
        }
        let q = Query::new(&p.edit.text);
        self.search.matches = search(l, &q);
        self.highlight = true;
        if let Some((i, _)) = self.search.find(l.text_pos(p.origin), p.forward) {
            let m = self.search.matches[i];
            self.cursor = l.screen_pos(TextPos {
                block: m.block,
                ch: m.start,
            });
            self.clamp_view(l);
        }
    }

    fn cancel_prompt(&mut self, p: Prompt) -> Outcome {
        self.cursor = p.origin;
        self.top = p.origin_top;
        self.want_col = p.origin_want;
        self.search.query = p.saved.0;
        self.search.matches = p.saved.1;
        self.mode = Mode::Normal;
        Outcome::None
    }

    fn accept_prompt(&mut self, l: &DocLayout, p: Prompt) -> Outcome {
        let text = if p.edit.text.is_empty() {
            match self.search.history.last() {
                Some(h) => h.clone(),
                None => return self.cancel_prompt(p),
            }
        } else {
            p.edit.text.clone()
        };
        self.cursor = p.origin;
        self.top = p.origin_top;
        self.want_col = p.origin_want;
        self.mode = Mode::Normal;
        self.search.push_history(&text);
        self.search.set_query(l, Query::new(&text));
        self.search.forward = p.forward;
        self.search_step(l, p.forward, 1)
    }

    /// Start choosing a label: on typed characters (`C`, `V`), or on the
    /// visible items (`f`, given `Then::Select`).
    fn start_labels(&mut self, l: &DocLayout, then: Then) -> Outcome {
        let rows = self.height as usize;
        let (structural, labels, then) = match then {
            Then::Select(_) => {
                let (labels, items) = labels::item_labels(l, self.top, rows);
                (true, labels, Then::Select(items))
            }
            then => (false, Vec::new(), then),
        };
        if structural && labels.is_empty() {
            return Outcome::Message("No targets".into());
        }
        let prev = match self.mode {
            Mode::Label => Mode::Normal,
            mode => mode,
        };
        self.labels = Some(LabelSession {
            structural,
            pattern: String::new(),
            matches: Vec::new(),
            labels,
            prev,
            then,
        });
        self.mode = Mode::Label;
        Outcome::None
    }

    /// Leave label mode without moving.
    pub fn cancel_labels(&mut self) {
        if let Some(s) = self.labels.take() {
            self.mode = s.prev;
        }
    }

    /// A key while choosing a label.
    pub fn label_key(&mut self, l: &DocLayout, key: KeyEvent) -> Outcome {
        let Some(mut s) = self.labels.take() else {
            self.mode = Mode::Normal;
            return Outcome::None;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let jump = |me: &mut Self, s: &LabelSession, pos: Pos| {
            me.record_jump(l);
            me.cursor = pos;
            me.want_col = pos.col;
            me.mode = match &s.then {
                Then::Cursor => Mode::Cursor,
                // From a selection, `V` moves its end and keeps its start.
                Then::Visual => match s.prev {
                    Mode::Visual { kind, anchor } => Mode::Visual { kind, anchor },
                    _ => Mode::Visual {
                        kind: VisualKind::Char,
                        anchor: pos,
                    },
                },
                Then::Select(items) => {
                    let i = s.labels.iter().position(|t| t.pos == pos);
                    me.selection = i.and_then(|i| items.get(i)).copied();
                    me.mode = Mode::Normal;
                    me.clamp_view(l);
                    me.park(l);
                    return Outcome::App(Command::Activate);
                }
            };
            me.clamp_view(l);
            Outcome::None
        };
        match key.code {
            KeyCode::Esc => {}
            KeyCode::Char('c') if ctrl => {}
            KeyCode::Enter => {
                if let Some(first) = s.labels.first() {
                    return jump(self, &s, first.pos);
                }
            }
            KeyCode::Backspace if !s.structural && !s.pattern.is_empty() => {
                s.pattern.pop();
                self.refresh_labels(l, &mut s);
                self.labels = Some(s);
                return Outcome::None;
            }
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                if let Some(target) = s.labels.iter().find(|t| t.key == c) {
                    let pos = target.pos;
                    return jump(self, &s, pos);
                }
                if !s.structural {
                    s.pattern.push(c);
                    self.refresh_labels(l, &mut s);
                    if s.matches.is_empty() {
                        self.mode = s.prev;
                        return Outcome::Message(format!("Pattern not found: {}", s.pattern));
                    }
                    self.labels = Some(s);
                    return Outcome::None;
                }
            }
            _ => {
                self.labels = Some(s);
                return Outcome::None;
            }
        }
        self.mode = s.prev;
        Outcome::None
    }

    fn refresh_labels(&self, l: &DocLayout, s: &mut LabelSession) {
        if s.pattern.is_empty() {
            s.matches.clear();
            s.labels.clear();
            return;
        }
        let (matches, labels) =
            labels::pattern_labels(l, self.top, self.height as usize, self.cursor, &s.pattern);
        s.matches = matches;
        s.labels = labels;
    }
}

/// Motions that record a jump (vim's jump-motions).
fn is_jump(m: Motion) -> bool {
    matches!(
        m,
        Motion::FileStart
            | Motion::FileEnd
            | Motion::Percent
            | Motion::SentenceFwd
            | Motion::SentenceBack
            | Motion::ParaFwd
            | Motion::ParaBack
            | Motion::SectionFwd
            | Motion::SectionBack
            | Motion::WindowTop
            | Motion::WindowMiddle
            | Motion::WindowBottom
    )
}

/// Motions a yank covers whole lines for.
fn linewise(m: Motion) -> bool {
    matches!(
        m,
        Motion::Up
            | Motion::Down
            | Motion::FileStart
            | Motion::FileEnd
            | Motion::Percent
            | Motion::WindowTop
            | Motion::WindowMiddle
            | Motion::WindowBottom
            | Motion::SectionFwd
            | Motion::SectionBack
    )
}

/// Motions whose target char is part of a yank.
fn inclusive(m: Motion) -> bool {
    matches!(
        m,
        Motion::WordEnd { .. }
            | Motion::WordEndBack { .. }
            | Motion::Find { .. }
            | Motion::RepeatFind { .. }
            | Motion::LineEnd
    )
}

/// The next cursor stop below `line`: a figure is one stop.
fn line_down(l: &DocLayout, line: usize) -> usize {
    match l.figure_at(line) {
        Some((_, f)) => (f.first_line + f.rows as usize).min(l.last_line()),
        None => (line + 1).min(l.last_line()),
    }
}

/// The next cursor stop above `line`: the top row of a figure.
fn line_up(l: &DocLayout, line: usize) -> usize {
    if let Some((_, f)) = l.figure_at(line) {
        if line > f.first_line {
            return f.first_line;
        }
    }
    let above = line.saturating_sub(1);
    match l.figure_at(above) {
        Some((_, f)) => f.first_line,
        None => above,
    }
}

/// A valid stop for a jump to `line`: the top row of a figure.
fn stop_line(l: &DocLayout, line: usize) -> usize {
    let line = line.min(l.last_line());
    match l.figure_at(line) {
        Some((_, f)) => f.first_line,
        None => line,
    }
}

/// First non-blank cell of `line`.
/// The first character of text on `line`, past markers and bullets.
fn first_non_blank(l: &DocLayout, line: usize) -> Pos {
    let line = line.min(l.last_line());
    let cells = &l.lines[line].cells;
    let col = cells
        .iter()
        .find(|c| c.ch.is_some() && !c.c.is_whitespace())
        .or_else(|| cells.iter().find(|c| !c.c.is_whitespace()))
        .or(cells.first())
        .map_or(0, |c| c.col);
    Pos { line, col }
}

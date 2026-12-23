//! The outline: the document's headings in a sidebar left of the text. It
//! follows the reading, and takes the keys when a heading is to be chosen.

use std::collections::BTreeSet;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::{Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState},
    Frame,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::{binding, App};
use crate::{document::OutlineItem, keymap::Action};

/// Columns of the outline when the screen is wide enough.
const WIDTH: u16 = 36;
const NARROWEST: u16 = 22;
/// The text keeps at least this many columns beside it.
const MIN_TEXT: u16 = 40;

/// The outline's state while it is open.
#[derive(Debug, Clone, Default)]
pub struct Outline {
    /// It has the keys.
    pub focused: bool,
    /// The heading chosen while focused; the one being read otherwise.
    pub selected: usize,
    /// `Ctrl-w` typed, waiting for its window key.
    ctrl_w: bool,
    /// `z` typed, waiting for its fold key.
    z: bool,
    /// The first row on screen, counting the headings no fold hides.
    offset: usize,
    /// It was drawn without the text beside it.
    alone: bool,
    /// Where it was drawn last; empty when it was not.
    area: Rect,
}

/// Columns for the outline on a screen `total` wide; 0 when the text would
/// have too few.
fn width(total: u16) -> u16 {
    let w = WIDTH.min(total / 3).max(NARROWEST);
    if total.saturating_sub(w) < MIN_TEXT {
        0
    } else {
        w
    }
}

/// The heading after the last one under heading `i`.
fn end(items: &[OutlineItem], i: usize) -> usize {
    let after = items[i + 1..].iter();
    let under = after.take_while(|item| item.level > items[i].level);
    i + 1 + under.count()
}

/// The heading that heading `i` is under.
fn parent(items: &[OutlineItem], i: usize) -> Option<usize> {
    items[..i]
        .iter()
        .rposition(|item| item.level < items[i].level)
}

/// The headings no fold hides.
fn shown(items: &[OutlineItem], folds: &BTreeSet<usize>) -> Vec<usize> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < items.len() {
        rows.push(i);
        i = match folds.contains(&i) {
            true => end(items, i),
            false => i + 1,
        };
    }
    rows
}

/// The row of heading `i`, or of the fold it is in.
fn row_of(rows: &[usize], i: usize) -> usize {
    rows.partition_point(|&row| row <= i).saturating_sub(1)
}

/// The headings to fold for a list of the main ones. A title that all the
/// others are under stays open: alone it would say nothing.
fn all_folds(items: &[OutlineItem]) -> BTreeSet<usize> {
    let title = !items.is_empty() && end(items, 0) == items.len();
    (usize::from(title)..items.len())
        .filter(|&i| end(items, i) > i + 1)
        .collect()
}

/// The folds of `old` in `new`, the headings of the same file read again.
pub(super) fn moved_folds(
    old: &[OutlineItem],
    folds: &BTreeSet<usize>,
    new: &[OutlineItem],
) -> BTreeSet<usize> {
    let same = |a: &OutlineItem, b: &OutlineItem| a.level == b.level && a.title == b.title;
    folds
        .iter()
        .filter_map(|&i| {
            // The third "Methods" is the third one again.
            let item = old.get(i)?;
            let nth = old[..i].iter().filter(|other| same(other, item)).count();
            let mut alike = (0..new.len()).filter(|&j| same(&new[j], item));
            alike.nth(nth)
        })
        .collect()
}

impl App {
    pub(super) fn outline_focused(&self) -> bool {
        self.tab.outline_bar.as_ref().is_some_and(|o| o.focused)
    }

    /// `o`, `Space e`: open the outline, or go back to it; from inside it,
    /// close it.
    pub(super) fn toggle_outline(&mut self) {
        if self.outline_focused() {
            self.tab.outline_bar = None;
        } else {
            self.focus_outline();
        }
    }

    /// Open the outline, if it is not, and give it the keys.
    pub(super) fn focus_outline(&mut self) {
        if self.tab.outline.is_empty() {
            self.message = Some("No headings in this document".into());
            return;
        }
        let rows = shown(&self.tab.outline, &self.tab.outline_folds);
        let here = rows[row_of(&rows, self.heading_here())];
        let o = self.tab.outline_bar.get_or_insert_default();
        o.focused = true;
        o.selected = here;
        if let Some(s) = &mut self.tab.sidebar {
            s.focused = false;
        }
    }

    /// The heading of the section being read.
    fn heading_here(&self) -> usize {
        let l = &self.tab.layout;
        let element = match l.is_empty() {
            true => 0,
            false => {
                let t = l.text_pos(self.tab.reader.cursor);
                l.blocks.get(t.block).map_or(0, |b| b.element)
            }
        };
        self.tab
            .outline
            .iter()
            .rposition(|item| item.element_index <= element)
            .unwrap_or(0)
    }

    fn outline_move(&mut self, by: isize) {
        let rows = shown(&self.tab.outline, &self.tab.outline_folds);
        if let Some(o) = &mut self.tab.outline_bar {
            let row = row_of(&rows, o.selected).saturating_add_signed(by);
            o.selected = rows[row.min(rows.len() - 1)];
        }
    }

    /// Fold the chosen heading, or the one it is under when it has nothing
    /// to fold.
    fn outline_fold(&mut self) {
        let items = &self.tab.outline;
        let Some(o) = &mut self.tab.outline_bar else {
            return;
        };
        let i = o.selected;
        let open = end(items, i) > i + 1 && !self.tab.outline_folds.contains(&i);
        if let Some(i) = if open { Some(i) } else { parent(items, i) } {
            self.tab.outline_folds.insert(i);
            o.selected = i;
        }
    }

    fn outline_unfold(&mut self) {
        if let Some(o) = &self.tab.outline_bar {
            self.tab.outline_folds.remove(&o.selected);
        }
    }

    fn outline_fold_all(&mut self) {
        self.tab.outline_folds = all_folds(&self.tab.outline);
        self.outline_move(0);
    }

    /// The key after `z`, the same as in the text.
    fn outline_z(&mut self, key: KeyCode) {
        match key {
            KeyCode::Char('c') => self.outline_fold(),
            KeyCode::Char('o') => self.outline_unfold(),
            KeyCode::Char('a') => {
                let o = self.tab.outline_bar.as_ref();
                match o.is_some_and(|o| self.tab.outline_folds.contains(&o.selected)) {
                    true => self.outline_unfold(),
                    false => self.outline_fold(),
                }
            }
            KeyCode::Char('M') => self.outline_fold_all(),
            KeyCode::Char('R') => self.tab.outline_folds.clear(),
            _ => {}
        }
    }

    fn leave_outline(&mut self) {
        if let Some(o) = &mut self.tab.outline_bar {
            o.focused = false;
        }
    }

    /// A key while the outline has the keys; false when it is for the rest
    /// of wodu (the `Space` menu, the command line, a search, tabs).
    pub(super) fn outline_key(&mut self, key: KeyEvent) -> bool {
        let Some(o) = &mut self.tab.outline_bar else {
            return false;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if std::mem::take(&mut o.ctrl_w) {
            match key.code {
                KeyCode::Char('c' | 'q' | 'o') => self.tab.outline_bar = None,
                KeyCode::Char('w' | 'l' | 'p') => o.focused = false,
                _ => {}
            }
            return true;
        }
        if std::mem::take(&mut o.z) {
            self.outline_z(key.code);
            return true;
        }
        match key.code {
            KeyCode::Enter => {
                let chosen = o.selected;
                self.goto_outline(chosen);
            }
            // The text goes there, and the keys stay: for looking through.
            // What is folded under it opens.
            KeyCode::Char('l') | KeyCode::Right if !ctrl => {
                let chosen = o.selected;
                // Alone in a narrow window, it would hide what it shows.
                if o.alone {
                    self.leave_outline();
                }
                self.outline_unfold();
                self.show_heading(chosen);
            }
            KeyCode::Esc => o.focused = false,
            KeyCode::Char('w') if ctrl => o.ctrl_w = true,
            KeyCode::Char('l') if ctrl => o.focused = false,
            KeyCode::Char('h') if ctrl => {}
            // `h`, `l`, `M` and `R` as in the outline of Zotero Vim Plus.
            KeyCode::Char('h') if self.vim => self.outline_fold(),
            KeyCode::Left => self.outline_fold(),
            KeyCode::Char('M') if self.vim => self.outline_fold_all(),
            KeyCode::Char('R') if self.vim => self.tab.outline_folds.clear(),
            KeyCode::Char('z') if self.vim && !ctrl => o.z = true,
            KeyCode::Char('?') if self.vim => self.show_help = true,
            KeyCode::Char('q') => self.tab.outline_bar = None,
            KeyCode::Char(' ' | ':' | '/') if self.vim && !ctrl => {
                o.focused = false;
                return false;
            }
            KeyCode::Char('J' | 'K') if self.vim => return false,
            _ => match self.keymap.get_action(&binding(key)) {
                Some(Action::ScrollUp) => self.outline_move(-1),
                Some(Action::ScrollDown) => self.outline_move(1),
                Some(Action::HalfPageUp) => self.outline_move(-5),
                Some(Action::HalfPageDown) => self.outline_move(5),
                Some(Action::PageUp) => self.outline_move(-10),
                Some(Action::PageDown) => self.outline_move(10),
                Some(Action::GotoStart) => self.outline_move(isize::MIN),
                Some(Action::GotoEnd) => self.outline_move(isize::MAX),
                Some(Action::ToggleOutline | Action::Quit) => self.tab.outline_bar = None,
                Some(Action::Escape) => self.leave_outline(),
                Some(Action::ToggleHelp) => self.show_help = true,
                _ => {}
            },
        }
        true
    }

    /// Go to heading `index`, and back to the text.
    fn goto_outline(&mut self, index: usize) {
        self.leave_outline();
        self.show_heading(index);
    }

    /// Move the text to heading `index`.
    fn show_heading(&mut self, index: usize) {
        let Some(element) = self.tab.outline.get(index).map(|i| i.element_index) else {
            return;
        };
        // Open the folds that hide the heading first.
        let hiding = crate::reader::fold::containing(&self.tab.layout, element);
        if !hiding.is_empty() {
            for i in hiding {
                let section = self.tab.layout.sections[i].element;
                self.tab.reader.folds.remove(&section);
            }
            self.tab.reader.refold = true;
            self.sync_layout();
        }
        if let Some(&line) = self.tab.layout.element_first_line.get(element) {
            self.tab.reader.selection = None;
            self.tab.reader.goto_heading(&self.tab.layout, line);
        }
    }

    /// Whether (`x`, `y`) is over the outline.
    pub(super) fn over_outline(&self, x: u16, y: u16) -> bool {
        let o = self.tab.outline_bar.as_ref();
        o.is_some_and(|o| o.area.contains(Position { x, y }))
    }

    /// A click on the outline goes to the heading under it.
    pub(super) fn outline_click(&mut self, y: u16) {
        let Some(o) = &self.tab.outline_bar else {
            return;
        };
        // Inside the border.
        let inside = y > o.area.y && y + 1 < o.area.bottom();
        let row = o.offset + usize::from(y.saturating_sub(o.area.y + 1));
        let rows = shown(&self.tab.outline, &self.tab.outline_folds);
        if let Some(&index) = rows.get(row).filter(|_| inside) {
            self.goto_outline(index);
        }
    }

    /// The wheel over the outline moves through it.
    pub(super) fn outline_wheel(&mut self, by: isize) {
        if !self.outline_focused() {
            self.focus_outline();
        }
        self.outline_move(by);
    }

    /// Divide `area` between the outline and the rest; the rest is empty
    /// when the outline needs all of a narrow window.
    pub(super) fn outline_split(&self, area: Rect) -> (Rect, Rect) {
        let none = Rect { width: 0, ..area };
        let Some(o) = &self.tab.outline_bar else {
            return (none, area);
        };
        match width(area.width) {
            // No room for both: the outline while it is used, else the text.
            0 if o.focused => (area, none),
            0 => (none, area),
            w => (
                Rect { width: w, ..area },
                // A column of air before the text.
                Rect {
                    x: area.x + w + 1,
                    width: area.width - w - 1,
                    ..area
                },
            ),
        }
    }

    pub(super) fn draw_outline(&mut self, f: &mut Frame, area: Rect, alone: bool) {
        let headings = shown(&self.tab.outline, &self.tab.outline_folds);
        let Some(&here) = headings.get(row_of(&headings, self.heading_here())) else {
            return;
        };
        let background = self.background;
        let Some(o) = &mut self.tab.outline_bar else {
            return;
        };
        o.area = area;
        o.alone = alone;
        if area.width == 0 || area.height < 3 {
            return;
        }
        if !o.focused {
            o.selected = here;
        }
        let border = match o.focused {
            true => crate::theme::accent(),
            false => crate::theme::faint(),
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(border)
            .title(Span::styled(" Outline ", crate::theme::title(o.focused)));
        let inner = block.inner(area);
        let rows = inner.height as usize;
        let selected = row_of(&headings, o.selected);
        // Folding may leave less than fills the screen.
        let offset = o.offset.min(headings.len().saturating_sub(rows));
        o.offset = if selected < offset {
            selected
        } else {
            offset.max((selected + 1).saturating_sub(rows))
        };
        let top = self.tab.outline.iter().map(|i| i.level).min().unwrap_or(1);
        let items: Vec<ListItem> = headings
            .iter()
            .skip(o.offset)
            .take(rows)
            .map(|&i| {
                let item = &self.tab.outline[i];
                let indent = "  ".repeat(usize::from(item.level - top).min(6));
                // How many headings a fold hides.
                let hidden = match self.tab.outline_folds.contains(&i) {
                    true => format!(" +{}", end(&self.tab.outline, i) - i - 1),
                    false => String::new(),
                };
                let taken = indent.width() + hidden.width();
                let room = (inner.width as usize).saturating_sub(taken);
                let style = match i == here {
                    true => Style::default().add_modifier(Modifier::BOLD),
                    false => Style::default(),
                };
                ListItem::new(Line::from(vec![
                    Span::raw(indent),
                    Span::styled(cut(&item.title, room), style),
                    Span::styled(hidden, crate::theme::muted()),
                ]))
            })
            .collect();
        let list = List::new(items)
            .block(block)
            .highlight_style(background.selection(o.focused));
        let mut state = ListState::default().with_selected(Some(selected - o.offset));
        f.render_stateful_widget(list, area, &mut state);
    }
}

/// `text` on one line of `room` columns, with `…` when it is longer.
fn cut(text: &str, room: usize) -> String {
    cut_end(&text.split_whitespace().collect::<Vec<_>>().join(" "), room)
}

/// `text` in `room` columns, with `…` when it is longer.
pub(super) fn cut_end(text: &str, room: usize) -> String {
    if text.width() <= room {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 1;
    for c in text.chars() {
        used += c.width().unwrap_or(0);
        if used > room {
            break;
        }
        out.push(c);
    }
    out + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_for_outline_and_text() {
        assert_eq!(width(200), 36);
        assert_eq!(width(90), 30);
        assert_eq!(width(62), 22);
        assert_eq!(width(61), 0);
        assert_eq!(width(0), 0);
    }

    fn items(levels: &[u8]) -> Vec<OutlineItem> {
        let titled = |(i, &level): (usize, &u8)| OutlineItem {
            title: format!("{}", i % 3),
            level,
            element_index: i,
        };
        levels.iter().enumerate().map(titled).collect()
    }

    #[test]
    fn folds_hide_what_is_under_a_heading() {
        let o = items(&[1, 2, 3, 2, 1, 1, 2]);
        assert_eq!(shown(&o, &[0].into()), [0, 4, 5, 6]);
        assert_eq!(shown(&o, &[1, 5].into()), [0, 1, 3, 4, 5]);
        assert_eq!(all_folds(&o), [0, 1, 5].into());
        assert_eq!((parent(&o, 3), parent(&o, 4)), (Some(0), None));
        // Heading 2 is in the fold on row 0.
        assert_eq!(row_of(&[0, 4, 5, 6], 2), 0);
        assert_eq!(row_of(&[0, 4, 5, 6], 5), 2);
        // A title over everything stays open.
        assert_eq!(all_folds(&items(&[1, 2, 3, 2])), [1].into());
        assert!(all_folds(&items(&[1, 1])).is_empty() && all_folds(&[]).is_empty());
    }

    #[test]
    fn folds_follow_their_headings_when_the_file_changes() {
        let old = items(&[1, 1, 1, 1, 1]);
        // "0" and "1" come twice; the first "0" is gone.
        let new = &old[1..];
        let folds = |f: &[usize]| f.iter().copied().collect::<BTreeSet<_>>();
        assert_eq!(
            moved_folds(&old, &folds(&[1, 2, 4]), new),
            folds(&[0, 1, 3])
        );
        assert_eq!(moved_folds(&old, &folds(&[3]), new), folds(&[]));
    }

    #[test]
    fn long_titles_are_cut() {
        assert_eq!(cut("Methods", 10), "Methods");
        assert_eq!(cut("Methods and data", 8), "Methods…");
        assert_eq!(cut("方法与材料", 6), "方法…");
        assert_eq!(cut("a\nb", 10), "a b");
    }
}

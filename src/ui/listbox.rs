//! The list along the bottom of the screen that typing filters: its keys,
//! scrolling and drawing. The pickers and the file finder both use it.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
    Frame,
};
use unicode_width::UnicodeWidthStr;

use crate::theme::Background;

/// Letters that pick a row in list mode, top row first: none of the keys
/// list mode uses (`j k g G q i a /`).
const LIST_LABELS: &str = "sdfhlwertyuopzxcvbnm";

#[derive(Debug)]
pub struct ListBox {
    /// False once Esc stops typing: then `j`/`k` move and `q` closes.
    pub typing: bool,
    /// `g` typed in normal mode, waiting for a second `g`.
    pending_g: bool,
    pub query: String,
    /// The selected row, among those shown.
    pub selected: usize,
    state: ListState,
    /// List rows when last drawn, for page moves.
    rows: usize,
}

/// What a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListAct {
    /// Nothing the caller has to act on.
    Nothing,
    /// The query changed: filter again.
    Typed,
    /// The selection may have moved.
    Moved,
    Accept,
    Close,
}

/// What [`ListBox::draw`] shows besides the rows.
pub struct Frames<'a> {
    pub title: String,
    /// Rows wanted; the screen may give fewer.
    pub rows: usize,
    /// Shown instead of an empty list.
    pub empty: &'a str,
    /// Dim lines under the list, if any.
    pub foot: Option<&'a str>,
    pub background: Background,
}

impl Default for ListBox {
    fn default() -> Self {
        ListBox {
            typing: true,
            pending_g: false,
            query: String::new(),
            selected: 0,
            state: ListState::default(),
            rows: 1,
        }
    }
}

impl ListBox {
    /// Select row `at` of a list of `len` rows drawn afresh.
    pub fn reset(&mut self, at: usize, len: usize) {
        self.selected = at;
        self.state = ListState::default();
        self.state.select((len > 0).then_some(at));
    }

    /// Select row `at`, keeping the rows on screen where they are.
    pub fn select(&mut self, at: usize, len: usize) {
        self.selected = at.min(len.saturating_sub(1));
        self.state.select((len > 0).then_some(self.selected));
    }

    /// Move the selection; single steps wrap around.
    pub fn step(&mut self, by: isize, len: usize) {
        let n = len as isize;
        if n == 0 {
            return;
        }
        let i = self.selected as isize + by;
        self.selected = if by.abs() == 1 {
            i.rem_euclid(n)
        } else {
            i.clamp(0, n - 1)
        } as usize;
        self.state.select(Some(self.selected));
    }

    /// A key, with `len` rows in the list.
    pub fn key(&mut self, key: KeyEvent, len: usize) -> ListAct {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let page = self.rows.max(1) as isize;
        let half = (page / 2).max(1);
        let all = len as isize;
        let g = std::mem::take(&mut self.pending_g);
        // Keys that mean the same whether typing or not.
        match key.code {
            KeyCode::Char('c') if ctrl => return ListAct::Close,
            KeyCode::Enter => return ListAct::Accept,
            KeyCode::Up | KeyCode::BackTab => self.step(-1, len),
            KeyCode::Down | KeyCode::Tab => self.step(1, len),
            KeyCode::Char('p' | 'k') if ctrl => self.step(-1, len),
            KeyCode::Char('n' | 'j') if ctrl => self.step(1, len),
            KeyCode::Char('u') if ctrl => self.step(-half, len),
            KeyCode::Char('d') if ctrl => self.step(half, len),
            KeyCode::PageUp => self.step(-page, len),
            KeyCode::PageDown => self.step(page, len),
            // Esc stops typing; with nothing to move through, it closes.
            KeyCode::Esc if self.typing && len > 0 => self.typing = false,
            KeyCode::Esc => return ListAct::Close,
            _ if self.typing => {
                return match key.code {
                    KeyCode::Backspace if self.query.pop().is_some() => ListAct::Typed,
                    KeyCode::Backspace => ListAct::Moved,
                    KeyCode::Char('w') if ctrl => {
                        delete_word(&mut self.query);
                        ListAct::Typed
                    }
                    KeyCode::Char(c) if !ctrl && !alt => {
                        self.query.push(c);
                        ListAct::Typed
                    }
                    _ => ListAct::Nothing,
                }
            }
            KeyCode::Char(c) if !ctrl && !alt => match c {
                'j' => self.step(1, len),
                'k' => self.step(-1, len),
                'G' => self.step(all, len),
                'g' if g => self.step(-all, len),
                'g' => self.pending_g = true,
                'q' => return ListAct::Close,
                'i' | 'a' | 'I' | 'A' | '/' => self.typing = true,
                c => match row_for_label(self.state.offset(), self.rows, c) {
                    Some(i) if i < len => {
                        self.select(i, len);
                        return ListAct::Accept;
                    }
                    _ => return ListAct::Nothing,
                },
            },
            _ => return ListAct::Nothing,
        }
        ListAct::Moved
    }

    /// Along the bottom of `area`: title, prompt, and the rows `line(row,
    /// width)` makes of a list of `len`.
    pub fn draw(
        &mut self,
        f: &mut Frame,
        area: Rect,
        len: usize,
        frames: Frames,
        mut line: impl FnMut(usize, usize) -> Line<'static>,
    ) {
        if area.height < 3 {
            return;
        }
        let foot = frames.foot.map_or(0, |text| text.lines().count() as u16);
        let foot = foot.min(area.height.saturating_sub(5));
        let most = ((area.height as usize) * 2 / 5)
            .max(3)
            .min((area.height - 2 - foot) as usize);
        let rows = frames.rows.clamp(1, most);
        self.rows = rows;
        let height = rows as u16 + 2 + foot;
        let rect = Rect {
            y: area.bottom() - height,
            height,
            ..area
        };
        super::draw::clear(f, rect);
        let block = Block::default()
            .borders(Borders::TOP)
            .border_style(crate::theme::accent())
            .title(format!(" {} ", frames.title));
        let inner = block.inner(rect);
        f.render_widget(block, rect);

        let prompt = Rect { height: 1, ..inner };
        let cyan = crate::theme::accent();
        let dim = crate::theme::muted();
        let (mark, hint) = if self.typing {
            ("> ", "")
        } else {
            ("  ", "   j/k move · letter or Enter go · / type · Esc back")
        };
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(mark, cyan),
                Span::raw(self.query.clone()),
                Span::styled(hint, dim),
            ])),
            prompt,
        );
        if self.typing {
            let col = 2 + self.query.width() as u16;
            f.set_cursor_position((prompt.x + col.min(prompt.width.saturating_sub(1)), prompt.y));
        }

        let list_area = Rect {
            y: inner.y + 1,
            height: rows as u16,
            ..inner
        };
        if let Some(text) = frames.foot.filter(|_| foot > 0) {
            let at = Rect {
                y: list_area.bottom(),
                height: foot,
                ..inner
            };
            f.render_widget(Paragraph::new(text).style(dim), at);
        }
        if len == 0 {
            f.render_widget(Paragraph::new(Span::styled(frames.empty, dim)), list_area);
            return;
        }
        let width = (list_area.width as usize).saturating_sub(4);
        // Only the rows on screen are made: the list may be very long.
        let first = scrolled(self.state.offset(), self.selected, rows);
        *self.state.offset_mut() = first;
        let lines: Vec<ListItem> = (first..len.min(first + rows))
            .map(|row| {
                let mut line = line(row, width);
                if !self.typing {
                    // Rows on screen get a letter that picks them.
                    let label = LIST_LABELS
                        .chars()
                        .nth(row - first)
                        .map_or("  ".to_string(), |c| format!("{c} "));
                    line.spans
                        .insert(0, Span::styled(label, Style::default().fg(Color::Magenta)));
                }
                ListItem::new(line)
            })
            .collect();
        let list = List::new(lines)
            .highlight_style(frames.background.picker_selection())
            .highlight_symbol("▸ ");
        let mut shown = ListState::default().with_selected(Some(self.selected - first));
        f.render_stateful_widget(list, list_area, &mut shown);
    }
}

/// The first row on screen so that `selected` shows in `rows` rows, moving
/// from `offset` as little as possible.
pub(super) fn scrolled(offset: usize, selected: usize, rows: usize) -> usize {
    if selected < offset {
        selected
    } else if rows > 0 && selected >= offset + rows {
        selected + 1 - rows
    } else {
        offset
    }
}

/// The row a label letter picks, with `first` the first row on screen and
/// `rows` the rows shown.
fn row_for_label(first: usize, rows: usize, c: char) -> Option<usize> {
    let i = LIST_LABELS.chars().position(|l| l == c)?;
    (i < rows).then_some(first + i)
}

/// `Ctrl-w`: drop the last word and the space after it.
pub(super) fn delete_word(s: &mut String) {
    let kept = s.trim_end().len();
    let start = s[..kept]
        .char_indices()
        .rfind(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    s.truncate(start);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_labels_skip_navigation_keys_and_pick_rows() {
        for c in ['j', 'k', 'g', 'G', 'q', 'i', 'a', '/'] {
            assert!(!LIST_LABELS.contains(c), "{c}");
        }
        assert_eq!(row_for_label(0, 10, 's'), Some(0));
        assert_eq!(row_for_label(5, 10, 'd'), Some(6));
        // A letter past the rows on screen picks nothing.
        assert_eq!(row_for_label(0, 2, 'h'), None);
        assert_eq!(row_for_label(0, 10, 'j'), None);
        // The list scrolls to the selection before labelling.
        assert_eq!(scrolled(0, 30, 10), 21);
        assert_eq!(scrolled(25, 3, 10), 3);
        assert_eq!(scrolled(5, 8, 10), 5);
    }

    #[test]
    fn ctrl_w_drops_a_word_after_any_space() {
        for (from, to) in [
            ("large igneous", "large "),
            ("large igneous  ", "large "),
            ("java", ""),
            ("large\u{a0}igneous", "large\u{a0}"),
            ("板块\u{3000}重建", "板块\u{3000}"),
            ("", ""),
        ] {
            let mut s = from.to_string();
            delete_word(&mut s);
            assert_eq!(s, to, "{from:?}");
        }
    }

    #[test]
    fn single_steps_wrap_and_pages_stop() {
        let mut l = ListBox::default();
        for (by, at) in [(-1, 2), (1, 0), (10, 2), (-10, 0)] {
            l.step(by, 3);
            assert_eq!(l.selected, at);
        }
    }
}

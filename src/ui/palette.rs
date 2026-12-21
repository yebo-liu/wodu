//! The list above the `:` line: every command, by what it does. Typing
//! looks for words in it; a line that is a command by itself comes first.

use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
    Frame,
};
use unicode_width::UnicodeWidthStr;

use super::listbox::scrolled;
use super::picker::{find, fold, label_spans, matched, words};
use super::App;
use crate::vim::commands::{self, Does, Entry};
use crate::vim::{ex, KeyMode};

/// Commands run lately that come first while nothing is typed.
const RECENT: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    /// What is typed, which is a command.
    Typed,
    /// By index into the entries.
    Entry(usize),
}

#[derive(Debug)]
pub struct Palette {
    entries: Vec<Entry>,
    /// The label, then everything else that finds it, folded.
    hay: Vec<(Vec<char>, Vec<char>)>,
    rows: Vec<Row>,
    selected: usize,
    offset: usize,
    /// Rows on screen when last drawn.
    page: usize,
}

/// What Enter does.
#[derive(Debug, PartialEq, Eq)]
pub enum Choice {
    /// Run the line as it was typed.
    Typed,
    Run(String, Does),
}

impl Palette {
    /// `recent`: what the commands run lately do, the last one first.
    pub fn new(mode: KeyMode, recent: &[String]) -> Self {
        let mut entries = commands::all(mode);
        let age = |e: &Entry| recent.iter().position(|r| *r == e.what);
        entries.sort_by_key(|e| age(e).unwrap_or(usize::MAX));
        let hay = |e: &Entry| {
            let more = format!("{} {}", e.keys, e.also);
            (fold(&e.what).collect(), fold(&more).collect())
        };
        let mut palette = Palette {
            hay: entries.iter().map(hay).collect(),
            entries,
            rows: Vec::new(),
            selected: 0,
            offset: 0,
            page: 1,
        };
        palette.filter("");
        palette
    }

    /// List what `text` finds, the best first.
    pub fn filter(&mut self, text: &str) {
        let words = words(text);
        let mut found: Vec<(u8, usize)> = (0..self.entries.len())
            .filter_map(|i| Some((self.rank(i, &words)?, i)))
            .collect();
        found.sort();
        self.rows = found.into_iter().map(|(_, i)| Row::Entry(i)).collect();
        if ex::parse(text).is_ok() {
            self.rows.insert(0, Row::Typed);
        }
        self.selected = 0;
        self.offset = 0;
    }

    /// How well entry `i` fits: 0 is best, `None` not at all.
    fn rank(&self, i: usize, words: &[Vec<char>]) -> Option<u8> {
        let (label, more) = &self.hay[i];
        let starts = |w: &Vec<char>| {
            let begins = |j: usize| j == 0 || !label[j - 1].is_alphanumeric();
            (0..label.len()).any(|j| begins(j) && label[j..].starts_with(w))
        };
        let in_label = |w: &Vec<char>| find(label, w).is_some();
        if words.iter().all(starts) {
            Some(0)
        } else if words.iter().all(in_label) {
            Some(1)
        } else {
            let anywhere = |w: &Vec<char>| in_label(w) || find(more, w).is_some();
            words.iter().all(anywhere).then_some(2)
        }
    }

    /// Move the selection; one step goes round.
    pub fn step(&mut self, by: isize) {
        let n = self.rows.len() as isize;
        if n == 0 {
            return;
        }
        let to = self.selected as isize + by;
        let to = match by.abs() {
            1 => to.rem_euclid(n),
            _ => to.clamp(0, n - 1),
        };
        self.selected = to as usize;
    }

    pub fn page(&self) -> isize {
        self.page as isize
    }

    pub fn at_top(&self) -> bool {
        self.selected == 0
    }

    pub fn choice(&self) -> Choice {
        match self.rows.get(self.selected) {
            Some(&Row::Entry(i)) => {
                let e = &self.entries[i];
                Choice::Run(e.what.clone(), e.does.clone())
            }
            _ => Choice::Typed,
        }
    }

    fn line(&self, row: Row, text: &str, width: usize, keys: bool) -> Line<'static> {
        let dim = Style::default().fg(Color::DarkGray);
        let Row::Entry(i) = row else {
            let typed = Span::raw(format!(":{}", text.trim()));
            return Line::from(vec![typed, Span::styled("  as typed", dim)]);
        };
        let e = &self.entries[i];
        let mut spans = label_spans(&e.what, &matched(&e.what, &words(text)));
        // A preset without these keys can still run the command.
        if keys || matches!(e.does, Does::Line(_)) {
            let used = e.what.width() + e.keys.width();
            spans.push(Span::raw(" ".repeat(width.saturating_sub(used).max(2))));
            spans.push(Span::styled(e.keys.clone(), dim));
        }
        Line::from(spans)
    }
}

impl App {
    /// The list, at the bottom of `area`.
    pub(super) fn draw_palette(&mut self, f: &mut Frame, area: Rect) {
        let keys = self.vim;
        let Some(c) = &mut self.cmdline else {
            return;
        };
        if area.height < 4 {
            return;
        }
        let p = &mut c.palette;
        let most = (area.height as usize * 2 / 5).max(3);
        let most = most.min(area.height as usize - 1);
        let rows = p.rows.len().clamp(1, most);
        p.page = rows;
        let height = rows as u16 + 1;
        let rect = Rect {
            y: area.bottom() - height,
            height,
            ..area
        };
        super::draw::clear(f, rect);
        let dim = Style::default().fg(Color::DarkGray);
        let block = Block::default()
            .borders(Borders::TOP)
            .border_style(Style::default().fg(Color::Cyan))
            .title(" Commands: type what you want to do ");
        let inner = block.inner(rect);
        f.render_widget(block, rect);
        if p.rows.is_empty() {
            let none = Paragraph::new(Span::styled("  No such command", dim));
            return f.render_widget(none, inner);
        }
        p.offset = scrolled(p.offset, p.selected, rows);
        // Two columns are the mark's.
        let width = (inner.width as usize).saturating_sub(3).min(90);
        let shown = p.rows.iter().skip(p.offset).take(rows);
        let items: Vec<ListItem> = shown
            .map(|&row| ListItem::new(p.line(row, &c.edit.text, width, keys)))
            .collect();
        let list = List::new(items)
            .highlight_style(self.background.picker_selection())
            .highlight_symbol("▸ ");
        let mut state = ListState::default().with_selected(Some(p.selected - p.offset));
        f.render_stateful_widget(list, inner, &mut state);
    }

    /// Run the command chosen in the list; true means quit.
    pub(super) fn run_chosen(&mut self, what: String, does: Does) -> bool {
        self.recent_commands.retain(|r| *r != what);
        self.recent_commands.insert(0, what);
        self.recent_commands.truncate(RECENT);
        match does {
            Does::Line(line) if line.ends_with([' ', '=']) => {
                self.open_cmdline(line);
                false
            }
            Does::Line(line) => self.run_ex(line),
            Does::Keys(keys) => keys.into_iter().any(|key| self.vim_key(key)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(p: &mut Palette, text: &str) -> String {
        p.filter(text);
        match p.choice() {
            Choice::Run(what, _) => what,
            Choice::Typed => format!(":{text}"),
        }
    }

    #[test]
    fn words_find_commands() {
        let mut p = Palette::new(KeyMode::Normal, &[]);
        assert_eq!(first(&mut p, "dark"), "Reading: Light or dark theme");
        assert_eq!(first(&mut p, "toggle pic"), "Switch: Pictures");
        assert_eq!(first(&mut p, "bookm"), "Set a mark (then its letter)");
        assert_eq!(first(&mut p, "next com"), "Next comment");
        assert_eq!(first(&mut p, "]f"), "Next figure");
        assert_eq!(first(&mut p, "zzz"), ":zzz");
    }

    #[test]
    fn a_whole_command_is_run_as_typed() {
        let mut p = Palette::new(KeyMode::Normal, &[]);
        for text in ["q", "42", "set tw=80", "w notes.md"] {
            assert_eq!(first(&mut p, text), format!(":{text}"));
        }
    }

    #[test]
    fn what_was_run_lately_comes_first() {
        let recent = ["Copy: Whole document".to_string()];
        let mut p = Palette::new(KeyMode::Normal, &recent);
        assert_eq!(first(&mut p, ""), recent[0]);
        p.step(-1);
        assert!(!p.at_top());
        p.step(1);
        assert!(p.at_top());
    }
}

//! The list above the `:` line: every command, by what it does. Typing
//! looks for words in it; a line that is a command by itself comes first.

use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
    Frame,
};
use unicode_width::UnicodeWidthStr;

use super::listbox::scrolled;
use super::picker::{find, fold, label_spans, matched, words};
use super::App;
use crate::vim::commands::{self, Does, Entry, THEN_A_LETTER};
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
    /// On the `?` page: keys are looked for as well, and a line for `:` is
    /// not typed there.
    help: bool,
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
        Self::of(commands::all(mode), recent, false)
    }

    /// For the `?` page: with the keys that work elsewhere.
    pub fn for_help(mode: KeyMode) -> Self {
        let mut entries = commands::all(mode);
        entries.extend(commands::elsewhere(mode));
        Self::of(entries, &[], true)
    }

    fn of(mut entries: Vec<Entry>, recent: &[String], help: bool) -> Self {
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
            help,
        };
        palette.filter("");
        palette
    }

    /// List what `text` finds, the best first.
    pub fn filter(&mut self, text: &str) {
        // `/` starts a search elsewhere: here it may be typed from habit.
        let text = match text.strip_prefix('/') {
            Some(rest) if self.help && !rest.is_empty() => rest,
            _ => text,
        };
        let words = words(text);
        let mut found: Vec<(u8, usize)> = (0..self.entries.len())
            .filter_map(|i| {
                let by_words = self.rank(i, &words);
                let by_keys = self.help.then(|| key_rank(&self.entries[i], text));
                let ranks = [by_words, by_keys.flatten()];
                Some((ranks.into_iter().flatten().min()?, i))
            })
            .collect();
        found.sort();
        self.rows = found.into_iter().map(|(_, i)| Row::Entry(i)).collect();
        if !self.help && ex::parse(text).is_ok() {
            self.rows.insert(0, Row::Typed);
        }
        self.selected = 0;
        self.offset = 0;
    }

    /// How well the words fit entry `i`: 1 is best, `None` not at all.
    fn rank(&self, i: usize, words: &[Vec<char>]) -> Option<u8> {
        let (label, more) = &self.hay[i];
        let begins = |j: usize| j == 0 || !label[j - 1].is_alphanumeric();
        let at_start = |w: &Vec<char>, ends: fn(&[char]) -> bool| {
            (0..label.len()).any(|j| {
                let after = label[j..].strip_prefix(w.as_slice());
                begins(j) && after.is_some_and(ends)
            })
        };
        // `fold` is `folds` too, and rather that than `folder`.
        let whole = |w: &Vec<char>| {
            at_start(w, |after| {
                let after = after.strip_prefix(&['s']).unwrap_or(after);
                !after.first().is_some_and(|c| c.is_alphanumeric())
            })
        };
        let starts = |w: &Vec<char>| at_start(w, |_| true);
        let in_label = |w: &Vec<char>| find(label, w).is_some();
        if words.iter().all(whole) {
            Some(1)
        } else if words.iter().all(starts) {
            Some(2)
        } else if words.iter().all(in_label) {
            Some(4)
        } else {
            let anywhere = |w: &Vec<char>| in_label(w) || find(more, w).is_some();
            words.iter().all(anywhere).then_some(5)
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

    /// What is selected; `None` when nothing was found.
    pub fn choice(&self) -> Option<Choice> {
        Some(match *self.rows.get(self.selected)? {
            Row::Entry(i) => {
                let e = &self.entries[i];
                Choice::Run(e.what.clone(), e.does.clone())
            }
            Row::Typed => Choice::Typed,
        })
    }

    /// The rows that `text` found, in `area`.
    pub fn draw(&mut self, f: &mut Frame, area: Rect, text: &str, keys: bool, selection: Style) {
        let rows = area.height as usize;
        self.page = rows.max(1);
        if self.rows.is_empty() {
            let none = match self.help {
                true => "  No key or command does that",
                false => "  No such command",
            };
            let none = Paragraph::new(Span::styled(none, crate::theme::muted()));
            return f.render_widget(none, area);
        }
        self.offset = scrolled(self.offset, self.selected, self.page);
        // Two columns are the mark's.
        let width = (area.width as usize).saturating_sub(3).min(90);
        let shown = self.rows.iter().skip(self.offset).take(rows);
        let items: Vec<ListItem> = shown
            .map(|&row| ListItem::new(self.line(row, text, width, keys)))
            .collect();
        let list = List::new(items)
            .highlight_style(selection)
            .highlight_symbol("▸ ");
        let mut state = ListState::default().with_selected(Some(self.selected - self.offset));
        f.render_stateful_widget(list, area, &mut state);
    }

    fn line(&self, row: Row, text: &str, width: usize, keys: bool) -> Line<'static> {
        let dim = crate::theme::muted();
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

/// How well `text` fits the keys of `e`, typed as they are pressed: 0 for
/// all of them, 3 for the first few.
fn key_rank(e: &Entry, text: &str) -> Option<u8> {
    let plain = |keys: &str| -> String {
        let small = keys.replace("Space", "space").replace("Ctrl", "ctrl");
        let kept = small.chars().filter(|c| !c.is_whitespace() && *c != '-');
        kept.collect()
    };
    let text = plain(text);
    // `ma` is `m` and the letter it waits for.
    let one_more = e.what.ends_with(THEN_A_LETTER);
    let fits = |keys: &str| {
        let keys = plain(keys);
        let rest = text.strip_prefix(&keys);
        if rest.is_some_and(|r| r.is_empty() || (one_more && r.chars().count() == 1)) {
            return Some(0);
        }
        (!text.is_empty() && keys.starts_with(&text)).then_some(3)
    };
    e.keys.split(" · ").filter_map(fits).min()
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
        let height = rows as u16 + 1;
        let rect = Rect {
            y: area.bottom() - height,
            height,
            ..area
        };
        super::draw::clear(f, rect);
        let block = Block::default()
            .borders(Borders::TOP)
            .border_style(crate::theme::accent())
            .title(" Commands: type what you want to do ");
        let inner = block.inner(rect);
        f.render_widget(block, rect);
        let selection = self.background.picker_selection();
        p.draw(f, inner, &c.edit.text, keys, selection);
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
            Does::Elsewhere(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(p: &mut Palette, text: &str) -> String {
        p.filter(text);
        match p.choice() {
            Some(Choice::Run(what, _)) => what,
            _ => format!(":{text}"),
        }
    }

    #[test]
    fn words_find_commands() {
        let mut p = Palette::new(KeyMode::Normal, &[]);
        assert_eq!(first(&mut p, "dark"), "Reading: Light or dark theme");
        assert_eq!(first(&mut p, "toggle pic"), "Switch: Pictures");
        assert_eq!(first(&mut p, "bookm"), "Set a mark (then its letter)");
        assert_eq!(first(&mut p, "next com"), "Next comment or highlight");
        assert_eq!(first(&mut p, "]f"), "Next figure");
        assert_eq!(first(&mut p, "zzz"), ":zzz");
    }

    #[test]
    fn help_finds_keys_too() {
        let mut p = Palette::for_help(KeyMode::Normal);
        for (text, what) in [
            ("fold", "Close fold"),
            ("ma", "Set a mark (then its letter)"),
            ("`a", "Go to a mark (then its letter)"),
            ("dma", "Delete a mark (then its letter)"),
            ("zM", "Close all folds"),
            ("zm", "Fold one level more (a highlight: magenta)"),
            ("space f h", "Find: Headings"),
            ("ctrl d", "Half a page down"),
            ("/", "Search in this document"),
            ("/all folds", "Close all folds"),
            ("highlight yel", "Selected highlight: yellow"),
            ("save a copy", "Save a copy as Markdown, text, CSV or JSON"),
            (
                "word comments",
                "Save a Word copy (.docx) with your highlights and notes as comments",
            ),
            ("reply", "Copy: Highlights and notes, as a reply"),
            ("fold all headings", "Outline: fold all headings"),
        ] {
            assert_eq!(first(&mut p, text), what, "{text}");
        }
        p.filter("no such thing");
        assert!(p.choice().is_none());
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

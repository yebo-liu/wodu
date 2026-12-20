//! The list of open tabs (`Space ,`): the last used first, filtered by what
//! is typed, the document above showing the one selected.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{layout::Rect, Frame};

use super::finder::{from_root, line};
use super::listbox::{Frames, ListAct, ListBox};
use super::tab::DocTab;
use super::App;
use crate::finder::rank::{Entry, Ranker};

/// One open tab.
struct Row {
    /// Which tab it is (see `Seat`).
    id: u64,
    entry: Entry,
    /// The section being read there.
    section: String,
}

pub struct TabList {
    list: ListBox,
    rows: Vec<Row>,
    /// The rows that match, best first.
    shown: Vec<usize>,
    ranker: Ranker,
    /// The tab to go back to.
    from: u64,
}

impl TabList {
    fn sort(&mut self) {
        let entries: Vec<Entry> = self.rows.iter().map(|r| r.entry.clone()).collect();
        self.shown = self.ranker.rank(&entries, &self.list.query);
    }

    fn current(&self) -> Option<u64> {
        let row = *self.shown.get(self.list.selected)?;
        Some(self.rows.get(row)?.id)
    }
}

impl App {
    /// `Space ,`: the list, on the tab used before this one. With `letters`,
    /// each row waits for its letter (`Space b j` with many tabs).
    pub(super) fn open_tab_list(&mut self, letters: bool) {
        if self.only_one_tab() {
            return;
        }
        let mut tabs = TabList {
            list: ListBox::default(),
            rows: self.tab_rows(),
            shown: Vec::new(),
            ranker: Ranker::default(),
            from: self.tab.seat.id,
        };
        tabs.list.typing = !letters;
        tabs.sort();
        // The first is the tab in front.
        tabs.list.reset(1, tabs.shown.len());
        self.message = None;
        self.tab_list = Some(tabs);
        self.show_listed();
    }

    fn tab_rows(&self) -> Vec<Row> {
        let roots = self.library.roots();
        let row = |t: &DocTab| {
            let path = super::open::absolute(t.path());
            let folder = path
                .parent()
                .filter(|_| !crate::piped::is_piped(&path))
                .map(|f| from_root(f, &roots));
            let name = super::open::file_name(&path);
            let mut entry = Entry::new(path, &name, &folder.unwrap_or_default());
            // Between 0 and 1: the last used first.
            entry.used = t.seat.fronted as f32 / self.fronted.max(1) as f32;
            let heading = t.layout.heading_at(t.reader.cursor.line);
            Row {
                id: t.seat.id,
                entry,
                section: heading.map_or(String::new(), |h| format!("  §{}", h.title)),
            }
        };
        self.tabs().map(row).collect()
    }

    /// Show the selected tab above the list, without counting it as used.
    fn show_listed(&mut self) {
        let Some(tabs) = &self.tab_list else { return };
        let id = tabs.current().unwrap_or(tabs.from);
        self.look_at_tab(id);
    }

    pub(super) fn tab_list_key(&mut self, key: KeyEvent) {
        let Some(tabs) = &mut self.tab_list else {
            return;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('x') {
            return self.close_listed();
        }
        match tabs.list.key(key, tabs.shown.len()) {
            ListAct::Nothing => return,
            ListAct::Typed => {
                tabs.sort();
                // With nothing typed the first is the tab in front again.
                let at = usize::from(tabs.list.query.trim().is_empty());
                tabs.list.reset(at.min(tabs.shown.len()), tabs.shown.len());
            }
            ListAct::Moved => {}
            ListAct::Accept => {
                let to = tabs.current().unwrap_or(tabs.from);
                self.tab_list = None;
                self.look_at_tab(to);
                return self.count_front();
            }
            ListAct::Close => {
                let from = tabs.from;
                self.tab_list = None;
                return self.look_at_tab(from);
            }
        }
        self.show_listed();
    }

    /// `Ctrl-x`: close the selected tab, the list staying open while there
    /// are tabs to choose from.
    fn close_listed(&mut self) {
        let Some(tabs) = &self.tab_list else { return };
        let Some(id) = tabs.current() else { return };
        self.look_at_tab(id);
        self.close_tab();
        let rows = self.tab_rows();
        let last_used = self.tabs().max_by_key(|t| t.seat.fronted);
        let last_used = last_used.map_or(self.tab.seat.id, |t| t.seat.id);
        let Some(tabs) = &mut self.tab_list else {
            return;
        };
        if tabs.from == id {
            tabs.from = last_used;
        }
        if rows.len() == 1 {
            self.tab_list = None;
            return self.count_front();
        }
        let at = tabs.list.selected;
        tabs.rows = rows;
        tabs.sort();
        tabs.list.select(at, tabs.shown.len());
        self.show_listed();
    }

    pub(super) fn draw_tab_list(&mut self, f: &mut Frame, area: Rect) {
        let background = self.background;
        let Some(tabs) = &mut self.tab_list else {
            return;
        };
        let frames = Frames {
            title: format!("Tabs {}/{}", tabs.shown.len(), tabs.rows.len()),
            rows: tabs.rows.len(),
            empty: "No matches",
            foot: Some("Tab next   Enter go   Ctrl-x close the tab   Esc back"),
            background,
        };
        let query = tabs.list.query.clone();
        let (rows, shown, ranker) = (&tabs.rows, &tabs.shown, &mut tabs.ranker);
        tabs.list.draw(f, area, shown.len(), frames, |row, width| {
            let r = &rows[shown[row]];
            let (name, folder) = ranker.hits(&r.entry, &query);
            line(&r.entry, &name, &folder, &r.section, width)
        });
    }
}

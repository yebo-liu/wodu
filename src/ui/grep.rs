//! Searching inside files (`Space f s`, `Space f S`): the paragraphs of every
//! document in the library or a folder that hold the words typed.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span},
    Frame,
};
use unicode_width::UnicodeWidthStr;

use super::finder::{from_root, lit, short, turns, Scope};
use super::listbox::{Frames, ListAct, ListBox};
use super::{App, Goes};
use crate::document::formats::is_plain;
use crate::finder::scan::{self, Scan};
use crate::finder::text::{self, FileHits, Search, Words};
use crate::layout::{search, AnchorKind, Query, TextPos};
use crate::reader::review::{Selection, Target};
use crate::vim::ReviewKind;

/// The files are read again this long after the last key.
const PAUSE: Duration = Duration::from_millis(120);
/// The search ends with this many rows: more words are needed, not more rows.
const MOST: usize = 2000;

/// A paragraph to go to once its file is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Wanted {
    pub query: String,
    /// The paragraph as it was shown, and which matching one it is.
    pub text: String,
    pub nth: usize,
}

pub struct Grep {
    scope: Scope,
    roots: Vec<PathBuf>,
    list: ListBox,
    /// The folders being read; None once they all are.
    scan: Option<Scan>,
    listed: Vec<(PathBuf, Option<SystemTime>)>,
    /// What conversations are called, and where they were held.
    called: HashMap<PathBuf, (String, String)>,
    /// The files, the most used and then the newest first.
    files: Arc<Vec<PathBuf>>,
    /// Plain text files are searched without being asked for.
    all_plain: bool,
    /// Those of `files` that are plain text, and those of them that are
    /// searched only when asked for: never read before.
    plain: HashSet<usize>,
    aside: HashSet<usize>,
    /// Only plain text files are searched: `.txt` was typed too.
    only_plain: bool,
    search: Option<Search>,
    /// When the query changed, until it is searched for.
    typed: Option<Instant>,
    /// What `found` answers, and whether it is the whole answer.
    asked: String,
    whole: bool,
    found: BTreeMap<usize, FileHits>,
    /// The rows: a file, and a paragraph of it.
    rows: Vec<(usize, usize)>,
    /// The selection was moved by hand, so it stays on its paragraph.
    moved: bool,
}

impl Grep {
    /// Files are being listed or read, or are about to be.
    pub fn reading(&self) -> bool {
        self.scan.is_some() || self.search.is_some() || self.typed.is_some()
    }

    /// Look for what is typed, in the files that can have it.
    fn start(&mut self) {
        self.typed = None;
        self.search = None;
        let (query, only_plain) = asked(&self.list.query);
        // Words typed further are in the files that had their beginnings.
        let narrower = self.whole
            && self.only_plain == only_plain
            && !self.asked.is_empty()
            && self
                .asked
                .split_whitespace()
                .all(|old| query.split_whitespace().any(|new| new.contains(old)));
        let among = match narrower {
            true => self.found.keys().copied().collect(),
            false => (0..self.files.len())
                .filter(|i| match only_plain {
                    true => self.plain.contains(i),
                    false => !self.aside.contains(i),
                })
                .collect(),
        };
        self.only_plain = only_plain;
        self.found.clear();
        self.rows.clear();
        self.moved = false;
        self.whole = false;
        self.list.reset(0, 0);
        self.asked = query;
        if !long_enough(&self.asked) {
            return;
        }
        if let Some(words) = Words::new(&self.asked) {
            let read: text::Reader = match self.scope {
                Scope::Conversations => crate::claude::text_of,
                _ => text::shared_text_of,
            };
            self.search = Some(text::start(self.files.clone(), Some(among), words, read));
        }
    }

    /// Take what the threads found; true when the screen changed.
    fn tick(&mut self, app_used: impl FnOnce() -> std::collections::HashMap<PathBuf, f32>) -> bool {
        if let Some(scan) = &mut self.scan {
            let new = scan.poll();
            let done = scan.done();
            for f in new {
                if let Some(names) = f.shown_as {
                    self.called.insert(f.path.clone(), names);
                }
                self.listed.push((f.path, f.modified));
            }
            if !done {
                return false;
            }
            self.scan = None;
            let used = app_used();
            let mut listed = std::mem::take(&mut self.listed);
            listed.retain(|(path, _)| text::is_searchable(path));
            listed.sort_by(|(a, when_a), (b, when_b)| {
                let used = |p: &PathBuf| used.get(p).copied().unwrap_or(0.0);
                used(b)
                    .total_cmp(&used(a))
                    .then(when_b.cmp(when_a))
                    .then(a.cmp(b))
            });
            let plain = |(i, (path, _)): (usize, &(PathBuf, _))| is_plain(path).then_some(i);
            self.plain = listed.iter().enumerate().filter_map(plain).collect();
            let unread = |i: &usize| !self.all_plain && !used.contains_key(&listed[*i].0);
            self.aside = self.plain.iter().copied().filter(unread).collect();
            self.files = Arc::new(listed.into_iter().map(|(path, _)| path).collect());
            self.typed = None;
            self.start();
            return true;
        }
        if self.typed.is_some_and(|when| when.elapsed() >= PAUSE) {
            self.start();
            return true;
        }
        let Some(search) = &mut self.search else {
            return false;
        };
        let new = search.poll();
        let done = search.done();
        if new.is_empty() && !done {
            return false;
        }
        for f in new {
            self.found.insert(f.file, f);
        }
        let kept = self.rows.get(self.list.selected).filter(|_| self.moved);
        let kept = kept.copied();
        self.rows = self
            .found
            .values()
            .flat_map(|f| (0..f.hits.len()).map(|i| (f.file, i)))
            .take(MOST)
            .collect();
        match kept.and_then(|k| self.rows.iter().position(|r| *r == k)) {
            Some(row) => self.list.select(row, self.rows.len()),
            None => {
                self.moved = false;
                self.list.reset(0, self.rows.len());
            }
        }
        if done {
            self.whole = true;
            self.search = None;
        } else if self.rows.len() >= MOST {
            self.search = None;
        }
        true
    }

    fn name(&self, path: &Path) -> String {
        match self.called.get(path) {
            Some((title, _)) => title.clone(),
            None => super::open::file_name(path),
        }
    }

    fn wanted(&self) -> Option<(PathBuf, Wanted)> {
        let &(file, i) = self.rows.get(self.list.selected)?;
        let hit = self.found.get(&file)?.hits.get(i)?;
        Some((
            self.files.get(file)?.clone(),
            Wanted {
                query: self.asked.clone(),
                text: hit.text.clone(),
                nth: hit.nth,
            },
        ))
    }
}

/// The words to look for, and whether in plain text files only: `.txt`
/// beside other words says so.
fn asked(query: &str) -> (String, bool) {
    let query = query.trim().to_lowercase();
    let (kinds, words): (Vec<&str>, Vec<&str>) =
        query.split_whitespace().partition(|w| *w == ".txt");
    match kinds.is_empty() || words.is_empty() {
        true => (query, false),
        false => (words.join(" "), true),
    }
}

/// One letter is in every paragraph; one Chinese character is a word.
fn long_enough(query: &str) -> bool {
    query.chars().count() > 1 || !query.is_ascii()
}

impl App {
    pub(super) fn open_grep(&mut self, scope: Scope) {
        let roots = self.roots(&scope);
        self.message = None;
        let scan = match scope {
            Scope::Conversations => crate::claude::scan(),
            _ => scan::start(roots.clone(), self.library.ignore.clone()),
        };
        self.grep = Some(Grep {
            scan: Some(scan),
            scope,
            roots,
            list: ListBox::default(),
            listed: Vec::new(),
            called: HashMap::new(),
            files: Arc::default(),
            all_plain: self.library.txt,
            plain: HashSet::new(),
            aside: HashSet::new(),
            only_plain: false,
            search: None,
            typed: None,
            asked: String::new(),
            whole: false,
            found: BTreeMap::new(),
            rows: Vec::new(),
            moved: false,
        });
    }

    /// Search for `query` inside the files that were listed by name.
    pub(super) fn search_inside(&mut self, scope: Scope, query: String) {
        self.open_grep(scope);
        if let Some(grep) = &mut self.grep {
            grep.list.query = query;
        }
    }

    /// `Space f r`: the last list again, this one when it was the last.
    pub(super) fn resume_grep(&mut self) -> bool {
        self.grep = self.last_grep.take();
        self.grep.is_some()
    }

    pub(super) fn tick_grep(&mut self) -> bool {
        let Some(mut grep) = self.grep.take() else {
            return false;
        };
        let changed = grep.tick(|| self.read_before());
        self.grep = Some(grep);
        changed
    }

    /// A key while the list is open; true means quit.
    pub(super) fn grep_key(&mut self, key: KeyEvent) -> bool {
        let Some(grep) = &mut self.grep else {
            return false;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(key.code, KeyCode::Char('t' | 'f')) {
            let (scope, query) = (grep.scope.clone(), grep.list.query.clone());
            self.grep = None;
            if key.code == KeyCode::Char('t') {
                let scope = self.turn_to(scope);
                self.search_inside(scope, query);
            } else {
                self.find(scope, query);
            }
            return false;
        }
        match grep.list.key(key, grep.rows.len()) {
            ListAct::Nothing => {}
            ListAct::Typed => grep.typed = Some(Instant::now()),
            ListAct::Moved => grep.moved = true,
            ListAct::Accept => {
                // What is typed and not searched for yet has no rows.
                if grep.typed.is_some() {
                    return false;
                }
                if let Some((path, wanted)) = grep.wanted() {
                    let talk = grep.scope == Scope::Conversations;
                    self.last_grep = self.grep.take();
                    if talk {
                        self.open_conversation(&path, Some(wanted));
                    } else {
                        self.open_path(&path, Goes::Found(wanted));
                    }
                }
            }
            ListAct::Close => {
                self.last_grep = self.grep.take().filter(|g| !g.asked.is_empty());
                return self.tab.blank && !self.opener.is_loading();
            }
        }
        false
    }

    /// Go to the paragraph chosen from the list, its words lit as `/` does.
    pub(super) fn go_to_found(&mut self, wanted: &Wanted, jump: bool) {
        let Some(words) = Words::new(&wanted.query) else {
            return;
        };
        let l = &self.tab.layout;
        let blocks: Vec<usize> = (0..l.blocks.len())
            .filter(|&b| words.all_in(&l.blocks[b].text))
            .collect();
        // The file's text has marks and addresses that the page has not: the
        // paragraph that shares the most pieces with it is the one.
        let pieces = pieces(&wanted.text);
        let block = (0..l.blocks.len())
            .filter_map(|b| {
                let on_page = letters(&l.blocks[b].text);
                let shared = pieces.iter().filter(|p| on_page.contains(*p)).count();
                let nth = blocks.binary_search(&b).ok();
                let far = nth.map_or(usize::MAX, |n| n.abs_diff(wanted.nth));
                (shared > 0 || nth.is_some())
                    .then_some((b, (shared, nth.is_some(), std::cmp::Reverse(far))))
            })
            // The first of those that are alike.
            .rev()
            .max_by_key(|(_, like)| *like)
            .map(|(b, (shared, ..))| (b, shared));
        // Words in a comment are not on the page, but what it is about is.
        let comment = || {
            let has = |text: &str| words.all_in(text);
            let doc = &self.tab.document;
            l.anchors.iter().find(|a| {
                a.kind == AnchorKind::Comment
                    && doc.comments.get(a.id).is_some_and(|c| {
                        has(&c.text)
                            || doc
                                .comments
                                .iter()
                                .any(|r| r.parent == Some(a.id) && has(&r.text))
                    })
            })
        };
        let comment = comment();
        let block = match block {
            Some((_, 0)) if comment.is_some() => None,
            _ => block.map(|(b, _)| b),
        };
        let mut selection = None;
        let to = match block {
            Some(block) => {
                let text = l.blocks[block].text.to_lowercase();
                let first = wanted.query.split_whitespace().max_by_key(|w| w.len());
                let lit = match text.contains(&wanted.query) {
                    true => &wanted.query,
                    false => first.unwrap_or(&wanted.query),
                };
                let query = Query::new(lit);
                let at = search(l, &query).into_iter().find(|m| m.block == block);
                self.tab.reader.search.push_history(lit);
                self.tab.reader.search.set_query(l, query);
                self.tab.reader.search.forward = true;
                self.tab.reader.highlight = true;
                TextPos {
                    block,
                    ch: at.map_or(0, |m| m.start),
                }
            }
            None => match comment {
                Some(a) => {
                    self.message = Some("In a comment here: Enter shows it".into());
                    selection = Some(Selection {
                        target: Target::Review(ReviewKind::Comment),
                        at: a.start,
                    });
                    a.start
                }
                None => {
                    self.message = Some(format!("“{}” is not in the text shown", wanted.query));
                    return;
                }
            },
        };
        self.tab.reader.selection = None;
        if jump {
            let from = l.text_pos(self.tab.reader.cursor);
            self.tab.reader.jump_from(l, from, to);
        } else {
            self.tab.reader.preview(l, to);
        }
        if self.tab.reader.refold && self.text_area.width > 0 {
            self.sync_layout();
            self.tab.reader.preview(&self.tab.layout, to);
        }
        self.tab.reader.selection = selection;
    }

    pub(super) fn draw_grep(&mut self, f: &mut Frame, area: Rect) {
        let background = self.background;
        let Some(grep) = &mut self.grep else {
            return;
        };
        let place = match &grep.scope {
            Scope::Folder(folder) => format!(" in {}", short(folder)),
            _ => String::new(),
        };
        let total: usize = grep.found.values().map(|f| f.total).sum();
        let count = match grep.found.len() {
            0 => String::new(),
            n => {
                let more = if grep.rows.len() >= MOST { "+" } else { "" };
                let files = match (&grep.scope, n) {
                    (Scope::Conversations, _) => "",
                    (_, 1) => " file",
                    _ => " files",
                };
                format!(" {total}{more} in {n}{more}{files}")
            }
        };
        let reading = if grep.reading() { "…" } else { "" };
        let waiting = !long_enough(&asked(&grep.list.query).0);
        // Where the selected one is: the rows have no room for it.
        let foot = grep.wanted().map(|(path, _)| {
            let here = &grep.found[&grep.rows[grep.list.selected].0];
            let n = match here.total {
                1 => String::new(),
                n => format!(" · {n} places"),
            };
            if let Some((title, folder)) = grep.called.get(&path) {
                let when = path.metadata().and_then(|m| m.modified());
                let when = when.map_or(String::new(), crate::claude::clock);
                return format!("{title} · {folder} · {when}{n}");
            }
            let folder = path.parent().map(|p| from_root(p, &grep.roots));
            let (folder, name) = (folder.unwrap_or_default(), grep.name(&path));
            format!("{folder}{}{name}{n}", std::path::MAIN_SEPARATOR)
        });
        let foot = foot.or_else(|| Some(turns(&grep.scope, "Ctrl-f finds by name")));
        let frames = Frames {
            title: match grep.scope {
                Scope::Conversations => format!("Search in conversations{count}{reading}"),
                _ => format!("Search in files{count}{reading}{place}"),
            },
            rows: usize::MAX,
            empty: if waiting {
                "Type words to find the paragraphs that have them all"
            } else if grep.reading() {
                "Reading…"
            } else {
                "No matches"
            },
            foot: foot.as_deref(),
            background,
        };
        let words = Words::new(&grep.asked);
        let mut list = std::mem::take(&mut grep.list);
        let (files, found, rows) = (&grep.files, &grep.found, &grep.rows);
        list.draw(f, area, rows.len(), frames, |row, width| {
            let (file, i) = rows[row];
            let again = row > 0 && rows[row - 1].0 == file;
            let name = grep.name(&files[file]);
            row_line(
                &name,
                again,
                &found[&file].hits[i].text,
                words.as_ref(),
                width,
            )
        });
        grep.list = list;
    }
}

/// `name   paragraph`, the words found lit. The name is dim when the row
/// above has it too.
fn row_line(
    name: &str,
    again: bool,
    text: &str,
    words: Option<&Words>,
    width: usize,
) -> Line<'static> {
    let column = (width / 3).clamp(8, 36);
    let name = super::review::truncate(name, column);
    let gap = column.saturating_sub(name.width()) + 2;
    let style = match again {
        true => crate::theme::muted(),
        false => crate::theme::accent(),
    };
    let mut spans = vec![Span::styled(name, style), Span::raw(" ".repeat(gap))];
    let text = super::review::truncate(text, width.saturating_sub(column + 2));
    let mut hits = Vec::new();
    if let Some(words) = words {
        let places = words.places(&text);
        for (i, (at, _)) in text.char_indices().enumerate() {
            if places.iter().any(|&(from, to)| (from..to).contains(&at)) {
                hits.push(i);
            }
        }
    }
    lit(&mut spans, &text, &hits, Style::default());
    Line::from(spans)
}

/// The letters and digits of `text`, small.
fn letters(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The letters of `text` in pieces long enough to tell paragraphs apart.
fn pieces(text: &str) -> Vec<String> {
    const LONG: usize = 16;
    let all: Vec<char> = letters(text).chars().collect();
    let whole = all.as_chunks::<LONG>().0.iter().map(|c| c.iter().collect());
    let pieces: Vec<String> = whole.collect();
    match pieces.is_empty() && !all.is_empty() {
        true => vec![all.into_iter().collect()],
        false => pieces,
    }
}

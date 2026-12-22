//! The file finder (`Space f f`, `Space f b`): a list of the documents in
//! the library or a folder, filtered by what is typed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    Frame,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::grep::Wanted;
use super::listbox::{Frames, ListAct, ListBox};
use super::{App, Goes};
use crate::config::Config;
use crate::document::formats::{is_plain, is_readable};
use crate::finder::rank::{asks_for_plain, Entry, Ranker};
use crate::finder::scan::{self, Found, Scan};
use crate::state::StateManager;

/// While folders are being read, the list is sorted again this often.
const SORT_EVERY: Duration = Duration::from_millis(120);

/// Where the finder looks.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Scope {
    /// The `[library]` folders; without any, the folder wodu started in.
    Library,
    Folder(PathBuf),
    /// Claude Code's conversations, those of the folder wodu started in first.
    Conversations,
}

pub struct Finder {
    scope: Scope,
    roots: Vec<PathBuf>,
    list: ListBox,
    entries: Vec<Entry>,
    /// Each entry's index, by path.
    index: HashMap<PathBuf, usize>,
    /// The entries that match, best first.
    shown: Vec<usize>,
    /// Those there are to match: plain text files count when they are listed.
    total: usize,
    ranker: Ranker,
    /// Plain text files are listed without being asked for.
    plain: bool,
    /// The folders being read; None once they all are.
    scan: Option<Scan>,
    /// The files this reading found: others of `entries` are gone from disk.
    seen: HashSet<PathBuf>,
    /// The selection was moved by hand, so it stays on its file while the
    /// list grows.
    moved: bool,
    /// Files came in since the list was sorted.
    unsorted: bool,
    sorted_at: Instant,
    foot: Option<String>,
}

impl Finder {
    pub(super) fn add(&mut self, found: Found) {
        self.seen.insert(found.path.clone());
        let known = self.index.get(&found.path).copied();
        let e = match found.shown_as {
            Some((name, folder)) => {
                let mut e = Entry::new(found.path, &name, &folder);
                let here = self.roots.iter().any(|r| e.path.starts_with(r));
                e.used = if here { 1.0 } else { 0.0 };
                e.modified = found.modified;
                e
            }
            None => entry(found.path, found.modified, &self.roots),
        };
        match known {
            Some(i) if self.scope == Scope::Conversations => self.entries[i] = e,
            Some(i) => self.entries[i].modified = e.modified,
            None => self.push(e),
        }
        self.unsorted = true;
    }

    fn push(&mut self, e: Entry) {
        self.index.insert(e.path.clone(), self.entries.len());
        self.entries.push(e);
    }

    /// Filter and sort, keeping the selected file when it was chosen by hand.
    pub(super) fn sort(&mut self) {
        let kept = self
            .current()
            .filter(|_| self.moved)
            .map(|e| e.path.clone());
        self.shown = self.ranker.rank(&self.entries, &self.list.query);
        self.total = self.entries.len();
        if !self.plain && !asks_for_plain(&self.list.query) {
            // Those read before, and all when there is nothing else.
            let listed = |e: &Entry| e.used > 0.0 || !is_plain(&e.path);
            let shown = |i: &usize| listed(&self.entries[*i]);
            if self.scan.is_some() || self.shown.iter().any(shown) {
                self.shown.retain(shown);
                self.total = self.entries.iter().filter(|e| listed(e)).count();
            }
        }
        self.unsorted = false;
        self.sorted_at = Instant::now();
        let at = kept
            .and_then(|path| self.index.get(&path))
            .and_then(|i| self.shown.iter().position(|s| s == i));
        match at {
            Some(row) => self.list.select(row, self.shown.len()),
            None => {
                self.moved = false;
                self.list.reset(0, self.shown.len());
            }
        }
    }

    /// Folders are still being read.
    pub fn reading(&self) -> bool {
        self.scan.is_some()
    }

    fn current(&self) -> Option<&Entry> {
        self.entries.get(*self.shown.get(self.list.selected)?)
    }

    /// Take the files found so far; true when the list changed.
    fn tick(&mut self) -> bool {
        let Some(scan) = &mut self.scan else {
            return false;
        };
        let found = scan.poll();
        let done = scan.done();
        for f in found {
            self.add(f);
        }
        if done {
            self.scan = None;
            // Remembered files that are gone: not found again, nor still
            // there as files read before from elsewhere.
            let seen = std::mem::take(&mut self.seen);
            let path = self
                .current()
                .filter(|_| self.moved)
                .map(|e| e.path.clone());
            let entries = std::mem::take(&mut self.entries);
            self.index.clear();
            self.shown.clear();
            for e in entries {
                if seen.contains(&e.path) || (e.used > 0.0 && e.path.exists()) {
                    self.push(e);
                }
            }
            // `sort` looks the kept file up by the old row: put it there.
            if let Some(&i) = path.as_ref().and_then(|p| self.index.get(p)) {
                self.shown = vec![i];
                self.list.select(0, 1);
            }
            self.sort();
            return true;
        }
        if self.unsorted && self.sorted_at.elapsed() >= SORT_EVERY {
            self.sort();
            return true;
        }
        false
    }
}

fn entry(path: PathBuf, modified: Option<std::time::SystemTime>, roots: &[PathBuf]) -> Entry {
    let name = super::open::file_name(&path);
    let folder = path.parent().map(|folder| from_root(folder, roots));
    let mut e = Entry::new(path, &name, &folder.unwrap_or_default());
    e.modified = modified;
    e
}

/// The keys that turn a list of `scope` into another, for its last line.
pub(super) fn turns(scope: &Scope, other: &str) -> String {
    let to = match scope {
        Scope::Conversations => "documents",
        _ => "conversations with Claude",
    };
    format!("{other} · Ctrl-t {to}")
}

/// A folder as shown and searched: from the name of the root it is under
/// (`Notes/Research`), so that what lies above the roots matches nothing.
/// Whole when it is under none, or when two roots have one name.
pub(super) fn from_root(folder: &Path, roots: &[PathBuf]) -> String {
    let Some(root) = roots.iter().find(|r| folder.starts_with(r)) else {
        return short(folder);
    };
    let name = root.file_name();
    if name.is_none() || roots.iter().filter(|r| r.file_name() == name).count() > 1 {
        return short(folder);
    }
    let above = root.parent().unwrap_or(root);
    folder
        .strip_prefix(above)
        .unwrap_or(folder)
        .display()
        .to_string()
}

/// A folder with the home folder as `~`.
pub(super) fn short(folder: &Path) -> String {
    if let Some(rest) = dirs::home_dir().and_then(|h| folder.strip_prefix(h).ok()) {
        return if rest.as_os_str().is_empty() {
            "~".into()
        } else {
            format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display())
        };
    }
    folder.display().to_string()
}

impl App {
    /// `Space f b`: the folder of the document in front.
    pub(super) fn this_folder(&self) -> Scope {
        // What came from a pipe or Claude Code is in no folder of the reader's.
        if crate::piped::is_piped(self.tab.path()) {
            return Scope::Folder(super::open::absolute(Path::new(".")));
        }
        match self.tab.path().parent().filter(|_| !self.tab.blank) {
            Some(folder) => Scope::Folder(super::open::absolute(folder)),
            None => Scope::Library,
        }
    }

    /// The folders `scope` reads.
    pub(super) fn roots(&self, scope: &Scope) -> Vec<PathBuf> {
        match scope {
            Scope::Folder(folder) => vec![folder.clone()],
            Scope::Library if self.library.folders.is_empty() => {
                vec![super::open::absolute(Path::new("."))]
            }
            Scope::Library => self.library.roots(),
            Scope::Conversations => crate::claude::kept_here().into_iter().collect(),
        }
    }

    /// `Ctrl-t` in a list of files or of what is inside them: conversations
    /// with Claude Code in place of documents, or back.
    pub(super) fn turn_to(&mut self, scope: Scope) -> Scope {
        if scope == Scope::Conversations {
            return std::mem::replace(&mut self.documents, Scope::Library);
        }
        self.documents = scope;
        Scope::Conversations
    }

    /// The same words looked for in another list.
    pub(super) fn find(&mut self, scope: Scope, query: String) {
        self.open_finder(scope);
        if let Some(finder) = &mut self.finder {
            finder.list.query = query;
            finder.sort();
        }
    }

    pub(super) fn open_finder(&mut self, scope: Scope) {
        let roots = self.roots(&scope);
        let talks = scope == Scope::Conversations;
        let scan = match talks {
            true => crate::claude::scan(),
            false => scan::start(roots.clone(), self.library.ignore.clone()),
        };
        let foot = (scope == Scope::Library && self.library.folders.is_empty()).then(|| {
            let settings =
                Config::config_file_path().map_or("the settings file".into(), |p| short(&p));
            format!("Set [library] folders in {settings} to search more")
        });
        let mut foot: Vec<String> = foot.into_iter().collect();
        // Offered where wodu starts with nothing open.
        if let Some(hint) = self.reopen_hint().filter(|_| self.tab.blank) {
            foot = vec![hint];
        }
        foot.insert(0, turns(&scope, "Ctrl-f searches inside"));
        let foot = Some(foot.join("\n"));
        let mut finder = Finder {
            list: ListBox::default(),
            entries: Vec::new(),
            index: HashMap::new(),
            shown: Vec::new(),
            total: 0,
            ranker: Ranker::default(),
            plain: self.library.txt,
            scan: Some(scan),
            seen: HashSet::new(),
            moved: false,
            unsorted: false,
            sorted_at: Instant::now(),
            foot,
            scope,
            roots,
        };
        for e in self.found.get(&finder.scope).into_iter().flatten() {
            finder.push(e.clone());
        }
        let before = if talks {
            HashMap::new()
        } else {
            self.read_before()
        };
        for (path, used) in before {
            let here = finder.scope == Scope::Library
                || finder.roots.iter().any(|root| path.starts_with(root));
            if !here || !is_readable(&path) || !path.exists() {
                continue;
            }
            if !finder.index.contains_key(&path) {
                let modified = path.metadata().ok().and_then(|m| m.modified().ok());
                let e = entry(path.clone(), modified, &finder.roots);
                finder.push(e);
            }
            let i = finder.index[&path];
            finder.entries[i].used = used;
        }
        finder.sort();
        self.message = None;
        self.finder = Some(finder);
    }

    /// The documents read before and how much they are used: the saved ones,
    /// and those in tabs.
    pub(super) fn read_before(&self) -> HashMap<PathBuf, f32> {
        let mut all = match self.persist.then(StateManager::load) {
            Some(Ok(saved)) => saved.read_before(std::time::SystemTime::now()),
            _ => HashMap::new(),
        };
        for tab in self.tabs().filter(|t| !t.blank) {
            all.entry(super::open::absolute(tab.path())).or_insert(1.0);
        }
        // The one in front is the last anybody looks for.
        if !self.tab.blank {
            let front = super::open::absolute(self.tab.path());
            all.insert(front, f32::MIN_POSITIVE);
        }
        all
    }

    /// Take what the finder's threads found; true when the list changed.
    pub(super) fn tick_finder(&mut self) -> bool {
        self.finder.as_mut().is_some_and(Finder::tick)
    }

    /// A key while the finder is open; true means quit.
    pub(super) fn finder_key(&mut self, key: KeyEvent) -> bool {
        let Some(finder) = &mut self.finder else {
            return false;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('r') {
            self.close_finder();
            self.reopen_tabs();
            return false;
        }
        if ctrl && matches!(key.code, KeyCode::Char('t' | 'f')) {
            let (scope, query) = (finder.scope.clone(), finder.list.query.clone());
            self.close_finder();
            if key.code == KeyCode::Char('t') {
                let scope = self.turn_to(scope);
                self.find(scope, query);
            } else {
                self.search_inside(scope, query);
            }
            return false;
        }
        match finder.list.key(key, finder.shown.len()) {
            ListAct::Nothing => {}
            ListAct::Typed => {
                finder.moved = false;
                finder.sort();
            }
            ListAct::Moved => finder.moved = true,
            ListAct::Accept => {
                if let Some(path) = finder.current().map(|e| e.path.clone()) {
                    let talk = finder.scope == Scope::Conversations;
                    self.close_finder();
                    if talk {
                        self.open_conversation(&path, None);
                    } else {
                        self.open_path(&path, Goes::Front);
                    }
                }
            }
            ListAct::Close => {
                self.close_finder();
                // Nothing was open behind it.
                return self.tab.blank && !self.opener.is_loading();
            }
        }
        false
    }

    /// Open the conversation Claude Code keeps at `path`, at what was found in
    /// it or at its newest message.
    pub(super) fn open_conversation(&mut self, path: &Path, found: Option<Wanted>) {
        match crate::claude::open(path) {
            Ok((document, newest)) => {
                let goes = found.map_or(Goes::At(newest), Goes::Found);
                self.open_path(&document, goes);
            }
            Err(e) => self.cannot_open(e.to_string()),
        }
    }

    /// Close the finder, remembering its files for next time.
    fn close_finder(&mut self) {
        if let Some(finder) = self.finder.take() {
            let mut entries = finder.entries;
            for e in &mut entries {
                e.used = 0.0;
            }
            self.last_scope = finder.scope.clone();
            self.found.insert(finder.scope, entries);
        }
    }

    pub(super) fn draw_finder(&mut self, f: &mut Frame, area: Rect) {
        let background = self.background;
        let Some(finder) = &mut self.finder else {
            return;
        };
        let talks = finder.scope == Scope::Conversations;
        let reading = if finder.scan.is_some() { "…" } else { "" };
        let place = match &finder.scope {
            Scope::Library | Scope::Conversations => String::new(),
            Scope::Folder(folder) => format!(" in {}", short(folder)),
        };
        let frames = Frames {
            title: format!(
                "{} {}/{}{reading}{place}",
                if talks { "Conversations" } else { "Find" },
                finder.shown.len(),
                finder.total
            ),
            rows: usize::MAX,
            empty: if finder.entries.is_empty() && finder.scan.is_some() {
                "Reading folders…"
            } else if finder.entries.is_empty() {
                match talks {
                    true => "No conversations with Claude Code",
                    false => "No documents here",
                }
            } else {
                "No matches"
            },
            foot: finder.foot.as_deref(),
            background,
        };
        let (entries, shown, ranker) = (&finder.entries, &finder.shown, &mut finder.ranker);
        let query = finder.list.query.clone();
        finder
            .list
            .draw(f, area, shown.len(), frames, |row, width| {
                let e = &entries[shown[row]];
                let (name, folder) = ranker.hits(e, &query);
                let tag = match e.modified {
                    Some(when) if talks => format!("  {}", crate::claude::clock(when)),
                    _ if e.used > 0.0 => "  recent".into(),
                    _ => String::new(),
                };
                line(e, &name, &folder, &tag, width)
            });
    }
}

/// `name   folder   tag`, the matched letters lit. A folder too long for the
/// row loses its start, and a tag too long its end.
pub(super) fn line(
    e: &Entry,
    name: &[usize],
    folder: &[usize],
    tag: &str,
    width: usize,
) -> Line<'static> {
    let dim = crate::theme::muted();
    let mut spans = Vec::new();
    lit(&mut spans, &e.name, name, Style::default());
    let column = (width / 2).min(48);
    let gap = column.saturating_sub(e.name.width()).max(2);
    spans.push(Span::raw(" ".repeat(gap)));
    let tag = super::outline::cut_end(tag, width / 3);
    let room = width.saturating_sub(e.name.width() + gap + tag.width());
    let mut left = e.folder.width();
    if left <= room {
        lit(&mut spans, &e.folder, folder, dim);
    } else {
        let mut cut = 0;
        for c in e.folder.chars() {
            if left < room.max(1) {
                break;
            }
            left -= c.width().unwrap_or(0);
            cut += 1;
        }
        let rest: String = e.folder.chars().skip(cut).collect();
        let hits: Vec<usize> = folder.iter().filter_map(|h| h.checked_sub(cut)).collect();
        spans.push(Span::styled("…", dim));
        lit(&mut spans, &rest, &hits, dim);
    }
    if !tag.is_empty() {
        spans.push(Span::styled(tag, crate::theme::accent()));
    }
    Line::from(spans)
}

/// `text` in `style`, the characters at `hits` (sorted) in bold yellow.
pub(super) fn lit(spans: &mut Vec<Span<'static>>, text: &str, hits: &[usize], style: Style) {
    let strong = crate::theme::accent().add_modifier(Modifier::BOLD);
    let mut run = String::new();
    let mut run_hit = false;
    for (i, c) in text.chars().enumerate() {
        let hit = hits.binary_search(&i).is_ok();
        if hit != run_hit && !run.is_empty() {
            let style = if run_hit { strong } else { style };
            spans.push(Span::styled(std::mem::take(&mut run), style));
        }
        run_hit = hit;
        run.push(if c.is_control() { ' ' } else { c });
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, if run_hit { strong } else { style }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_show_from_their_root() {
        let roots = ["/h/Notes", "/h/Work/Project"].map(PathBuf::from);
        let shown = |f: &str| from_root(Path::new(f), &roots).replace('\\', "/");
        assert_eq!(shown("/h/Notes"), "Notes");
        assert_eq!(shown("/h/Notes/a/b"), "Notes/a/b");
        assert_eq!(shown("/h/Work/Project/x"), "Project/x");
        assert_eq!(shown("/else/x"), "/else/x");
        let twins = ["/a/Notes", "/b/Notes"].map(PathBuf::from);
        assert!(from_root(Path::new("/a/Notes/x"), &twins).contains('a'));
        assert_ne!(
            from_root(Path::new("/a/Notes/x"), &twins),
            from_root(Path::new("/b/Notes/x"), &twins)
        );
    }

    #[test]
    fn a_long_folder_keeps_its_end() {
        let mut e = entry(PathBuf::from("x/paper.docx"), None, &[]);
        e.folder = "/one/two/板块/three/drafts".into();
        let text = |w| {
            let l = line(&e, &[0], &[5, 22], "  recent", w);
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        };
        let row = text(40);
        assert!(row.width() <= 40, "{row}");
        assert!(
            row.contains('…') && row.ends_with("drafts  recent"),
            "{row}"
        );
        assert!(text(100).contains("/one/two/板块/three/drafts  recent"));
        let _ = (text(0), text(5));
    }
}

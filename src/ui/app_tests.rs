//! The viewer driven by keys on a screen in memory: tabs, opening files and
//! the finder.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use clap::Parser;
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{backend::TestBackend, Terminal};

use super::{draw, App, Figures, Goes, Startup};
use crate::config::Config;
use crate::document::Document;
use crate::layout::test_util::{doc, heading, para};
use crate::Cli;

const FIXTURE: &str = "tests/fixtures/minimal.docx";

/// A folder removed with this value.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wodu_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Temporary folders are links on macOS. (Windows writes canonical
        // paths in a way of its own.)
        #[cfg(not(windows))]
        let dir = dir.canonicalize().unwrap();
        Folder(dir)
    }

    /// A readable Word file at `name`.
    pub fn word(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(FIXTURE, &path).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Screen {
    app: App,
    terminal: Terminal<TestBackend>,
}

impl Screen {
    fn sized(width: u16, height: u16) -> Self {
        let cli = Cli::parse_from(["wodu"]);
        let mut app = App::new(&cli, &Config::default());
        // Nothing of the person running the tests is read or written.
        app.persist = false;
        app.clipboard = None;
        app.smooth_scroll = false;
        let terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let mut screen = Screen { app, terminal };
        screen.draw();
        screen
    }

    fn new() -> Self {
        Self::sized(80, 20)
    }

    /// With a tab for each document.
    fn with(documents: Vec<Document>) -> Self {
        let mut screen = Self::new();
        for d in documents {
            let tab = screen
                .app
                .new_tab(d, Figures::default(), Startup::default());
            screen.app.show_in_front(tab);
        }
        screen.draw();
        screen
    }

    fn draw(&mut self) {
        let app = &mut self.app;
        self.terminal.draw(|f| draw::draw(f, app)).unwrap();
    }

    /// Type `keys`; true when wodu would quit. `\r` is Enter, `\x1b` Esc.
    fn keys(&mut self, keys: &str) -> bool {
        for c in keys.chars() {
            let code = match c {
                '\r' => KeyCode::Enter,
                '\x1b' => KeyCode::Esc,
                c => KeyCode::Char(c),
            };
            let key = match c {
                '\x01'..='\x1a' if c != '\r' => {
                    let letter = char::from(c as u8 + b'a' - 1);
                    KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL)
                }
                _ => KeyEvent::new(code, KeyModifiers::NONE),
            };
            if self.app.handle_event(Event::Key(key)) {
                return true;
            }
        }
        self.draw();
        false
    }

    fn rows(&self) -> Vec<String> {
        let buffer = self.terminal.backend().buffer();
        let width = buffer.area.width as usize;
        buffer
            .content
            .chunks(width.max(1))
            .map(|row| row.iter().map(|c| c.symbol()).collect())
            .collect()
    }

    fn text(&self) -> String {
        self.rows().join("\n")
    }

    fn front(&self) -> String {
        super::open::file_name(self.app.tab.path())
    }

    /// Wait for the threads to finish.
    fn settle(&mut self) {
        let start = Instant::now();
        while self.app.busy() {
            assert!(start.elapsed() < Duration::from_secs(20), "still busy");
            self.app.tick();
            std::thread::sleep(Duration::from_millis(2));
        }
        self.draw();
    }
}

fn long(name: &str) -> Document {
    let mut body = vec![heading(1, "Start", None)];
    body.extend((0..60).map(|i| para(&format!("{name} line {i}"))));
    let mut d = doc(body);
    d.metadata.file_path = format!("/{name}/{name}.docx");
    d
}

#[test]
fn y_copies_at_once_and_a_second_y_makes_it_yy() {
    let copied = |s: &Screen| s.app.message.clone().unwrap_or_default();
    let mut s = Screen::with(vec![doc(vec![para("alpha beta gamma")])]);
    // Nothing selected: the paragraph.
    s.keys("y");
    assert_eq!(copied(&s), "16 characters copied");
    // A selection, then its whole paragraph.
    s.keys("jve");
    s.keys("y");
    assert_eq!(copied(&s), "5 characters yanked");
    // Drawing may take long on a busy computer.
    s.app.last_y.as_mut().unwrap().0 = Instant::now();
    s.keys("y");
    assert_eq!(copied(&s), "16 characters yanked");
    // Too late for `yy`, or after another key: a new `y`.
    s.keys("jvey");
    let (at, _) = s.app.last_y.as_mut().unwrap();
    *at -= crate::vim::Y_TIMEOUT;
    s.keys("y");
    assert_eq!(copied(&s), "16 characters copied");
    s.keys("jveyjy");
    assert_eq!(copied(&s), "16 characters copied");
}

#[test]
fn one_document_has_no_tab_bar() {
    let s = Screen::with(vec![long("a")]);
    assert!(s.rows()[0].contains("Start"), "{}", s.rows()[0]);
    let s = Screen::with(vec![long("a"), long("b")]);
    let bar = &s.rows()[0];
    assert!(bar.contains("a.docx") && bar.contains("▸ b.docx"), "{bar}");
}

#[test]
fn tabs_wrap_and_keep_their_places() {
    let mut s = Screen::with(vec![long("a"), long("b"), long("c")]);
    s.keys("K");
    assert_eq!(s.front(), "a.docx");
    s.keys("20j");
    let top = s.app.tab.reader.top;
    assert_eq!(top, 20);
    s.keys("J");
    assert_eq!(s.front(), "c.docx");
    assert_eq!(s.app.tab.reader.top, 0);
    s.keys("zM/line 7\r");
    s.keys("JJ");
    assert_eq!(s.front(), "a.docx");
    assert_eq!(s.app.tab.reader.top, top);
    assert!(s.app.tab.reader.search.query.is_none());
    assert!(s.app.tab.reader.folds.is_empty());
}

#[test]
fn closing_goes_to_the_next_tab_and_the_last_one_quits() {
    let mut s = Screen::with(vec![long("a"), long("b"), long("c")]);
    s.keys("J");
    assert!(!s.keys("q"));
    assert_eq!(s.front(), "c.docx");
    assert!(!s.keys(":q\r"));
    assert_eq!(s.front(), "a.docx");
    assert!(s.keys(" q"));
}

#[test]
fn a_closed_tab_comes_back() {
    let dir = Folder::new("undo_close");
    let text: String = (0..80).map(|n| format!("Paragraph {n}\n\n")).collect();
    let mut s = Screen::reading(&dir.note("a.md", &text));
    for name in ["b.md", "c.md"] {
        let path = dir.note(name, &text);
        s.keys(&format!(":e {}\r", path.display()));
        s.settle();
    }
    s.keys(" bu");
    assert!(s.text().contains("No closed tab"), "{}", s.text());

    // In its place, at the line it was at.
    s.keys("J20j");
    let shown = s.rows()[1..5].to_vec();
    assert!(!s.keys("q"));
    assert_eq!(s.app.tab_names(), ["a.md", "c.md"]);
    assert!(s.text().contains("Space b u"), "{}", s.text());
    s.keys(" bu");
    s.settle();
    assert_eq!(s.app.tab_names(), ["a.md", "b.md", "c.md"]);
    assert_eq!(s.front(), "b.md");
    assert_eq!(s.rows()[1..5], shown);

    // One after the other; one that is open again is passed over.
    s.keys(" bo bu");
    s.settle();
    assert_eq!(s.app.tab_names(), ["a.md", "b.md"]);
    s.keys(" bu");
    s.settle();
    assert_eq!(s.app.tab_names(), ["a.md", "b.md", "c.md"]);
    let b = dir.0.join("b.md");
    s.keys("Jqq");
    s.keys(&format!(":e {}\r", b.display()));
    s.settle();
    s.keys(" bu bu");
    s.settle();
    assert_eq!(s.app.tab_count(), 3);
}

#[test]
fn qall_quits_with_tabs_open() {
    let mut s = Screen::with(vec![long("a"), long("b")]);
    assert!(s.keys(":qa\r"));
    assert_eq!(s.app.tab_count(), 2);
}

#[test]
fn a_letter_or_a_click_goes_to_a_tab() {
    let mut s = Screen::with(vec![long("a"), long("b"), long("c")]);
    s.keys(" bj");
    assert!(s.rows()[0].contains("a a.docx"), "{}", s.rows()[0]);
    s.keys("s");
    assert_eq!(s.front(), "b.docx");
    s.keys(" bjz");
    assert_eq!(s.front(), "b.docx");
    let bar = s.rows()[0].clone();
    let x = bar[..bar.find("c.docx").unwrap()].chars().count() as u16;
    s.app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }));
    assert_eq!(s.front(), "c.docx");
}

#[test]
fn files_open_in_tabs_once() {
    let dir = Folder::new("open_once");
    let (a, b) = (dir.word("板块 a.docx"), dir.word("b.docx"));
    let mut s = Screen::new();
    s.app.open_path(&a, Goes::Front);
    s.settle();
    s.keys(&format!(":e {}\r", b.display()));
    s.settle();
    assert_eq!(s.app.tab_names(), ["板块 a.docx", "b.docx"]);
    s.keys(&format!(":e {}\r", a.display()));
    s.settle();
    assert_eq!(s.app.tab_count(), 2);
    assert_eq!(s.front(), "板块 a.docx");
}

#[test]
fn a_file_that_cannot_be_read_changes_nothing() {
    let dir = Folder::new("open_bad");
    let bad = dir.0.join("bad.docx");
    std::fs::write(&bad, b"not a zip").unwrap();
    let mut s = Screen::with(vec![long("a")]);
    for path in [bad, dir.0.join("gone.docx")] {
        s.app.open_path(&path, Goes::Front);
        s.settle();
        assert!(s.app.message_is_error);
        assert_eq!(s.app.tab_names(), ["a.docx"]);
        s.keys("j");
    }
}

#[test]
fn files_named_together_keep_their_order() {
    let dir = Folder::new("open_order");
    let names = ["a.docx", "b.docx", "c.docx", "d.docx"];
    let paths: Vec<PathBuf> = names.iter().map(|n| dir.word(n)).collect();
    let mut s = Screen::with(vec![long("first")]);
    for (i, p) in paths.iter().enumerate() {
        s.app.open_path(p, Goes::Behind(i));
    }
    s.settle();
    assert_eq!(s.front(), "first.docx");
    assert_eq!(s.app.tab_names()[1..], names);
}

#[test]
fn typing_is_not_interrupted_by_a_file() {
    let dir = Folder::new("open_typing");
    let a = dir.word("a.docx");
    let mut s = Screen::with(vec![long("x")]);
    s.app.open_path(&a, Goes::Front);
    s.keys("/lin");
    std::thread::sleep(Duration::from_millis(300));
    s.app.tick();
    assert_eq!(s.front(), "x.docx");
    s.keys("e 9\r");
    s.settle();
    assert_eq!(s.front(), "a.docx");
}

#[test]
fn small_windows_draw() {
    for (w, h) in [(20, 4), (1, 1), (3, 8), (200, 6)] {
        let mut s = Screen::sized(w, h);
        for d in [long("a"), long("板块重建")] {
            let tab = s.app.new_tab(d, Figures::default(), Startup::default());
            s.app.show_in_front(tab);
        }
        s.draw();
        s.keys("jK bja q");
    }
}

#[test]
fn a_setting_changed_in_one_tab_reaches_the_others() {
    let mut s = Screen::with(vec![long("a"), long("b")]);
    s.keys(":set tw=30 so=3\r");
    s.keys("K");
    assert_eq!(s.app.tab.layout.width, 30);
    assert_eq!(s.app.tab.reader.scrolloff, 3);
    assert!(s.text().contains("a line 3"));
}

/// A screen whose library is `dir`.
fn library(dir: &Folder) -> Screen {
    let mut s = Screen::new();
    s.app.library.folders = vec![dir.0.display().to_string()];
    s
}

#[test]
fn the_finder_narrows_and_opens_in_a_tab() {
    let dir = Folder::new("find");
    dir.word("notes/geodynamics-of-plumes.docx");
    dir.word("notes/subduction.docx");
    dir.word("板块/重建.docx");
    let mut s = library(&dir);
    s.keys(" ff");
    s.settle();
    assert!(s.text().contains("Find 3/3"), "{}", s.text());
    s.keys("geodyn plu");
    assert!(s.text().contains("Find 1/3"), "{}", s.text());
    s.keys("\r");
    s.settle();
    assert_eq!(s.front(), "geodynamics-of-plumes.docx");
    // The document in front, its folder only; read files are marked.
    s.keys(" fb");
    s.settle();
    let text = s.text();
    assert!(text.contains("2/2") && text.contains("recent"), "{text}");
    s.keys("subd\r");
    s.settle();
    assert_eq!(s.app.tab_count(), 2);
    s.keys(" ff重建\r");
    s.settle();
    assert_eq!(s.front(), "重建.docx");
}

#[test]
fn plain_text_files_are_listed_when_asked_for() {
    let dir = Folder::new("find_txt");
    dir.word("sites.docx");
    let note = |name: &str| std::fs::write(dir.0.join(name), "a mantle plume\n").unwrap();
    for name in ["sites.txt", "samples.txt", "plume.md"] {
        note(name);
    }
    let mut s = library(&dir);
    s.keys(" ff");
    s.settle();
    assert!(s.text().contains("Find 2/2"), "{}", s.text());
    s.keys("sites");
    assert!(s.text().contains("Find 1/2"), "{}", s.text());
    s.keys(" .txt");
    assert!(s.text().contains("Find 1/4"), "{}", s.text());
    s.keys("\r");
    s.settle();
    assert_eq!(s.front(), "sites.txt");
    assert!(s.text().contains("a mantle plume"));
    // One read before is like any other.
    s.keys(" ff");
    s.settle();
    assert!(s.text().contains("Find 3/3"), "{}", s.text());
    // With nothing else to show, they show.
    s.keys("samples");
    assert!(s.text().contains("Find 1/4"), "{}", s.text());
    s.keys("\x1b\x1b fsmantle");
    s.settle();
    assert!(s.text().contains("2 in 2 files"), "{}", s.text());
    s.keys(" .txt");
    s.settle();
    let text = s.text();
    assert!(
        text.contains("2 in 2 files") && text.contains("samples.txt"),
        "{text}"
    );
    assert!(!text.contains("plume.md"), "{text}");
}

#[test]
fn the_selection_stays_on_its_file_while_files_come_in() {
    let dir = Folder::new("find_grow");
    dir.word("b.docx");
    dir.word("c.docx");
    let mut s = library(&dir);
    s.keys(" ff");
    s.settle();
    s.keys("\x1bj");
    let selected = |s: &Screen| {
        let row = s.rows().into_iter().find(|r| r.starts_with('▸')).unwrap();
        row.split_whitespace().nth(2).unwrap().to_string()
    };
    let before = selected(&s);
    let newest = dir.word("a.docx");
    let finder = s.app.finder.as_mut().unwrap();
    finder.add(crate::finder::scan::Found {
        path: newest,
        modified: Some(std::time::SystemTime::now() + Duration::from_secs(60)),
        shown_as: None,
    });
    finder.sort();
    s.draw();
    assert!(s.text().contains("3/3"));
    assert_eq!(selected(&s), before);
}

#[test]
fn leaving_the_finder() {
    let dir = Folder::new("find_leave");
    dir.word("a.docx");
    let mut s = library(&dir);
    s.keys(" ff");
    s.settle();
    assert!(!s.keys("\x1b"));
    assert!(s.keys("\x1b"), "nothing was open behind it");
    let mut s = Screen::with(vec![long("x")]);
    s.app.library.folders = vec![dir.0.display().to_string()];
    s.keys(" ff");
    s.settle();
    assert!(!s.keys("\x1b\x1b"));
    assert!(s.app.finder.is_none());
    assert_eq!(s.front(), "x.docx");
}

#[test]
fn a_file_deleted_since_it_was_listed() {
    let dir = Folder::new("find_gone");
    let a = dir.word("a.docx");
    let mut s = library(&dir);
    s.keys(" ff");
    s.settle();
    std::fs::remove_file(&a).unwrap();
    s.keys("\r");
    s.settle();
    assert!(s.app.message_is_error, "{:?}", s.app.message);
    // Listed anew, it is gone.
    s.app.finder = None;
    s.keys(" ff");
    s.settle();
    assert!(s.text().contains("No documents here"), "{}", s.text());
}

#[test]
fn a_bad_file_goes_back_to_the_finder() {
    let dir = Folder::new("find_bad");
    std::fs::write(dir.0.join("bad.docx"), b"no").unwrap();
    let mut s = library(&dir);
    s.keys(" ff");
    s.settle();
    s.keys("\r");
    s.settle();
    assert!(s.app.finder.is_some());
    assert!(s.app.message_is_error);
}

#[test]
fn without_library_folders_the_finder_says_how_to_set_them() {
    let mut s = Screen::sized(160, 20);
    s.keys(" ff");
    assert!(
        s.text().contains("Set [library] folders in"),
        "{}",
        s.text()
    );
}

#[test]
fn an_error_outlives_the_files_that_load_after_it() {
    let dir = Folder::new("open_errors");
    let b = dir.word("b.docx");
    std::fs::write(dir.0.join("bad.docx"), b"no").unwrap();
    let mut s = Screen::with(vec![long("a")]);
    let files = [dir.0.join("gone.docx"), dir.0.join("bad.docx"), b];
    for (i, p) in files.iter().enumerate() {
        s.app.open_path(p, Goes::Behind(i));
    }
    s.settle();
    let message = s.app.message.clone().unwrap();
    assert!(message.contains("gone.docx") && message.contains("bad.docx"));
    assert_eq!(s.app.tab_names(), ["a.docx", "b.docx"]);
}

#[test]
fn a_file_does_not_load_between_two_keys() {
    let dir = Folder::new("open_midway");
    let a = dir.word("a.docx");
    let mut s = Screen::with(vec![long("x"), long("y")]);
    s.keys(" bj");
    s.app.open_path(&a, Goes::Front);
    std::thread::sleep(Duration::from_millis(300));
    s.app.tick();
    // Moving the mouse is not an answer either.
    s.app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column: 1,
        row: 1,
        modifiers: KeyModifiers::NONE,
    }));
    s.keys("a");
    assert_eq!(s.front(), "x.docx");
    s.keys(" f");
    s.app.tick();
    s.keys("h");
    assert!(s.app.picker.is_some());
    s.keys("\x1b\x1b");
    s.settle();
    assert_eq!(s.front(), "a.docx");
}

#[test]
fn asking_for_a_file_that_is_loading_brings_it_to_the_front() {
    let dir = Folder::new("open_twice");
    let b = dir.word("b.docx");
    let mut s = Screen::with(vec![long("a")]);
    s.app.open_path(&b, Goes::Behind(0));
    s.app.open_path(&b, Goes::Front);
    s.settle();
    assert_eq!(s.app.tab_count(), 2);
    assert_eq!(s.front(), "b.docx");
}

#[test]
fn a_deleted_file_goes_back_to_the_finder() {
    let dir = Folder::new("find_deleted");
    let a = dir.word("a.docx");
    let mut s = library(&dir);
    s.keys(" ff");
    s.settle();
    std::fs::remove_file(a).unwrap();
    s.keys("\r");
    assert!(s.app.finder.is_some() && s.app.message_is_error);
}

#[test]
fn tab_completion_goes_into_the_only_folder() {
    let dir = Folder::new("complete");
    dir.word("drafts/one.docx");
    std::fs::write(dir.0.join("drafts/x.pdf"), b"").unwrap();
    let mut s = Screen::new();
    s.keys(&format!(
        ":e {}{}dr",
        dir.0.display(),
        std::path::MAIN_SEPARATOR
    ));
    let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
    s.app.handle_event(Event::Key(tab));
    s.app.handle_event(Event::Key(tab));
    let typed = &s.app.cmdline.as_ref().unwrap().edit.text;
    assert!(typed.ends_with("one.docx"), "{typed}");
}

#[test]
fn marks_stay_on_changed_text_in_another_review_mode() {
    use crate::document::view::ViewMode;
    use crate::document::{DocumentElement, Revision, RevisionKind};
    use crate::layout::{test_util::run, TextPos};
    let mut gone = run("old ");
    gone.meta.change = Some(Revision {
        kind: RevisionKind::Delete,
        ..Default::default()
    });
    let changed = DocumentElement::Paragraph {
        runs: vec![run("the "), gone, run("plume")],
    };
    let d = doc(vec![para("first"), changed]);
    let mut s = Screen::with(vec![d]);
    s.app.set_review(ViewMode::Final);
    s.draw();
    let at = TextPos { block: 1, ch: 0 };
    s.app.tab.reader.marks.map.insert('a', at);
    let saved = s.app.tab.saved_state(&[]).unwrap();
    assert_eq!(saved.mark_texts[&'a'], "the plume");
    s.app.set_review(ViewMode::Markup);
    s.draw();
    assert_eq!(s.app.tab.relocated(saved).marks[&'a'], at);
}

impl Folder {
    fn note(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }
}

impl Screen {
    fn reading(path: &std::path::Path) -> Self {
        let mut s = Self::new();
        s.app.open_path(path, Goes::Front);
        s.settle();
        s
    }

    fn ctrl(&mut self, c: char) {
        let key = KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        self.app.handle_event(Event::Key(key));
        self.draw();
    }

    /// Let wodu look at the file twice, as it does within two seconds.
    fn look_twice(&mut self) {
        for _ in 0..2 {
            self.app.looked_at = Instant::now() - super::LOOK_EVERY;
            self.app.tick();
        }
        self.settle();
    }
}

#[test]
fn links_lead_from_note_to_note_and_back() {
    let dir = Folder::new("follow");
    let lines: String = (0..40).map(|i| format!("line {i}\n\n")).collect();
    let a = dir.note(
        "a.md",
        &format!("# A\n\n{lines}[[b#Second part]]\n\n{lines}"),
    );
    dir.note(
        "b.md",
        &format!("# B\n\n{lines}## Second part\n\n[[a]] [[gone]]\n\n{lines}"),
    );
    let mut s = Screen::reading(&a);
    s.keys("]u");
    let place = (s.app.tab.reader.top, s.app.tab.reader.cursor);
    assert!(place.0 > 10);
    s.keys("\r");
    s.settle();
    assert_eq!((s.front(), s.app.tab_count()), ("b.md".into(), 1));
    assert!(s.rows()[..8].iter().any(|r| r.contains("Second part")));
    // A link to nothing says so.
    s.keys("]u]u\r");
    assert_eq!(s.app.message.as_deref(), Some("No such file: gone"));
    // First through this note's own jumps, then to the note before.
    s.keys("gg");
    s.ctrl('o');
    assert_eq!(s.front(), "b.md");
    for _ in 0..4 {
        if s.front() == "b.md" {
            s.ctrl('o');
        }
    }
    assert_eq!(s.front(), "a.md");
    assert_eq!((s.app.tab.reader.top, s.app.tab.reader.cursor), place);
    for _ in 0..4 {
        if s.front() == "a.md" {
            s.ctrl('i');
        }
    }
    assert_eq!(s.front(), "b.md");
    // Round and round, the tab keeps only so many.
    for _ in 0..60 {
        s.keys("gg]u\r");
        s.settle();
    }
    assert!(s.app.tab.older.len() <= 20);
}

#[test]
fn a_link_opens_here_though_another_tab_has_the_file() {
    let dir = Folder::new("follow_here");
    let a = dir.note("a.md", "[[b]]");
    let b = dir.note("b.md", "text of b");
    let mut s = Screen::reading(&a);
    s.app.open_path(&b, Goes::Front);
    s.settle();
    s.keys("J]u\r");
    s.settle();
    assert_eq!(s.app.tab_names(), ["b.md", "b.md"]);
    s.ctrl('o');
    assert_eq!(s.app.tab_names(), ["a.md", "b.md"]);
}

#[test]
fn links_within_a_note() {
    let dir = Folder::new("follow_within");
    let lines: String = (0..40).map(|i| format!("line {i}\n\n")).collect();
    let text = format!("[[#Far part]] [x](#far-part) [[#^here]] [[#none]]\n\n{lines}# Far part\n\n- a\n- marked ^here\n\n{lines}");
    let mut s = Screen::reading(&dir.note("a.md", &text));
    let heading = |s: &Screen| s.rows()[..8].iter().any(|r| r.contains("Far part"));
    for link in 1..=2 {
        s.keys(&format!("gg{link}]u\r"));
        assert!(heading(&s), "{}", s.text());
        s.ctrl('o');
        assert!(s.app.tab.reader.top < 3);
    }
    s.keys("gg3]u\r");
    let l = &s.app.tab.layout;
    let at = l.text_pos(s.app.tab.reader.cursor).block;
    assert_eq!(l.blocks[at].text, "marked");
    s.keys("gg4]u\r");
    assert!(s.app.message.as_deref().unwrap().contains("none"));
}

#[test]
fn an_empty_note_can_be_left_again() {
    let dir = Folder::new("follow_empty");
    let a = dir.note("a.md", "[[b]]");
    dir.note("b.md", "");
    let mut s = Screen::reading(&a);
    s.keys("]u\r");
    s.settle();
    assert_eq!(s.front(), "b.md");
    s.ctrl('o');
    assert_eq!(s.front(), "a.md");
}

#[test]
fn a_changed_file_is_read_again_in_place() {
    let dir = Folder::new("reload");
    let body: String = (0..60).map(|i| format!("line {i}\n\n")).collect();
    let rest = format!("# One\n\n{body}# Two\n\n{body}");
    let path = dir.note("a.md", &rest);
    let mut s = Screen::reading(&path);
    s.keys("40jmajjj");
    let top = |s: &Screen| s.rows()[0].trim_end_matches([' ', '█', '║']).to_string();
    let before = top(&s);
    s.app.tab.reader.folds.insert(61);
    s.app.tab.reader.refold = true;
    s.draw();
    dir.note("a.md", &format!("New first\n\nNew second\n\n{rest}"));
    s.look_twice();
    assert_eq!(top(&s), before);
    assert!(s.app.message.as_deref().unwrap().starts_with("Reloaded"));
    assert!(
        s.app.tab.reader.folds.contains(&63),
        "{:?}",
        s.app.tab.reader.folds
    );
    s.keys("gg`a");
    let l = &s.app.tab.layout;
    let mark = l.text_pos(s.app.tab.reader.cursor).block;
    assert!(l.blocks[mark].text.starts_with("line"));
    // Gone for a moment, then back as it was: nothing to do.
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    s.look_twice();
    assert!(!s.app.message_is_error);
    std::fs::write(&path, text).unwrap();
    s.look_twice();
    assert_eq!(s.app.tab.source.elements.len(), 124);
}

#[test]
fn a_file_that_became_unreadable_keeps_its_text() {
    let dir = Folder::new("reload_bad");
    let path = dir.word("a.docx");
    let mut s = Screen::reading(&path);
    let text = s.rows()[0].clone();
    std::fs::write(&path, b"half a file").unwrap();
    s.look_twice();
    assert!(s.app.message_is_error);
    assert_eq!(s.rows()[0], text);
    s.keys("j");
    s.look_twice();
    assert!(s.app.message.is_none(), "said once");
    dir.word("a.docx");
    s.look_twice();
    assert!(s.app.message.as_deref().unwrap().starts_with("Reloaded"));
}

#[test]
fn properties_and_callouts_open() {
    let dir = Folder::new("folds");
    let text = "---\ntitle: T\n---\n\n> [!note]- Closed\n> inside\n\nend";
    let mut s = Screen::reading(&dir.note("a.md", text));
    assert!(s.rows()[0].contains("▸ Properties"), "{}", s.text());
    assert!(!s.text().contains("inside"));
    s.keys("\r");
    assert!(s.text().contains("title: T"), "{}", s.text());
    s.keys("zR");
    assert!(s.text().contains("inside"));
    // What was opened stays open next time.
    let saved = s.app.tab.saved_state(&[]).unwrap();
    assert!(saved.folds.is_empty());
    assert!(s.app.tab.relocated(saved).folds.is_empty());
}

#[test]
fn a_word_link_to_a_file_opens_here() {
    let dir = Folder::new("word_link");
    let a = dir.word("a.docx");
    dir.word("sub/b c.docx");
    let mut s = Screen::reading(&a);
    s.app.follow("sub/b%20c.docx");
    s.settle();
    assert_eq!(s.front(), "b c.docx");
    s.app.follow("nothing.docx");
    assert!(s.app.message.as_deref().unwrap().contains("No such file"));
}

#[test]
fn a_reload_waits_and_keeps_jumps_and_highlights() {
    let dir = Folder::new("reload_aside");
    let body: String = (0..60).map(|i| format!("line {i}\n\n")).collect();
    let a = dir.note("a.md", "[[b]]");
    let b = dir.note("b.md", &body);
    let mut s = Screen::reading(&a);
    s.keys("]u\r");
    s.settle();
    s.keys("G/line 5\r");
    let queries = |s: &Screen| s.app.tab.reader.search.matches.len();
    assert!(queries(&s) > 1 && s.app.tab.reader.highlight);
    // Under the outline or the help nothing changes.
    s.keys("?");
    dir.note("b.md", &format!("first\n\n{body}"));
    s.look_twice();
    assert!(s.app.help.is_some() && !s.text().contains("Reloaded"));
    s.keys("?");
    s.look_twice();
    assert!(s.app.message.as_deref().unwrap().starts_with("Reloaded"));
    assert!(s.app.tab.reader.highlight && queries(&s) > 1);
    // Back through the note's own jumps before leaving it.
    s.ctrl('o');
    assert_eq!(s.front(), "b.md");
    assert!(b.exists());
}

#[test]
fn repeated_headings_by_number() {
    let dir = Folder::new("follow_twice");
    let lines: String = (0..30).map(|i| format!("line {i}\n\n")).collect();
    let text = format!("x [y](#part-1) [z](#in-a-quote)\n\n# Part\n\n{lines}# Part\n\nsecond\n\n{lines}> ## In a quote\n\n{lines}");
    let mut s = Screen::reading(&dir.note("a.md", &text));
    s.keys("]u\r");
    assert!(s.text().contains("second"), "{}", s.text());
    s.keys("gg2]u\r");
    assert!(s.text().contains("In a quote"), "{}", s.text());
}

#[test]
fn what_is_highlighted_is_what_is_copied() {
    use ratatui::style::Modifier;
    let dir = Folder::new("select_table");
    let long = "words that go on and on until the cell has to wrap more than once";
    let text = format!("| a | b |\n|---|---|\n| {long} | {long} |\n\nAfter it");
    let mut s = Screen::reading(&dir.note("a.md", &text));
    let l = &s.app.tab.layout;
    let row = l
        .blocks
        .iter()
        .position(|b| b.text.starts_with("words"))
        .unwrap();
    let second = long.chars().count() + 1;
    let from = l.screen_pos(crate::layout::TextPos {
        block: row,
        ch: second,
    });
    s.app.tab.reader.mode = crate::reader::Mode::Visual {
        kind: crate::vim::VisualKind::Char,
        anchor: from,
    };
    s.app.tab.reader.cursor = l.screen_pos(crate::layout::TextPos {
        block: row + 1,
        ch: 4,
    });
    s.draw();
    let buffer = s.terminal.backend().buffer();
    let lit: String = buffer
        .content
        .iter()
        .filter(|c| c.modifier.contains(Modifier::REVERSED))
        .map(|c| c.symbol())
        .collect();
    let letters = |s: &str| s.chars().filter(|c| c.is_alphabetic()).count();
    assert_eq!(letters(&lit), letters(long) + letters("After"), "{lit}");
}

fn sections() -> Document {
    let mut body = Vec::new();
    for i in 0..6 {
        body.push(heading(1, &format!("Part {i}"), None));
        body.extend((0..20).map(|n| para(&format!("text {i}.{n}"))));
        body.push(heading(2, &format!("Detail {i}"), None));
        body.extend((0..20).map(|n| para(&format!("more {i}.{n}"))));
    }
    let mut d = doc(body);
    d.metadata.file_path = "/s/s.docx".into();
    d
}

#[test]
fn the_outline_stands_beside_the_text() {
    let mut s = Screen::with(vec![sections()]);
    s.keys("o");
    let row = s.rows()[1].clone();
    assert!(row.contains("Part 0") && s.rows()[1].contains("Part 0"));
    assert!(s.text().contains("text 0.1") && s.text().contains(" OUTLINE "));
    // Choose a heading: the text goes there and has the keys; the outline
    // stays, on the heading being read.
    s.keys("jjj\r");
    assert!(s.text().contains("more 1.1") && s.text().contains("Outline"));
    assert!(s.text().contains(" NORMAL "));
    s.keys("]s");
    assert_eq!(s.app.tab.outline_bar.as_ref().unwrap().selected, 4);
    // Back to it from the text, to the text with Esc, and closed.
    s.keys("o");
    assert!(s.app.outline_focused());
    s.keys("\x1b");
    assert!(!s.app.outline_focused() && s.text().contains("Outline"));
    s.ctrl('h');
    assert!(s.app.outline_focused());
    s.ctrl('l');
    assert!(!s.app.outline_focused());
    s.keys(" eo");
    assert!(!s.text().contains("Outline"), "{}", s.text());
    assert_eq!(s.app.tab.layout.width, 76);
}

#[test]
fn l_shows_a_heading_and_stays_in_the_outline() {
    let mut s = Screen::with(vec![sections()]);
    s.keys("ojjjl");
    assert!(s.text().contains("  Detail 1"), "{}", s.text());
    assert!(s.app.outline_focused() && s.text().contains(" OUTLINE "));
    // On to the next one from there.
    s.keys("jl");
    assert_eq!(s.app.tab.outline_bar.as_ref().unwrap().selected, 4);
    assert!(s.text().contains("more 1.19"), "{}", s.text());
    assert!(s.app.outline_focused());
    // With no room for both, the text takes its place as with Enter.
    let mut s = Screen::sized(50, 12);
    let tab = s
        .app
        .new_tab(sections(), Figures::default(), Startup::default());
    s.app.show_in_front(tab);
    s.draw();
    s.keys("o");
    s.keys("jl");
    assert!(!s.text().contains("Outline") && s.text().contains("more 0.1"));
}

#[test]
fn h_in_the_outline_is_not_help() {
    let mut s = Screen::with(vec![sections()]);
    s.keys("ojh");
    assert!(s.app.help.is_none() && s.app.outline_focused());
    s.keys("?");
    assert!(s.app.help.is_some());
}

#[test]
fn help_is_searched_by_typing() {
    let mut s = Screen::with(vec![sections()]);
    s.keys("?");
    assert!(s.text().contains("type to search"), "{}", s.text());
    s.keys("mark");
    let text = s.text();
    assert!(text.contains("Set a mark"), "{text}");
    assert!(!text.contains("scroll   h l page"), "{text}");
    // Esc clears what was typed, and closes the page after that.
    s.keys("\x1b");
    assert!(s.app.help.is_some());
    s.keys("\x1b");
    assert!(s.app.help.is_none());
    // Enter does what is chosen.
    s.keys("?outline\r");
    assert!(s.app.help.is_none() && s.app.outline_focused());
    s.keys("o");
    // A key of another place says where it works.
    s.keys("?fold all head\r");
    assert!(s.app.help.is_some());
    assert!(s.text().contains("works in the outline"), "{}", s.text());
    s.keys("?");
    assert!(s.app.help.is_none());
    // A command that wants more is put on the command line.
    s.keys("?open a file by its path\r");
    assert!(s.app.help.is_none() && s.text().contains(":edit "));
}

/// The words highlighted and their notes, in the order they were made.
fn own(s: &Screen) -> Vec<(String, &'static str, String)> {
    let list = s.app.tab.highlights.iter();
    list.map(|h| (h.words(), h.ink.name(), h.note.clone()))
        .collect()
}

#[test]
fn text_is_highlighted_and_noted() {
    let row = |s: &Screen, text: &str| s.rows().iter().position(|r| r.contains(text)).unwrap();
    let mut s = Screen::with(vec![doc(vec![
        para("Peas like water."),
        para("Beans like sun."),
    ])]);
    s.keys("zy");
    assert!(s.text().contains("Select text first") && own(&s).is_empty());
    s.keys("cvezg");
    assert_eq!(own(&s), [("Peas".into(), "green", "".into())]);
    assert!(s.text().contains("Highlighted green"));
    // Selected, its colour is full; else it is mixed with the background.
    let at = |s: &Screen| {
        let y = row(s, "Peas") as u16;
        let x = s.rows()[y as usize].find("Peas").unwrap() as u16;
        s.terminal.backend().buffer()[(x, y)].clone()
    };
    let full = crate::theme::Background::Dark.highlight(crate::highlights::Ink::Green, true);
    assert_eq!(Some(at(&s).bg), full.bg);
    // The letters that fold otherwise.
    for (keys, name) in [
        ("zr", "red"),
        ("zb", "blue"),
        ("zm", "magenta"),
        ("zo", "orange"),
        ("zs", "grey"),
    ] {
        s.keys(keys);
        assert_eq!(own(&s)[0].1, name);
    }
    // Enter writes its note; Esc keeps it.
    s.keys("\rEarly q?\rOr late");
    assert!(s.text().contains(" Note ") && s.text().contains("Or late"));
    s.keys("\x1b\x1b");
    assert_eq!(own(&s)[0].2, "Early q?\nOr late");
    assert_ne!(Some(at(&s).bg), full.bg);
    assert!(at(&s)
        .modifier
        .contains(ratatui::style::Modifier::UNDERLINED));
    // Ctrl-c does not.
    s.keys("gg]a\r more\x03");
    assert_eq!(own(&s)[0].2, "Early q?\nOr late");
    // Again on the same words: no second one.
    s.keys("\x1bcggvezp");
    assert_eq!((own(&s).len(), own(&s)[0].1), (1, "purple"));
    // With a note at once, on whole lines.
    s.keys("\x1bcGVzaDig first\x1b");
    assert_eq!(own(&s)[1].0, "Beans like sun.");
    assert_eq!(own(&s)[1].2, "Dig first");
    // In the lists.
    s.keys("\x1bR");
    assert!(s.text().contains("■ Highlight") && s.text().contains("Dig first"));
    s.keys("R fa");
    assert!(s.text().contains("Early q? Or late"), "{}", s.text());
    s.keys("\x1b\x1b");
    // One with a note takes two.
    s.keys("gg]add");
    assert!(s.text().contains("dd again") && own(&s).len() == 2);
    s.keys("jdd");
    assert_eq!(own(&s).len(), 2);
    s.keys("gg]adddd");
    assert_eq!(own(&s).len(), 1);
    assert!(s.app.tab.layout.own.len() == 1);
}

#[test]
fn highlights_stay_on_their_words_when_the_file_changes() {
    let folder = Folder::new("highlights");
    let path = folder.0.join("garden.md");
    std::fs::write(&path, "# Garden\n\nPeas like water.\n").unwrap();
    let mut s = Screen::new();
    s.app.open_path(&path, Goes::Front);
    s.settle();
    s.keys("cGvezy\x1b");
    let words = own(&s)[0].0.clone();
    std::fs::write(&path, "# Garden\n\nNew.\n\nPeas like water.\n").unwrap();
    s.app.load(&path, Goes::Again);
    s.settle();
    assert!(s.text().contains("New."));
    let l = &s.app.tab.layout;
    assert_eq!((l.own.len(), l.own[0].words()), (1, words));
    let a = l
        .anchors
        .iter()
        .find(|a| a.kind == crate::layout::AnchorKind::Own);
    assert!(l.blocks[a.unwrap().start.block].text.starts_with("Peas"));
    // As Markdown, in a file; not over one that is there.
    let out = folder.0.join("notes.md");
    s.keys(&format!(":highlights {}\r", out.display()));
    let written = std::fs::read_to_string(&out).unwrap();
    assert!(written.starts_with("# Highlights in garden.md\n\n## Garden\n\n> "));
    s.keys(&format!(":highlights {}\r", out.display()));
    assert!(s.text().contains("E13"));
}

#[test]
fn headings_fold_in_the_outline() {
    let mut s = Screen::with(vec![sections()]);
    let selected = |s: &Screen| s.app.tab.outline_bar.as_ref().unwrap().selected;
    // From a lesser heading, the one it is under folds.
    s.keys("ojh");
    assert_eq!(selected(&s), 0);
    assert!(s.text().contains("Part 0 +1") && !s.text().contains("  Detail 0"));
    s.keys("j");
    assert_eq!(selected(&s), 2);
    // `l` opens it, and shows it.
    s.keys("kl");
    assert!(s.text().contains("  Detail 0") && s.app.outline_focused());
    // All of them, from inside one; the same keys as in the text.
    for (fold, unfold) in [("M", "R"), ("zM", "zR")] {
        s.keys("jjj");
        s.keys(fold);
        assert_eq!(selected(&s), 2);
        assert!(s.text().contains("Part 5 +1") && !s.text().contains("  Detail"));
        s.keys(unfold);
        assert!(s.text().contains("  Detail 5"));
        s.keys("gg");
    }
    s.keys("za");
    assert!(s.text().contains("Part 0 +1"));
    s.keys("zazczo");
    assert!(!s.text().contains("Part 0 +1"));
    // Reading on in a fold marks the fold, which outlives the outline.
    s.keys("M\r]s]s]s");
    assert_eq!(selected(&s), 2);
    s.keys("oo");
    s.keys("o");
    assert!(s.text().contains("Part 1 +1"));
    // A click counts the rows that show.
    s.keys("\x1b");
    s.app.handle_event(Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 3,
        row: 3,
        modifiers: KeyModifiers::NONE,
    }));
    s.draw();
    assert!(s.text().contains("text 2.1"), "{}", s.text());
}

#[test]
fn the_outline_passes_on_what_is_not_its_own() {
    let mut s = Screen::with(vec![long("a"), sections()]);
    s.keys("o fh");
    assert!(s.app.picker.is_some());
    s.keys("\x1b\x1bo:");
    assert!(s.app.cmdline.is_some());
    s.keys("\x1boK");
    assert_eq!(s.front(), "a.docx");
    s.keys("Jq");
    assert!(s.app.tab.outline_bar.is_none());
    assert_eq!(s.app.tab_count(), 2, "q closed the outline, not the tab");
}

#[test]
fn both_sidebars_and_narrow_windows() {
    let mut s = Screen::sized(50, 12);
    let tab = s
        .app
        .new_tab(sections(), Figures::default(), Startup::default());
    s.app.show_in_front(tab);
    s.draw();
    // No room for both: the outline while it is used, then the text.
    s.keys("o");
    assert!(s.text().contains("Part 2") && !s.text().contains("text 0.1"));
    s.keys("j\r");
    assert!(!s.text().contains("Outline") && s.text().contains("more 0.1"));
    for (w, h) in [(1, 1), (3, 3), (62, 2), (200, 60)] {
        let mut s = Screen::sized(w, h);
        let tab = s
            .app
            .new_tab(sections(), Figures::default(), Startup::default());
        s.app.show_in_front(tab);
        s.keys("ojjG\roRq");
    }
}

#[test]
fn a_click_in_the_outline_goes_to_its_heading() {
    let mut s = Screen::with(vec![sections()]);
    s.keys("o\x1b");
    let mouse = |kind, row| {
        Event::Mouse(MouseEvent {
            kind,
            column: 3,
            row,
            modifiers: KeyModifiers::NONE,
        })
    };
    s.app
        .handle_event(mouse(MouseEventKind::Down(MouseButton::Left), 3));
    s.draw();
    assert!(s.text().contains("text 1.1"), "{}", s.text());
    s.app.handle_event(mouse(MouseEventKind::ScrollDown, 3));
    s.draw();
    assert!(s.app.outline_focused());
    assert_eq!(s.app.tab.outline_bar.as_ref().unwrap().selected, 3);
}

#[test]
fn a_document_without_headings_has_no_outline() {
    let mut d = doc(vec![para("only text")]);
    d.metadata.file_path = "/n/n.docx".into();
    let mut s = Screen::with(vec![d]);
    s.keys("o");
    assert!(s.app.tab.outline_bar.is_none());
    assert!(s.app.message.as_deref().unwrap().contains("No headings"));
}

#[test]
fn the_outline_can_be_open_from_the_start() {
    let mut s = Screen::new();
    let startup = Startup {
        outline: true,
        ..Startup::default()
    };
    let tab = s.app.new_tab(sections(), Figures::default(), startup);
    s.app.show_in_front(tab);
    s.draw();
    assert!(s.text().contains("Outline") && s.text().contains("text 0.1"));
}

fn four() -> Screen {
    Screen::with(vec![long("a"), long("b"), long("c"), long("d")])
}

#[test]
fn the_tab_list_goes_back_and_forth() {
    let mut s = four();
    s.keys("K20j");
    assert_eq!(s.front(), "a.docx");
    // The last used is chosen already, and shown above.
    s.keys(" ,");
    assert!(s.text().contains("Tabs 4/4") && s.text().contains("d line 1"));
    s.keys("\r");
    assert_eq!(s.front(), "d.docx");
    s.keys(" ,\r");
    assert_eq!((s.front(), s.app.tab.reader.top), ("a.docx".into(), 20));
    s.keys(" bb");
    assert_eq!(s.front(), "d.docx");
    s.keys(" bb");
    assert_eq!(s.front(), "a.docx");
    // The bar keeps its order.
    assert_eq!(s.app.tab_names(), ["a.docx", "b.docx", "c.docx", "d.docx"]);
}

#[test]
fn looking_through_the_tab_list_changes_nothing() {
    let mut s = four();
    s.keys("K");
    s.keys(" ,\x1bjj");
    assert_ne!(s.front(), "a.docx");
    s.keys("\x1b");
    assert_eq!(s.front(), "a.docx");
    assert!(s.app.tab_list.is_none());
    // What was only looked at is not the last used.
    s.keys(" bb");
    assert_eq!(s.front(), "d.docx");
}

#[test]
fn the_tab_list_is_filtered_by_typing() {
    let mut s = four();
    s.keys(" ,b.do");
    assert!(s.text().contains("Tabs 1/4"), "{}", s.text());
    s.keys("\r");
    assert_eq!(s.front(), "b.docx");
    // Nothing found: the document one came from, and Enter stays there.
    s.keys(" ,zzz");
    assert!(s.text().contains("No matches") && s.text().contains("b line 1"));
    s.keys("\r");
    assert_eq!(s.front(), "b.docx");
}

#[test]
fn closing_tabs_from_the_list() {
    let mut s = four();
    s.keys("K ,");
    let close = Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
    s.app.handle_event(close.clone());
    s.draw();
    assert_eq!(s.app.tab_names(), ["a.docx", "b.docx", "c.docx"]);
    assert!(s.app.tab_list.is_some());
    // The tab one came from can go too; the last one stays.
    s.keys("a.do");
    s.app.handle_event(close.clone());
    assert_eq!(s.app.tab_names(), ["b.docx", "c.docx"]);
    s.app.handle_event(close.clone());
    s.draw();
    assert_eq!(s.app.tab_count(), 2, "nothing matches: nothing closes");
    s.keys("\x1b");
    s.keys(" ,");
    s.app.handle_event(close);
    s.draw();
    assert_eq!(s.app.tab_count(), 1);
    assert!(s.app.tab_list.is_none());
    s.keys(" ,");
    assert!(s
        .app
        .message
        .as_deref()
        .unwrap()
        .starts_with("Only one tab"));
}

#[test]
fn letters_reach_every_tab() {
    let name = |i| format!("a-rather-long-name-{i:02}");
    let mut s = Screen::with((0..9).map(|i| long(&name(i))).collect());
    s.keys(" bj");
    assert!(
        s.app.tab_list.is_some(),
        "the bar is too narrow for them all"
    );
    let row = s
        .rows()
        .into_iter()
        .find(|r| r.contains("f a-rather"))
        .unwrap();
    let wanted = row.split_whitespace().nth(1).unwrap().to_string();
    s.keys("f");
    assert_eq!(s.front(), wanted);
    let mut s = four();
    s.keys(" bj");
    assert!(s.app.tab_list.is_none() && s.rows()[0].contains("a a.docx"));
}

#[test]
fn closing_the_other_tabs() {
    let mut s = four();
    s.keys("J bo");
    assert_eq!(s.app.tab_names(), ["c.docx"]);
    s.keys(" bb bo");
    assert_eq!(s.app.tab_names(), ["c.docx"]);
}

#[test]
fn a_tab_stays_the_same_tab_through_links() {
    let dir = Folder::new("list_links");
    let a = dir.note("a.md", "[[b]]");
    dir.note("b.md", "text");
    let mut s = Screen::with(vec![long("x")]);
    s.app.open_path(&a, Goes::Front);
    s.settle();
    s.keys("]u\r");
    s.settle();
    assert_eq!(s.front(), "b.md");
    s.keys(" bb");
    assert_eq!(s.front(), "x.docx");
    s.keys(" bb");
    assert_eq!(s.front(), "b.md");
}

#[test]
fn the_review_sidebar_shows_whole_words() {
    use crate::document::Comment;
    let words = "Castellanos (2015) is not in the reference list. Add it, or cut the citation?";
    let mut noted = crate::layout::test_util::run("text");
    noted.meta.comments = vec![0];
    let paragraph = crate::document::DocumentElement::Paragraph { runs: vec![noted] };
    let mut d = doc(vec![paragraph]);
    d.comments = vec![Comment {
        author: "Ann".into(),
        text: words.into(),
        ..Comment::default()
    }];
    for width in 70..150 {
        let mut s = Screen::sized(width, 20);
        let tab = s
            .app
            .new_tab(d.clone(), Figures::default(), Startup::default());
        s.app.show_in_front(tab);
        s.keys("R");
        s.draw();
        // Long comments end in an ellipsis, but no line loses its last letter.
        let all: Vec<&str> = words.split(' ').collect();
        let shown = s.text();
        let cut = shown
            .split(|c: char| c.is_whitespace() || c == '│')
            .filter(|w| w.len() > 1 && !w.contains('…') && !all.contains(w))
            .find(|w| all.iter().any(|whole| whole.starts_with(w)));
        assert_eq!(cut, None, "at {width}\n{shown}");
    }
}

/// One paragraph with a footnote, a deletion, an insertion and a comment.
fn reviewed() -> Document {
    use crate::document::{Comment, Note, Revision, RevisionKind};
    use crate::layout::test_util::run;
    let change = |kind| {
        Some(Revision {
            kind,
            author: "Ann".into(),
            date: "2026-11-18T10:00:00Z".into(),
        })
    };
    let mut runs = vec![
        run("Start "),
        run("1"),
        run(" then "),
        run("old"),
        run("new"),
        run(" and "),
        run("doubtful"),
        run(" end."),
    ];
    runs[1].meta.note = Some(0);
    runs[3].meta.change = change(RevisionKind::Delete);
    runs[4].meta.change = change(RevisionKind::Insert);
    runs[6].meta.comments = vec![0];
    let mut d = doc(vec![crate::document::DocumentElement::Paragraph { runs }]);
    d.notes = vec![Note {
        kind: crate::document::NoteKind::Footnote,
        id: 1,
        number: 1,
        text: "A remark.".into(),
        runs: Vec::new(),
    }];
    d.comments = vec![Comment {
        author: "Bo".into(),
        text: "Is this so?".into(),
        ..Comment::default()
    }];
    d
}

#[test]
fn changes_comments_and_notes_are_read_together() {
    let mut s = Screen::sized(130, 30);
    let tab = s
        .app
        .new_tab(reviewed(), Figures::default(), Startup::default());
    s.app.show_in_front(tab);
    s.draw();

    // `]v` stops at each, and knows what it is.
    let mut seen = Vec::new();
    for _ in 0..4 {
        s.keys("]v");
        let tab = &s.app.tab;
        let (sel, _) = tab.reader.selected(&tab.layout).unwrap();
        seen.push(sel.target);
    }
    use crate::reader::review::Target::Review;
    use crate::vim::ReviewKind as K;
    assert_eq!(
        seen,
        [K::Note, K::Change, K::Change, K::Comment].map(Review)
    );
    s.keys("]v");
    assert!(s.text().contains("No more changes, comments or notes"));
    s.keys("[v");
    let tab = &s.app.tab;
    let (sel, _) = tab.reader.selected(&tab.layout).unwrap();
    assert_eq!(sel.target, Review(K::Change));

    // The sidebar opens on all of them, in the order of the text.
    s.keys("R");
    let shown = s.text();
    let at = |words: &str| {
        shown
            .find(words)
            .unwrap_or_else(|| panic!("{words}\n{shown}"))
    };
    assert!(at("¹ Footnote") < at("✎ Deleted · Ann · 18 Nov 2026"));
    assert!(at("✎ Deleted") < at("✎ Inserted"));
    assert!(at("✎ Inserted") < at("❝ Comment · Bo"));
    assert!(shown.contains("All 4"));

    // And so does the list, where the kind can be typed.
    s.keys("R fv");
    assert!(s.text().contains("Changes, comments and notes 4/4"));
    s.keys("inserted");
    assert!(s.text().contains("✎ Inserted  new") && !s.text().contains("✎ Deleted"));
}

#[test]
fn words_are_found_inside_files() {
    let dir = Folder::new("grep");
    dir.word("paper.docx");
    let note = |name: &str, text: &str| std::fs::write(dir.0.join(name), text).unwrap();
    let filler = "Some other paragraph.\n\n".repeat(40);
    note(
        "plumes.md",
        &format!("# Plumes\n\nA *mantle* plume.\n\n{filler}The **mantle** under a [plume](x.md) is hot.\n\n{filler}"),
    );
    note("crust.md", "# Crust\n\nNo mantle here.\n\nA plume there.\n");
    std::fs::create_dir_all(dir.0.join("sub")).unwrap();
    note("sub/deep.md", "mantle plume, deep\n");
    let mut s = library(&dir);
    s.keys(" fs");
    assert!(s.text().contains("Type words"), "{}", s.text());
    s.keys("mantle plu");
    s.settle();
    let text = s.text();
    assert!(text.contains("Search in files 3 in 2 files"), "{text}");
    assert!(!text.contains("crust.md"), "{text}");
    // Enter opens the file at that paragraph, with the words lit.
    let row = |s: &Screen, words: &str| {
        let rows = s.rows();
        let rows = rows
            .iter()
            .filter(|r| r.contains(".md  ") || r.contains(".md "));
        rows.take(3)
            .position(|r| r.contains(words))
            .unwrap_or_else(|| panic!("{words}\n{}", s.text()))
    };
    let down = row(&s, "is hot");
    s.keys("\x1b");
    s.keys(&"j".repeat(down));
    s.keys("\r");
    s.settle();
    assert_eq!(s.front(), "plumes.md");
    assert!(s.text().contains("The mantle under a plume is hot."));
    assert!(s.app.tab.reader.highlight);

    // The list comes back as it was; a file that is open is not opened again.
    s.keys(" fr");
    assert!(s.text().contains("3 in 2 files"), "{}", s.text());
    let up = s.app.tab_count();
    s.keys("gg");
    let first = row(&s, "A *mantle* plume");
    s.keys(&"j".repeat(first));
    s.keys("\r");
    s.settle();
    assert_eq!((s.app.tab_count(), s.front()), (up, "plumes.md".into()));
    assert!(s.text().contains("A mantle plume."), "{}", s.text());

    // This folder only, and more letters of the same word.
    s.keys(" fSmantle");
    s.settle();
    s.keys(" plume deep");
    s.settle();
    assert!(s.text().contains("1 in 1 file in"), "{}", s.text());
    s.keys("er");
    s.settle();
    assert!(s.text().contains("No matches"), "{}", s.text());
    assert!(!s.keys("\x1b\x1b"));
    assert_eq!(s.front(), "plumes.md");
}

#[test]
fn a_list_turns_into_the_others() {
    let dir = Folder::new("turns");
    let write = |name: &str, text: &str| std::fs::write(dir.0.join(name), text).unwrap();
    write("peas.md", "Sow in spring.\n");
    write("beans.md", "After the peas.\n");
    let mut s = library(&dir);
    s.keys(" ffpeas");
    s.settle();
    assert!(s.text().contains("Find 1/2"), "{}", s.text());
    // From names to what is inside, with what was typed, and back.
    s.keys("\x06");
    s.settle();
    assert!(s.text().contains("After the peas."), "{}", s.text());
    s.keys("\x06");
    s.settle();
    assert!(s.text().contains("Find 1/2"), "{}", s.text());
    // To conversations, and back to the documents that were listed.
    s.keys("\x14");
    assert!(s.text().contains("Conversations "), "{}", s.text());
    assert!(s.text().contains("> peas"), "{}", s.text());
    s.keys("\x06");
    assert!(s.text().contains("Search in conversations"), "{}", s.text());
    s.keys("\x14");
    s.settle();
    assert!(s.text().contains("After the peas."), "{}", s.text());
}

#[test]
fn a_note_lists_what_links_to_it() {
    let dir = Folder::new("backlinks");
    let filler = "Some other paragraph.\n\n".repeat(40);
    let dune = dir.note("Dune.md", "# Dune\n\nSand.\n");
    dir.note(
        "Sea.md",
        &format!("# Sea\n\n{filler}Near the [[dune|sand hill]] it is calm.\n\n{filler}"),
    );
    dir.note("deep/Wind.md", "It [moves](../Dune.md#top) dunes.\n");
    dir.note("Other.md", "Dune, but no link. `[[Dune]]`\n");
    let mut s = library(&dir);
    s.app.open_path(&dune, Goes::Front);
    s.settle();
    s.keys("gr");
    s.settle();
    let text = s.text();
    assert!(text.contains("Links to Dune.md 2 in 2 files"), "{text}");
    s.keys("calm");
    s.settle();
    assert!(s.text().contains("Links to Dune.md 1 in 1 file"));
    s.keys("\r");
    s.settle();
    assert_eq!(s.front(), "Sea.md");
    assert!(s.text().contains("Near the sand hill"), "{}", s.text());
    // The link is selected: Enter follows it back.
    s.keys("\r");
    s.settle();
    assert_eq!(s.front(), "Dune.md");
    // Nothing links here; and what is no note has no such list.
    s.app.open_path(&dir.0.join("Other.md"), Goes::Front);
    s.settle();
    s.keys("gr");
    s.settle();
    assert!(s.text().contains("No note links here"), "{}", s.text());
}

#[test]
fn a_tag_lists_the_notes_that_have_it() {
    let dir = Folder::new("tags");
    let one = dir.note("one.md", "---\ntags: [rock/old]\n---\nA #Rock here.\n");
    dir.note("two.md", "---\ntags:\n  - rock\n---\n# Two\n\nText.\n");
    dir.note("three.md", "Only #rocks and `#rock`.\n");
    let mut s = library(&dir);
    s.app.open_path(&one, Goes::Front);
    s.settle();
    // Those in the properties count once these are open.
    s.keys("]u\r");
    s.settle();
    let text = s.text();
    assert!(text.contains("Notes with #Rock 3 in 2 files"), "{text}");
    s.keys("- rock\r");
    s.settle();
    s.keys("\r");
    s.settle();
    // The properties that have it are open, and the tag in them leads on.
    assert_eq!(s.front(), "two.md");
    assert!(s.text().contains("- rock"), "{}", s.text());
    s.keys("]u\r");
    s.settle();
    assert!(s.text().contains("Notes with #rock 3"), "{}", s.text());
}

#[test]
fn a_link_in_a_closed_callout_is_the_one_selected() {
    let dir = Folder::new("closed_link");
    dir.note("b.md", "Here.\n");
    let text = "Top\n\n> [!note]- Closed\n> Words, then [[b]].\n\n[c](https://x.org)";
    let mut s = Screen::reading(&dir.note("a.md", text));
    s.keys("]u\r");
    s.settle();
    assert_eq!(s.front(), "b.md");
}

#[test]
fn words_found_in_a_comment_lead_to_what_it_is_about() {
    let mut s = Screen::with(vec![reviewed()]);
    let wanted = super::grep::Wanted {
        query: "this so".into(),
        about: None,
        text: "Is this so?".into(),
        nth: 0,
    };
    s.app.go_to_found(&wanted, true);
    s.draw();
    assert!(s.text().contains("In a comment here"));
    s.keys("\r");
    assert!(s.text().contains("Is this so?"), "{}", s.text());
}

#[test]
fn a_diagram_is_drawn_and_copied_as_its_code() {
    let dir = Folder::new("diagram");
    let code = "flowchart LR\n  A[Survey] --> B[Map]";
    let text = format!("Before\n\n```mermaid\n{code}\n```\n\nAfter");
    let mut s = Screen::reading(&dir.note("a.md", &text));
    assert!(s.text().contains("│ Survey │"), "{}", s.text());
    assert!(!s.text().contains("flowchart"), "{}", s.text());
    let l = &s.app.tab.layout;
    let at = |words: &str| {
        let block = l.blocks.iter().position(|b| b.text.contains(words));
        crate::layout::TextPos {
            block: block.unwrap(),
            ch: 3,
        }
    };
    let copied = crate::reader::select::text(l, at("Survey"), at("Survey"));
    assert_eq!(copied, code);

    s.keys(" um");
    assert!(s.text().contains("flowchart LR"), "{}", s.text());
    s.keys(":set diagrams\r");
    assert!(s.text().contains("│ Survey │"), "{}", s.text());
}

#[test]
fn the_tabs_of_last_time_open_again() {
    let dir = Folder::new("last");
    let mut s = Screen::reading(&dir.note("a.md", "# First"));
    for name in ["b.md", "c.md"] {
        let path = dir.note(name, "# Next");
        s.keys(&format!(":e {}\r", path.display()));
        s.settle();
    }
    s.keys("J");
    assert_eq!(s.front(), "b.md");
    let open = s.app.open_tabs();
    assert_eq!((open.files.len(), open.front), (3, 1));
    // Closed one after the other, they were all open when wodu ended.
    assert!(!s.keys("q"));
    assert!(!s.keys("q"));
    assert!(s.keys("q"));
    assert_eq!(s.app.closing, Some(open.clone()));

    // In the order they had, with the same one in front.
    let mut s = library(&dir);
    s.app.last_tabs = open.clone();
    s.keys(" ff");
    s.settle();
    assert!(
        s.text()
            .contains("Ctrl-r reopens the last 3 tabs: a.md, b.md, c.md"),
        "{}",
        s.text()
    );
    s.keys("\x12");
    s.settle();
    assert_eq!(s.app.open_tabs(), open);
    assert_eq!(s.front(), "b.md");

    // After what is open; a file that is gone is left out.
    std::fs::remove_file(&open.files[2]).unwrap();
    let mut s = Screen::reading(&dir.note("d.md", "# Other"));
    s.app.last_tabs = open;
    s.app.reopen_tabs();
    s.settle();
    let names = s.app.tab_names();
    assert_eq!(names, ["d.md", "a.md", "b.md"]);
    assert_eq!(s.front(), "b.md");
    // Closing one and reading on is not quitting.
    s.keys("qj");
    assert_eq!(s.app.closing, None);
}

#[test]
fn the_command_list_runs_what_is_chosen() {
    let mut s = Screen::with(vec![long("a"), sections()]);
    s.keys(":outl\r");
    assert!(s.app.cmdline.is_none());
    assert!(s.app.tab.outline_bar.is_some());
    s.keys("o:");
    assert!(s.rows().iter().any(|r| r.contains("Outline")), "run lately");
    s.keys("\x1b:headings\r");
    assert!(s.app.picker.is_some());
    s.keys("\x1b\x1b");
    // One that needs more is put on the line.
    s.keys(":by its path\r");
    assert_eq!(s.app.cmdline.as_ref().unwrap().edit.text, "edit ");
    // Keys that wait for another go on waiting.
    s.keys("\x1b:set a mark\ra");
    assert!(s.app.cmdline.is_none());
    s.keys(":marks\r");
    assert!(s.app.panel.is_some() || s.app.picker.is_some());
}

#[test]
fn lines_typed_before_are_above_the_list() {
    let up = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
    let down = KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
    let mut s = Screen::with(vec![long("a")]);
    s.keys(":set nu\r:");
    s.app.handle_event(Event::Key(down));
    s.app.handle_event(Event::Key(up));
    assert_eq!(s.app.cmdline.as_ref().unwrap().edit.text, "");
    s.app.handle_event(Event::Key(up));
    assert_eq!(s.app.cmdline.as_ref().unwrap().edit.text, "set nu");
}

#[test]
fn highlights_go_into_a_word_copy_as_comments() {
    let said = |s: &Screen| s.app.message.clone().unwrap_or_default();
    let folder = Folder::new("word_copy");
    let draft = folder.word("draft.docx");
    let before = std::fs::read(&draft).unwrap();
    let mut s = Screen::reading(&draft);
    let copy = folder.0.join("reviewed.docx");
    s.keys(&format!(":w {}\r", copy.display()));
    assert!(said(&s).starts_with("No highlights"), "{}", said(&s));
    assert!(!copy.exists());
    s.keys("cggvezaWhy so?\x1b\x1b");
    s.keys(&format!(":w {}\r", copy.display()));
    assert!(
        said(&s).starts_with("1 comment by ") && said(&s).ends_with("reviewed.docx"),
        "{}",
        said(&s)
    );
    assert!(!said(&s).contains("top"), "{}", said(&s));
    let read = crate::document::load_document(&copy, Default::default()).unwrap();
    let was = crate::document::load_document(&draft, Default::default()).unwrap();
    assert_eq!(read.comments.len(), was.comments.len() + 1);
    assert_eq!(read.comments.last().unwrap().text, "Why so?");
    // Not over a file that is there, and never over the document itself.
    s.keys(&format!(":w {}\r", copy.display()));
    assert!(said(&s).contains("E13"), "{}", said(&s));

    s.keys(&format!(":w! {}\r", draft.display()));
    assert!(said(&s).contains("the document itself"), "{}", said(&s));
    assert_eq!(std::fs::read(&draft).unwrap(), before);
    // A heading with its number, which is the reader's and not in the file.
    let numbered = folder.0.join("numbered.docx");
    std::fs::copy("tests/fixtures/comprehensive.docx", &numbered).unwrap();
    let mut s = Screen::reading(&numbered);
    s.keys("cggjjVzy\x1b");
    let texts: Vec<_> = s.app.tab.highlights.iter().map(|h| &h.text).collect();
    assert_eq!(texts, [&["1 Text Formatting"]]);
    s.keys(&format!(":w! {}\r", copy.display()));
    assert!(
        said(&s).starts_with("1 comment by ") && !said(&s).contains("top"),
        "{}",
        said(&s)
    );
    // A name alone is a file beside the document.
    s.keys(":w beside-the-draft.docx\r");
    assert!(
        folder.0.join("beside-the-draft.docx").exists(),
        "{}",
        said(&s)
    );
    // Only a Word document has such a copy.
    let mut s = Screen::reading(&folder.note("peas.md", "Peas"));
    s.keys(&format!(":w {}\r", folder.0.join("peas.docx").display()));
    assert!(said(&s).starts_with("Only a .docx"), "{}", said(&s));
}

#[test]
fn highlights_are_a_reply_to_the_answer_in_front() {
    use serde_json::json;
    let user = |text: &str| {
        json!({"type": "user", "timestamp": "2026-12-19T05:09:00.000Z", "cwd": "/work",
               "message": {"role": "user", "content": text}})
    };
    let says = |text: &str| {
        json!({"type": "assistant", "timestamp": "2026-12-19T05:12:00.000Z",
               "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
    };
    let filler = "Water them.\n\n".repeat(30);
    let said = [
        user("Which peas?"),
        says(&format!("Sugar peas climb.\n\n{filler}")),
        user("And beans?"),
        says("Runner beans climb too.\n\nBroad beans stand."),
    ];
    let folder = Folder::new("reply");
    let kept = folder.0.join("0a1b2c3d-reply.jsonl");
    let lines: String = said.iter().map(|v| format!("{v}\n")).collect();
    std::fs::write(&kept, lines).unwrap();
    let (document, _) = crate::claude::open(&kept).unwrap();
    let mut s = Screen::reading(&document);
    assert_eq!(
        s.app.reply().unwrap_err(),
        "No highlights yet: select text, then zy, or za for a note"
    );
    // Select `words` and type `keys`.
    let mark = |s: &mut Screen, words: &str, keys: &str| {
        let l = &s.app.tab.layout;
        let block = l.blocks.iter().position(|b| b.text.contains(words));
        let block = block.unwrap();
        let ch = l.blocks[block].text.find(words).unwrap();
        let at = |ch| l.screen_pos(crate::layout::TextPos { block, ch });
        let (from, to) = (at(ch), at(ch + words.len() - 1));
        s.app.tab.reader.mode = crate::reader::Mode::Visual {
            kind: crate::vim::VisualKind::Char,
            anchor: from,
        };
        s.app.tab.reader.cursor = to;
        s.keys(keys);
    };
    s.keys("gg");
    mark(&mut s, "Sugar peas", "zaWhich sort?\rAnd how high?\x1b");
    assert_eq!(
        s.app.reply().unwrap(),
        (
            "> Sugar peas\n\nWhich sort?\nAnd how high?\n\n".to_string(),
            1
        )
    );
    // At the newest answer, the one before it is not answered again.
    s.keys("G");
    assert_eq!(
        s.app.reply().unwrap_err(),
        "No highlights in this answer (1 in another)"
    );
    mark(&mut s, "Broad beans stand.", "zy");
    mark(&mut s, "Runner beans", "zy");
    assert_eq!(
        s.app.reply().unwrap(),
        ("> Runner beans\n\n> Broad beans stand.\n\n".to_string(), 2)
    );
    s.keys(" yh");
    let copied = s.app.message.clone().unwrap_or_default();
    assert_eq!(
        copied,
        "Copied a reply that quotes 2 passages: paste it to Claude"
    );
    // Any other document is answered whole.
    let mut s =
        Screen::reading(&folder.note("peas.md", "# Peas\n\nPeas climb.\n\n# Beans\n\nBeans too."));
    mark(&mut s, "Peas climb.", "zy");
    mark(&mut s, "Beans too.", "zaAll of them?\x1b");
    assert_eq!(
        s.app.reply().unwrap(),
        (
            "> Peas climb.\n\n> Beans too.\n\nAll of them?\n\n".to_string(),
            2
        )
    );
}

//! The interactive viewer: terminal setup, the event loop, and how keys,
//! mouse events and reader outcomes change the app.

#[cfg(test)]
mod app_tests;
mod colour;
mod command;
mod draw;
mod figures;
mod finder;
mod follow;
mod grep;
mod highlighting;
mod listbox;
mod noninteractive;
mod open;
mod outline;
mod palette;
mod picker;
mod review;
mod tab;
mod tablist;

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use arboard::Clipboard;
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    tty::IsTty,
};
use ratatui::{
    backend::{Backend, CrosstermBackend},
    layout::Rect,
    Terminal,
};

use crate::{
    config::Config,
    document::*,
    keymap::{Action, KeyBinding, Keymap, KeymapPreset},
    layout::{DocLayout, LayoutOptions, Pos, Query, TextPos},
    reader::{select, Mode, Outcome, ReaderState},
    state::{DocumentState, StateManager, Tabs},
    vim::{
        hints, Command, Feed, LeaderCmd, Motion, PendingKind, Scroll, TextObject, VimParser,
        YankTarget,
    },
    widgets::Panel,
    Cli,
};
use command::CmdLine;
use figures::Figures;
use finder::{Finder, Scope};
use open::{Goes, Opener};
use tab::{DocTab, Look};

/// The file in front is looked at this often, to read it again when it
/// changed.
const LOOK_EVERY: Duration = Duration::from_millis(900);

/// What a second `y` right after the first copies.
#[derive(Debug)]
enum SecondY {
    /// The selected item again, a comment without its author.
    Item,
    /// This text: the paragraph the selection ended in.
    Paragraph(String),
}

/// Length of an animated page move.
const ANIMATION: Duration = Duration::from_millis(100);

/// A page move being animated from `from` to the reader's `top`.
#[derive(Debug, Clone, Copy)]
struct Animation {
    from: usize,
    start: Instant,
}

/// What to do once the first layout exists.
#[derive(Default)]
struct Startup {
    saved: Option<DocumentState>,
    search: Option<String>,
    page: Option<usize>,
    outline: bool,
    /// The heading or block a link named.
    place: Option<String>,
    /// The paragraph a search inside files found.
    found: Option<grep::Wanted>,
}

pub struct App {
    /// The document in front, and those left and right of it.
    tab: DocTab,
    before: Vec<DocTab>,
    after: Vec<DocTab>,
    /// The tabs closed since wodu started, the last one last, and those of
    /// them that are loading again.
    closed: Vec<tab::Closed>,
    coming_back: Vec<tab::Closed>,
    /// Where the tab bar was drawn last (no rows with one tab), and the
    /// columns of each name in it.
    tab_bar: Rect,
    tab_cells: Vec<(u16, u16, usize)>,
    /// Each tab shows a letter, waiting for one (`Space b j`).
    tab_letters: bool,
    opener: Opener,
    /// Read and save reading positions at all (not in tests).
    persist: bool,
    /// The tabs open when the first of those closed in a row was closed.
    closing: Option<Tabs>,
    /// The tabs of last time, where nothing is kept on disk.
    last_tabs: Tabs,
    /// Open documents where they were left.
    restore: bool,
    default_review: crate::document::view::ViewMode,
    scrolloff: u16,
    image_options: ImageOptions,
    /// How the terminal draws pictures, once asked.
    graphics: Option<ratatui_image::picker::Picker>,
    /// When the file in front was last looked at, and a change seen then.
    looked_at: Instant,
    changed: Option<tab::Stamp>,
    /// Something else may have written on the screen: draw it all again.
    repaint: bool,
    /// A leader-menu list (`Space f h`, ...).
    picker: Option<picker::Picker>,
    /// The list of open tabs (`Space ,`).
    tab_list: Option<tablist::TabList>,
    /// The seats given to tabs, and the times one came to the front.
    seats: u64,
    fronted: u64,
    /// The file finder (`Space f f`).
    finder: Option<Finder>,
    /// Searching inside files (`Space f s`), and the last one closed.
    grep: Option<grep::Grep>,
    last_grep: Option<grep::Grep>,
    /// The files it found before, by where it looked, and where last.
    found: HashMap<Scope, Vec<crate::finder::rank::Entry>>,
    last_scope: Scope,
    /// Where documents were looked for before `Ctrl-t` turned to conversations.
    documents: Scope,
    library: crate::config::LibraryConfig,
    parser: VimParser,
    keymap: Keymap,
    custom: HashMap<KeyBinding, Action>,
    vim: bool,
    show_help: bool,
    /// Lines the help list is scrolled by, on short screens.
    help_scroll: u16,
    clipboard: Option<Clipboard>,
    message: Option<String>,
    /// `message` is an error (drawn in red).
    message_is_error: bool,
    pending: String,
    color: bool,
    /// `:set number`, `:set relativenumber`.
    pub(super) number: bool,
    /// Equations as LaTeX.
    latex: bool,
    /// Mermaid diagrams drawn.
    diagrams: bool,
    pub(super) relative_number: bool,
    /// Dark or light terminal (`:set background`).
    pub(super) background: crate::theme::Background,
    max_width: Option<u16>,
    /// The text width before `Space u w` made it full, to go back to.
    full_width_from: Option<u16>,
    smooth_scroll: bool,
    /// Figures are drawn (`--images`, `:set images`).
    images: bool,
    /// Where the text was drawn last (for mouse clicks).
    text_area: Rect,
    /// The `:` line being typed.
    cmdline: Option<CmdLine>,
    cmd_history: Vec<String>,
    /// Commands chosen from the list above it, the last one first.
    recent_commands: Vec<String>,
    /// The note of a highlight being written.
    note: Option<highlighting::NoteBox>,
    /// The highlight that another `dd` removes with its note.
    deleting: Option<u64>,
    /// A list shown until the next key (`:marks`, `:set`).
    panel: Option<Panel>,
    which_key: bool,
    which_key_delay: Duration,
    /// When the pending key sequence started waiting, for which-key.
    pending_since: Option<Instant>,
    /// The `y` that just copied, for a second one to make it `yy`.
    last_y: Option<(Instant, SecondY)>,
    /// The which-key panel is showing.
    show_hints: bool,
}

impl App {
    /// The viewer with no document yet.
    pub fn new(cli: &Cli, config: &Config) -> Self {
        let scrolloff = config.display.scrolloff();
        let vim = config.preset() == KeymapPreset::Vim;
        let review = config.display.review();
        Self {
            tab: DocTab::blank(ReaderState::reader(scrolloff, vim), review),
            before: Vec::new(),
            after: Vec::new(),
            closed: Vec::new(),
            coming_back: Vec::new(),
            tab_bar: Rect::default(),
            tab_cells: Vec::new(),
            tab_letters: false,
            opener: Opener::default(),
            persist: true,
            closing: None,
            last_tabs: Tabs::default(),
            restore: cli.restore_position || config.display.restore_position(),
            default_review: review,
            scrolloff,
            image_options: cli.image_options(),
            graphics: None,
            looked_at: Instant::now(),
            changed: None,
            repaint: false,
            picker: None,
            tab_list: None,
            seats: 0,
            fronted: 0,
            finder: None,
            grep: None,
            last_grep: None,
            found: HashMap::new(),
            last_scope: Scope::Library,
            documents: Scope::Library,
            library: config.library.clone(),
            parser: VimParser::default(),
            keymap: config.build_keymap(),
            custom: config.custom_bindings(),
            vim,
            show_help: false,
            help_scroll: 0,
            clipboard: Clipboard::new().ok(),
            message: None,
            message_is_error: false,
            pending: String::new(),
            color: cli.color || config.display.color(),
            number: config.display.number,
            latex: config.display.latex,
            diagrams: config.display.diagrams(),
            relative_number: config.display.relative_number,
            background: crate::theme::background(config.display.background.as_deref()),
            max_width: match config.display.max_width {
                None => Some(100),
                Some(w) => (w > 0).then_some(w),
            },
            full_width_from: None,
            smooth_scroll: config.display.smooth_scroll(),
            images: cli.images,
            text_area: Rect::default(),
            cmdline: None,
            cmd_history: Vec::new(),
            recent_commands: Vec::new(),
            note: None,
            deleting: None,
            panel: None,
            which_key: config.display.which_key(),
            which_key_delay: Duration::from_millis(config.display.which_key_delay()),
            pending_since: None,
            last_y: None,
            show_hints: false,
        }
    }

    fn new_reader(&self) -> ReaderState {
        ReaderState::reader(self.scrolloff, self.vim)
    }

    fn look(&self) -> Look {
        Look {
            color: self.color,
            background: self.background,
            images: self.images,
            latex: self.latex,
            diagrams: self.diagrams,
        }
    }

    /// Rebuild the layout when the text area changes size, folds change, or
    /// an option that changes the layout was set.
    fn ensure_layout(&mut self, text: Rect) {
        let key = (text.width, text.height);
        let stale = key != self.tab.layout_key
            || self.tab.layout.is_empty()
            || self.tab.look != Some(self.look())
            || self.tab.reader.refold
            || self.tab.relayout_needed;
        if !stale {
            return;
        }
        self.tab.layout_key = key;
        self.tab.look = Some(self.look());
        let fresh = self.tab.figures.is_loaded() && self.tab.figures.suit(self.background);
        if self.images && !fresh && !self.tab.blank {
            let graphics = self.graphics();
            self.tab.figures = Figures::decode(&self.tab.document, graphics, self.background);
        }
        let refold = std::mem::take(&mut self.tab.reader.refold);
        self.tab.relayout_needed = false;
        let new = self.build_layout(text);
        if self.tab.layout.is_empty() {
            self.tab.reader.set_height(&new, text.height);
        } else {
            self.tab.reader.height = text.height.max(1);
            if refold {
                self.tab.reader.refolded(&self.tab.layout, &new);
            } else {
                self.tab.reader.relayout(&self.tab.layout, &new);
            }
        }
        self.tab.layout = new;
        self.tab.figures.fit(&self.tab.layout);
        self.tab.anim = None;
        if let Some(startup) = self.tab.startup.take() {
            self.apply_startup(startup);
        }
    }

    fn build_layout(&self, text: Rect) -> DocLayout {
        let opts = LayoutOptions {
            color: self.color,
            background: self.background,
            figure_rows: if self.images {
                self.tab.figures.rows(text.width, text.height)
            } else {
                HashMap::new()
            },
            cell_pictures: if self.images {
                self.tab.figures.in_cells()
            } else {
                HashMap::new()
            },
            tallest: figures::tallest(text.height),
            latex: self.latex,
            diagrams: self.diagrams,
            folds: self.tab.reader.folds.iter().copied().collect(),
        };
        let mut layout = DocLayout::build(&self.tab.document, text.width, &opts);
        layout.set_own(&self.tab.highlights);
        layout
    }

    /// Apply a fold change or option change right away, so the next key in
    /// the same batch sees the new layout.
    fn sync_layout(&mut self) {
        let stale =
            self.tab.reader.refold || self.tab.relayout_needed || self.tab.startup.is_some();
        if stale && self.text_area.width > 0 {
            self.ensure_layout(self.text_area);
        }
    }

    fn apply_startup(&mut self, s: Startup) {
        let saved = s.saved.map(|saved| self.tab.relocated(saved));
        if let Some(saved) = &saved {
            let folds = saved.folds.iter().copied().collect();
            if self.tab.reader.folds != folds {
                self.tab.reader.folds = folds;
                let text = Rect::new(0, 0, self.tab.layout_key.0, self.tab.layout_key.1);
                self.tab.layout = self.build_layout(text);
                self.tab.figures.fit(&self.tab.layout);
            }
            if self.cmd_history.is_empty() {
                self.cmd_history = saved.command_history.clone();
            }
        }
        self.load_highlights();
        let l = &self.tab.layout;
        // Start on the first character of text, not on a heading marker.
        self.tab.reader.goto_text(l, TextPos::default(), false);
        if let Some(saved) = saved {
            if let Some(pos) = saved.pos {
                self.tab.reader.goto_text(l, pos, false);
                if let Some(top) = saved.top_pos {
                    self.tab.reader.top = l.screen_pos(top).line.min(self.tab.reader.cursor.line);
                    self.tab.reader.goto_text(l, pos, false);
                }
            } else if let Some(&line) = l.element_first_line.get(saved.scroll_offset) {
                self.tab
                    .reader
                    .goto_text(l, l.text_pos(Pos { line, col: 0 }), false);
            }
            self.tab.reader.marks.map = saved.marks;
            self.tab.reader.search.history = saved.search_history;
            if !saved.last_search.is_empty() {
                self.tab
                    .reader
                    .search
                    .set_query(l, Query::new(&saved.last_search));
                self.tab.reader.highlight = false;
            }
        }
        if let Some(page) = s.page {
            let element = page.saturating_sub(1) * 10;
            let line = l
                .element_first_line
                .get(element)
                .copied()
                .unwrap_or(l.last_line());
            self.tab
                .reader
                .goto_text(l, l.text_pos(Pos { line, col: 0 }), false);
        }
        if let Some(q) = s.search {
            self.tab.reader.search.push_history(&q);
            self.tab.reader.search.set_query(l, Query::new(&q));
            self.tab.reader.search.forward = true;
            self.tab.reader.goto_text(l, TextPos::default(), false);
            let outcome = self.tab.reader.apply(
                l,
                Command::SearchNext {
                    reverse: false,
                    count: None,
                },
            );
            self.handle_outcome(outcome);
        }
        if s.outline {
            self.focus_outline();
        }
        if let Some(place) = s.place {
            self.goto_place(&place, false);
        }
        if let Some(found) = s.found {
            self.go_to_found(&found, false);
        }
    }

    /// The first line drawn: the reader's `top`, or a step of a page animation.
    fn display_top(&self) -> usize {
        match self.tab.anim {
            Some(a) => {
                let t = a.start.elapsed().as_secs_f32() / ANIMATION.as_secs_f32();
                interpolate(a.from, self.tab.reader.top, t)
            }
            None => self.tab.reader.top,
        }
    }

    /// Ends a finished animation; true while one is running.
    fn animating(&mut self) -> bool {
        if let Some(a) = self.tab.anim {
            if a.start.elapsed() >= ANIMATION {
                self.tab.anim = None;
            }
        }
        self.tab.anim.is_some()
    }

    /// Handle one event; true means quit.
    fn handle_event(&mut self, event: Event) -> bool {
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Press => self.handle_key(key),
            Event::Mouse(mouse) => {
                self.handle_mouse(mouse);
                false
            }
            _ => false,
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> bool {
        let second = self.last_y.take().filter(|(at, _)| {
            key.code == KeyCode::Char('y')
                && key.modifiers.is_empty()
                && at.elapsed() < crate::vim::Y_TIMEOUT
        });
        let quit = match second {
            Some((_, second)) => self.handle_outcome(match second {
                SecondY::Item => Outcome::App(Command::YankItem { comment: true }),
                SecondY::Paragraph(text) => Outcome::Yank(text),
            }),
            None => self.handle_key_inner(key),
        };
        self.sync_layout();
        self.update_hint_timer();
        quit
    }

    fn handle_key_inner(&mut self, key: KeyEvent) -> bool {
        self.tab.anim = None;
        self.show_hints = false;
        if std::mem::take(&mut self.tab_letters) {
            self.message = None;
            if let KeyCode::Char(c) = key.code {
                self.tab_letter(c);
            }
            return false;
        }
        if self.show_help {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Char('j') | KeyCode::Down => self.help_scroll += 1,
                KeyCode::Char('k') | KeyCode::Up => {
                    self.help_scroll = self.help_scroll.saturating_sub(1)
                }
                KeyCode::Char('d') if ctrl => self.help_scroll += 10,
                KeyCode::Char('u') if ctrl => {
                    self.help_scroll = self.help_scroll.saturating_sub(10)
                }
                _ => {
                    self.show_help = false;
                    self.help_scroll = 0;
                }
            }
            return false;
        }
        if self.panel.take().is_some() {
            return false;
        }
        if self.note.is_some() {
            self.note_key(key);
            return false;
        }
        if self.picker.is_some() {
            self.picker_key(key);
            return false;
        }
        if self.finder.is_some() {
            return self.finder_key(key);
        }
        if self.grep.is_some() {
            return self.grep_key(key);
        }
        if self.tab_list.is_some() {
            self.tab_list_key(key);
            return false;
        }
        if self.tab.popup.is_some() {
            self.popup_key(key);
            return false;
        }
        if self.outline_focused() && self.outline_key(key) {
            return false;
        }
        if self.cmdline.is_some() {
            return self.cmdline_key(key);
        }
        self.message = None;
        if self.tab.sidebar.as_ref().is_some_and(|s| s.focused) {
            return self.sidebar_key(key);
        }
        self.message_is_error = false;
        let outcome = if self.tab.reader.mode == Mode::Prompt {
            self.tab.reader.prompt_key(&self.tab.layout, key)
        } else if self.tab.reader.mode == Mode::Label {
            self.tab.reader.label_key(&self.tab.layout, key)
        } else if self.vim {
            match self.custom.get(&binding(key)).copied() {
                Some(action) if self.parser.is_idle() => self.run_action(action),
                _ => return self.vim_key(key),
            }
        } else {
            match self.keymap.get_action(&binding(key)) {
                Some(action) => self.run_action(action),
                None => Outcome::None,
            }
        };
        self.handle_outcome(outcome)
    }

    /// What another `y` right after `cmd` copies: the comment alone, or the
    /// whole paragraph the selection ends in.
    fn second_y(&self, cmd: Command) -> Option<SecondY> {
        match cmd {
            Command::YankItem { comment: false } => Some(SecondY::Item),
            Command::Yank {
                target: YankTarget::Selection,
                ..
            } => {
                let l = &self.tab.layout;
                let at = l.text_pos(self.tab.reader.cursor);
                let paragraph = TextObject::Paragraph { around: false };
                let (a, b) = select::object_range(l, at, paragraph)?;
                Some(SecondY::Paragraph(select::text(l, a, b)))
            }
            _ => None,
        }
    }

    /// A key of the vim preset, whatever the user has bound it to; true
    /// means quit.
    pub(super) fn vim_key(&mut self, key: KeyEvent) -> bool {
        let outcome = match self.parser.feed(key, self.key_mode()) {
            Feed::Pending(keys) => {
                self.pending = keys;
                return false;
            }
            Feed::Command(cmd) => {
                self.pending.clear();
                // Read before `cmd` ends the selection.
                self.last_y = self.second_y(cmd).map(|second| (Instant::now(), second));
                let cmd = self.for_highlight(cmd);
                if cmd != Command::DeleteHighlight {
                    self.deleting = None;
                }
                let outcome = self.tab.reader.apply(&self.tab.layout, cmd);
                // At the end of this document's jumps, or in one with no text
                // to jump in: on to the next document.
                let ended = matches!(outcome, Outcome::Message(_)) || self.tab.layout.is_empty();
                let back = match cmd {
                    Command::JumpOlder { .. } if ended => Some(true),
                    Command::JumpNewer { .. } if ended => Some(false),
                    _ => None,
                };
                match back {
                    Some(back) if self.step_visited(back) => Outcome::None,
                    _ => outcome,
                }
            }
            Feed::Ignored => {
                self.pending.clear();
                Outcome::None
            }
        };
        self.handle_outcome(outcome)
    }

    /// A single-key action from a legacy preset or `[keymap.custom]`.
    fn run_action(&mut self, action: Action) -> Outcome {
        let cmd = match action {
            Action::ScrollUp => scroll(Scroll::LineUp),
            Action::ScrollDown => scroll(Scroll::LineDown),
            Action::PageUp => scroll(Scroll::PageUp),
            Action::PageDown => scroll(Scroll::PageDown),
            Action::HalfPageUp => scroll(Scroll::HalfUp),
            Action::HalfPageDown => scroll(Scroll::HalfDown),
            Action::GotoStart => Command::Move {
                motion: Motion::FileStart,
                count: None,
            },
            Action::GotoEnd => Command::Move {
                motion: Motion::FileEnd,
                count: None,
            },
            Action::ToggleOutline => Command::ToggleOutline,
            Action::EnterSearch => Command::StartSearch { forward: true },
            Action::ToggleHelp => Command::ToggleHelp,
            Action::ToggleSearchState => Command::ClearHighlight,
            Action::SearchNext => Command::SearchNext {
                reverse: false,
                count: None,
            },
            Action::SearchPrevious => Command::SearchNext {
                reverse: true,
                count: None,
            },
            Action::Copy => Command::CopyDocument,
            Action::Quit => Command::Quit,
            Action::Escape => Command::Escape,
            Action::NextTab => Command::Leader(LeaderCmd::NextTab),
            Action::PreviousTab => Command::Leader(LeaderCmd::PreviousTab),
            Action::FindFile => Command::Leader(LeaderCmd::FindFile),
            Action::FindInFolder => Command::Leader(LeaderCmd::FindInFolder),
            Action::OutlineSelect | Action::SearchDeleteChar | Action::SearchSubmit => {
                return Outcome::None
            }
        };
        self.tab.reader.apply(&self.tab.layout, cmd)
    }

    /// Act on a reader outcome; true means quit.
    fn handle_outcome(&mut self, outcome: Outcome) -> bool {
        if outcome != Outcome::Quit {
            self.closing = None;
        }
        match outcome {
            Outcome::None => {}
            Outcome::Quit => {
                if self.closing.is_none() {
                    self.closing = Some(self.open_tabs());
                }
                return self.close_tab();
            }
            Outcome::Yank(text) => {
                let what = match text.lines().count() {
                    0 | 1 => format!("{} characters yanked", text.chars().count()),
                    n => format!("{n} lines yanked"),
                };
                self.message = Some(match self.copy(&text) {
                    Ok(()) => what,
                    Err(e) => e,
                });
            }
            Outcome::Message(m) => self.message = Some(m),
            Outcome::OpenOutline => self.toggle_outline(),
            Outcome::ToggleHelp => self.show_help = !self.show_help,
            Outcome::CopyDocument => {
                use crate::document::view::{view, with_notes, ViewMode};
                let final_text = with_notes(view(&self.tab.source, ViewMode::Final));
                let text = crate::export::format_as_text(&final_text);
                self.message = Some(match self.copy(&text) {
                    Ok(()) => "Copied the document to the clipboard".into(),
                    Err(e) => e,
                });
            }
            Outcome::CommandLine => self.open_cmdline(""),
            Outcome::App(cmd) => self.app_command(cmd),
            Outcome::Animate { from_top } => {
                if self.smooth_scroll {
                    self.tab.anim = Some(Animation {
                        from: from_top,
                        start: Instant::now(),
                    });
                }
            }
        }
        false
    }

    /// Copy to the system clipboard, falling back to the terminal (OSC 52).
    fn copy(&mut self, text: &str) -> Result<(), String> {
        if let Some(clipboard) = &mut self.clipboard {
            if clipboard.set_text(text.to_string()).is_ok() {
                return Ok(());
            }
        }
        let seq = format!("\x1b]52;c;{}\x07", base64(text.as_bytes()));
        let mut out = io::stdout();
        out.write_all(seq.as_bytes())
            .and_then(|_| out.flush())
            .map_err(|_| "Clipboard not available".to_string())
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) {
        if !matches!(mouse.kind, MouseEventKind::Moved) {
            self.last_y = None;
        }
        self.tab.anim = None;
        let choosing = self.picker.is_some()
            || self.finder.is_some()
            || self.grep.is_some()
            || self.tab_list.is_some()
            || self.note.is_some();
        if self.cmdline.is_some() || self.tab.reader.mode == Mode::Label || choosing {
            return;
        }
        // The mouse reports every move too.
        if matches!(mouse.kind, MouseEventKind::Down(_)) && self.tab_letters {
            self.tab_letters = false;
            self.message = None;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            if let Some(i) = self.tab_at(mouse.column, mouse.row) {
                return self.go_to_tab(i);
            }
        }
        if self.over_outline(mouse.column, mouse.row) {
            return match mouse.kind {
                MouseEventKind::ScrollUp => self.outline_wheel(-1),
                MouseEventKind::ScrollDown => self.outline_wheel(1),
                MouseEventKind::Down(MouseButton::Left) => self.outline_click(mouse.row),
                _ => {}
            };
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                self.tab
                    .reader
                    .apply(&self.tab.layout, scroll_n(Scroll::LineUp, 3));
            }
            MouseEventKind::ScrollDown => {
                self.tab
                    .reader
                    .apply(&self.tab.layout, scroll_n(Scroll::LineDown, 3));
            }
            MouseEventKind::Down(MouseButton::Left)
                if self.sidebar_click(mouse.column, mouse.row) => {}
            MouseEventKind::Down(MouseButton::Left) => {
                self.tab.popup = None;
                if let Some(p) = self.mouse_pos(mouse) {
                    self.tab.reader.click(&self.tab.layout, p);
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(p) = self.mouse_pos(mouse) {
                    self.tab.reader.drag(&self.tab.layout, p);
                }
            }
            _ => {}
        }
    }

    /// Layout position under the mouse, if it is over the text.
    fn mouse_pos(&self, mouse: MouseEvent) -> Option<Pos> {
        let a = self.text_area;
        if mouse.row < a.y || mouse.row >= a.y + a.height || self.tab.layout.is_empty() {
            return None;
        }
        let line = self.tab.reader.top + (mouse.row - a.y) as usize;
        if line > self.tab.layout.last_line() {
            return None;
        }
        Some(Pos {
            line,
            col: mouse.column.saturating_sub(a.x),
        })
    }

    /// The key table the reader's mode reads keys with.
    fn key_mode(&self) -> crate::vim::KeyMode {
        use crate::vim::KeyMode;
        match self.tab.reader.mode {
            Mode::Visual { .. } => KeyMode::Visual,
            Mode::Normal => KeyMode::Normal,
            _ => KeyMode::Cursor,
        }
    }

    /// Start or stop the which-key timer after a key.
    fn update_hint_timer(&mut self) {
        let waiting = self.vim
            && self.which_key
            && !self.outline_focused()
            && self.parser.pending_kind().is_some_and(has_hints);
        if !waiting {
            self.pending_since = None;
            self.show_hints = false;
        } else if self.pending_since.is_none() {
            self.pending_since = Some(Instant::now());
        }
    }

    /// Time left before the which-key panel opens, if it is due.
    fn hint_wait(&self) -> Option<Duration> {
        match self.pending_since {
            Some(since) if !self.show_hints => {
                Some(self.which_key_delay.saturating_sub(since.elapsed()))
            }
            _ => None,
        }
    }

    /// The which-key panel for the keys waiting now.
    fn hints_panel(&self) -> Option<Panel> {
        let kind = self.parser.pending_kind()?;
        let mut entries: Vec<(String, String)> = Vec::new();
        if matches!(kind, PendingKind::Mark | PendingKind::Quote { .. }) {
            let l = &self.tab.layout;
            let mut marks: Vec<_> = self.tab.reader.marks.map.iter().collect();
            marks.sort();
            for (c, t) in marks {
                entries.push((
                    c.to_string(),
                    command::line_preview(l, l.screen_pos(*t).line),
                ));
            }
            if let (PendingKind::Quote { .. }, Some(t)) = (kind, self.tab.reader.marks.last_jump) {
                entries.push(("'".into(), command::line_preview(l, l.screen_pos(t).line)));
            }
        }
        entries.extend(
            hints::hints(kind, self.key_mode())
                .iter()
                .map(|h| (h.keys.to_string(), h.desc.to_string())),
        );
        (!entries.is_empty()).then(|| Panel {
            title: self.pending.clone(),
            entries,
        })
    }

    fn load_state(&self, path: &Path) -> Option<DocumentState> {
        if !self.persist {
            return None;
        }
        StateManager::load().ok()?.get_state(path)
    }

    /// Count that a document was opened, for the finder (errors are ignored).
    fn count_opening(&self, path: &Path) {
        if !self.persist || crate::piped::is_piped(path) {
            return;
        }
        // A state file that cannot be read is left as it is.
        if let Ok(mut manager) = StateManager::load() {
            manager.count_opening(path, std::time::SystemTime::now());
            let _ = manager.save();
        }
    }

    /// Save where the reader is in `tabs` for next time (errors are ignored).
    fn save_tabs(&self, tabs: &[&DocTab]) {
        let tabs = tabs.iter().copied();
        let places = self.places(tabs);
        Kept {
            places,
            ..Kept::default()
        }
        .save();
    }

    /// What to keep when wodu ends now.
    fn kept(&self) -> Kept {
        if !self.persist {
            return Kept::default();
        }
        Kept {
            places: self.places(self.tabs()),
            // Those closed one after the other to quit count as open.
            tabs: self.closing.clone().unwrap_or_else(|| self.open_tabs()),
        }
    }

    /// Where the reader is in each of `tabs`.
    fn places<'a>(&self, tabs: impl Iterator<Item = &'a DocTab>) -> Vec<(PathBuf, DocumentState)> {
        if !self.persist {
            return Vec::new();
        }
        tabs.filter(|t| !crate::piped::is_piped(t.path()))
            .filter_map(|t| Some((t.path().to_path_buf(), t.saved_state(&self.cmd_history)?)))
            .collect()
    }

    /// Show the first document and load the others named with it.
    fn start_with(&mut self, document: Document, rest: &[PathBuf], failed: &[String], cli: &Cli) {
        let figures = if self.images {
            Figures::decode(&document, self.graphics(), self.background)
        } else {
            Figures::default()
        };
        let startup = Startup {
            saved: None,
            search: cli.search.clone(),
            page: cli.page,
            outline: cli.outline,
            place: cli.place.clone(),
            found: None,
        };
        self.message = crate::document::convert::notice(Path::new(&document.metadata.file_path));
        let mut tab = self.new_tab(document, figures, startup);
        self.count_opening(tab.path());
        tab.stamp = tab::stamp(tab.path());
        self.show_in_front(tab);
        for text in failed {
            self.also_error(text.clone());
        }
        for (i, path) in rest.iter().enumerate() {
            self.open_path(path, Goes::Behind(i));
        }
    }

    /// Take what other threads have finished; true when the screen changed.
    fn tick(&mut self) -> bool {
        self.tick_note();
        let loaded = self.take_loaded();
        self.repaint |= loaded;
        self.look_at_file();
        loaded | self.tick_finder() | self.tick_grep()
    }

    /// Other threads are at work: look in on them often.
    fn busy(&self) -> bool {
        self.opener.is_loading()
            || self.finder.as_ref().is_some_and(Finder::reading)
            || self.grep.as_ref().is_some_and(grep::Grep::reading)
    }
}

/// What the viewer starts with.
pub enum Opening {
    /// The first document that could be read, the files after it, and why
    /// others could not be read.
    Documents {
        first: Box<Document>,
        rest: Vec<PathBuf>,
        failed: Vec<String>,
    },
    /// The file finder, on this folder or (None) the library.
    Finder(Option<PathBuf>),
    /// The conversations with Claude Code.
    Conversations,
    /// The tabs of last time.
    LastTabs,
}

pub async fn run_viewer(opening: Opening, cli: &Cli, config: &Config) -> Result<()> {
    if !cli.force_ui && !IsTty::is_tty(&io::stdout()) {
        let Opening::Documents {
            first: document,
            rest,
            failed,
        } = opening
        else {
            anyhow::bail!("Please provide a document file to view");
        };
        for note in &failed {
            eprintln!("wodu: {note}");
        }
        let read = |d: &Document| review::derive(d, crate::document::view::ViewMode::Final);
        noninteractive::run_non_interactive(read(&document), cli).await?;
        let mut unread = failed.len();
        for path in rest {
            match load_document(&path, cli.image_options()) {
                Ok(document) => {
                    noninteractive::run_non_interactive(read(&document), cli).await?;
                }
                Err(e) => {
                    eprintln!("wodu: {}: {e}", path.display());
                    unread += 1;
                }
            }
        }
        if unread > 0 {
            anyhow::bail!("{unread} of the files could not be read");
        }
        return Ok(());
    }

    // What a thread says when it comes to grief over a file would be written
    // across the page.
    let say = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().name() == Some("main") {
            say(info);
        }
    }));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new(cli, config);
    match opening {
        Opening::Documents {
            first,
            rest,
            failed,
        } => app.start_with(*first, &rest, &failed, cli),
        Opening::Finder(folder) => {
            let folder = folder.map(|f| Scope::Folder(open::absolute(&f)));
            app.open_finder(folder.unwrap_or(Scope::Library));
        }
        Opening::Conversations => app.open_finder(Scope::Conversations),
        Opening::LastTabs => app.reopen_tabs(),
    }
    let kept = Arc::new(Mutex::new(app.kept()));
    #[cfg(unix)]
    keep_when_ended(kept.clone());
    let res = run_app(&mut terminal, &mut app, &kept);
    app.kept().save();

    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    if let Err(err) = res {
        println!("{err:?}");
    }
    Ok(())
}

/// Draw, then wait for input; every event already waiting is handled before
/// the next frame, so a held key never queues up frames.
/// What is kept on disk for the next time.
#[derive(Default)]
struct Kept {
    places: Vec<(PathBuf, DocumentState)>,
    tabs: Tabs,
}

impl Kept {
    fn save(self) {
        if self.places.is_empty() && self.tabs.files.len() < 2 {
            return;
        }
        let mut manager = StateManager::load().unwrap_or_default();
        for (path, state) in self.places {
            manager.set_state(&path, state);
        }
        // One document is soon found again: the tabs before it are not lost.
        if self.tabs.files.len() > 1 {
            manager.last_tabs = self.tabs;
        }
        let _ = manager.save();
    }
}

/// Keep `kept`, and end, when the terminal window is closed or wodu is told
/// to end. On a thread of its own: reading keys never returns once the window
/// is gone.
#[cfg(unix)]
fn keep_when_ended(kept: Arc<Mutex<Kept>>) {
    use signal_hook::consts::{SIGHUP, SIGTERM};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGHUP, SIGTERM]) else {
        return;
    };
    std::thread::spawn(move || {
        let Some(signal) = signals.forever().next() else {
            return;
        };
        if let Ok(mut kept) = kept.lock() {
            std::mem::take(&mut *kept).save();
        }
        crate::image_extractor::remove_run_dir();
        if signal == SIGTERM {
            let _ = disable_raw_mode();
            let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
        }
        std::process::exit(128 + signal);
    });
}

fn run_app<B: Backend>(terminal: &mut Terminal<B>, app: &mut App, kept: &Mutex<Kept>) -> Result<()>
where
    B::Error: Send + Sync + 'static,
{
    let mut dirty = true;
    loop {
        dirty |= app.tick();
        if std::mem::take(&mut app.repaint) {
            terminal.clear()?;
        }
        let was_animating = app.tab.anim.is_some();
        let animating = app.animating();
        // Keep drawing while animating, and once more when it ends (cursor, figures).
        if dirty || animating || was_animating {
            terminal.draw(|f| draw::draw(f, app))?;
            dirty = false;
            if !animating {
                if let Ok(mut kept) = kept.lock() {
                    *kept = app.kept();
                }
            }
        }
        let wait = if app.tab.anim.is_some() {
            Duration::from_millis(16)
        } else {
            let look_in = Some(match app.busy() {
                true => Duration::from_millis(30),
                // To see when the file changes.
                false => LOOK_EVERY,
            });
            [app.hint_wait(), look_in]
                .into_iter()
                .flatten()
                .min()
                .unwrap_or(Duration::from_secs(60))
        };
        if !event::poll(wait)? {
            if app.hint_wait().is_some_and(|w| w.is_zero()) {
                app.show_hints = true;
                dirty = true;
            }
            continue;
        }
        loop {
            if app.handle_event(event::read()?) {
                return Ok(());
            }
            if !event::poll(Duration::ZERO)? {
                break;
            }
        }
        dirty = true;
    }
}

/// Prefixes that get a which-key panel (any character follows `f`/`t`).
fn has_hints(kind: PendingKind) -> bool {
    kind != PendingKind::Find
}

/// The binding a key event matches in a keymap (Shift is part of the char).
fn binding(key: KeyEvent) -> KeyBinding {
    let modifiers = match key.code {
        KeyCode::Char(_) => key.modifiers - KeyModifiers::SHIFT,
        _ => key.modifiers,
    };
    KeyBinding::new(key.code, modifiers)
}

fn scroll(scroll: Scroll) -> Command {
    Command::Scroll {
        scroll,
        count: None,
    }
}

fn scroll_n(scroll: Scroll, n: usize) -> Command {
    Command::Scroll {
        scroll,
        count: Some(n),
    }
}

/// Ease-out from `from` to `to` at time `t` (0 to 1).
fn interpolate(from: usize, to: usize, t: f32) -> usize {
    let t = t.clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - t).powi(3);
    let (from, to) = (from as f32, to as f32);
    (from + (to - from) * eased).round() as usize
}

/// Standard base64 for OSC 52.
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_runs_from_start_to_target() {
        assert_eq!(interpolate(10, 30, 0.0), 10);
        assert_eq!(interpolate(10, 30, 1.0), 30);
        assert_eq!(interpolate(30, 10, 1.0), 10);
        let steps: Vec<usize> = (0..=10)
            .map(|i| interpolate(0, 100, i as f32 / 10.0))
            .collect();
        assert!(steps.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(interpolate(5, 9, 7.0), 9);
    }

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64("地".as_bytes()), "5Zyw");
    }
}

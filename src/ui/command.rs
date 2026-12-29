//! The `:` command line: editing, completion and running ex commands,
//! including `:set` options and `:write`.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::palette::{Choice, Palette};
use super::App;
use crate::ansi::{export_to_ansi_with_options, AnsiOptions};
use crate::config::expand_home;
use crate::export::{format_as_csv, format_as_markdown, format_as_text};
use crate::reader::Outcome;
use crate::vim::ex::{self, Ex, LineSpec, OptKind, SetArg, OPTIONS};
use crate::vim::line_edit::{Edit, LineEdit};
use crate::vim::{
    Command, Fold, LeaderCmd, Motion, PickKind, ReviewKind, ReviewMode, UiToggle, YankTarget,
};
use crate::widgets::Panel;
use crate::ColorDepth;

const MAX_HISTORY: usize = 50;

/// The command line being typed.
#[derive(Debug)]
pub struct CmdLine {
    pub edit: LineEdit,
    /// The commands above it.
    pub palette: Palette,
    /// Tab completions and the one shown.
    completion: Option<(Vec<String>, usize)>,
}

impl App {
    /// Open the command line with `text` in it.
    pub(super) fn open_cmdline(&mut self, text: &str) {
        let mut edit = LineEdit::new();
        edit.text = text.to_string();
        let mut palette = Palette::new(self.key_mode(), &self.recent_commands);
        palette.filter(text);
        self.cmdline = Some(CmdLine {
            edit,
            palette,
            completion: None,
        });
    }

    /// A key while the command line is open; true means quit.
    pub(super) fn cmdline_key(&mut self, key: KeyEvent) -> bool {
        let Some(mut c) = self.cmdline.take() else {
            return false;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // From the top of the list, Up goes to the lines typed before.
        let step = match key.code {
            KeyCode::Char('n' | 'j') if ctrl => Some(1),
            KeyCode::Char('p' | 'k') if ctrl => Some(-1),
            KeyCode::PageDown => Some(c.palette.page()),
            KeyCode::PageUp => Some(-c.palette.page()),
            KeyCode::Down if !c.edit.is_browsing() => Some(1),
            KeyCode::Up if !c.palette.at_top() => Some(-1),
            KeyCode::Tab if c.edit.text.is_empty() => Some(1),
            KeyCode::BackTab if c.edit.text.is_empty() => Some(-1),
            _ => None,
        };
        if let Some(by) = step {
            c.palette.step(by);
            self.cmdline = Some(c);
            return false;
        }
        if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
            let back = key.code == KeyCode::BackTab;
            let next = match c.completion.take() {
                Some((cands, i)) => {
                    let n = cands.len();
                    let i = if back { (i + n - 1) % n } else { (i + 1) % n };
                    Some((cands, i))
                }
                None => {
                    let cands =
                        complete_path(&c.edit.text).unwrap_or_else(|| ex::complete(&c.edit.text));
                    let last = cands.len().saturating_sub(1);
                    (!cands.is_empty()).then_some((cands, if back { last } else { 0 }))
                }
            };
            if let Some((cands, i)) = next {
                c.edit.text = cands[i].clone();
                // The only match is a folder: Tab goes on inside it.
                let inside = cands.len() == 1 && cands[0].ends_with(std::path::is_separator);
                c.completion = (!inside).then_some((cands, i));
                c.palette.filter(&c.edit.text);
            }
            self.cmdline = Some(c);
            return false;
        }
        c.completion = None;
        match c.edit.key(key, &self.cmd_history) {
            Edit::Accept => {
                if let Some(Choice::Run(what, does)) = c.palette.choice() {
                    return self.run_chosen(what, does);
                }
                let line = c.edit.text.trim().to_string();
                if !line.is_empty() {
                    self.cmd_history.retain(|h| *h != line);
                    self.cmd_history.push(line.clone());
                    if self.cmd_history.len() > MAX_HISTORY {
                        self.cmd_history.remove(0);
                    }
                }
                self.run_ex(&line)
            }
            Edit::Cancel => false,
            edited @ (Edit::Changed | Edit::Unchanged) => {
                if edited == Edit::Changed {
                    c.palette.filter(&c.edit.text);
                }
                self.cmdline = Some(c);
                false
            }
        }
    }

    /// Run one command line; true means quit.
    pub(super) fn run_ex(&mut self, line: &str) -> bool {
        let ex = match ex::parse(line) {
            Ok(ex) => ex,
            Err(e) => {
                if !e.is_empty() {
                    self.error(e);
                }
                return false;
            }
        };
        let outcome = match ex {
            Ex::Quit => Outcome::Quit,
            Ex::QuitAll => return true,
            Ex::Edit(path) => {
                let path = expand_home(&path);
                if path.is_dir() {
                    self.open_finder(super::Scope::Folder(super::open::absolute(&path)));
                } else {
                    self.open_path(&path, super::Goes::Front);
                }
                Outcome::None
            }
            Ex::Line(spec) => {
                let count = match spec {
                    LineSpec::Number(n) => Some(n.max(1)),
                    LineSpec::Last => None,
                };
                let motion = Motion::FileEnd;
                self.tab
                    .reader
                    .apply(&self.tab.layout, Command::Move { motion, count })
            }
            Ex::NoHighlight => {
                self.tab.reader.highlight = false;
                Outcome::None
            }
            Ex::Set(args) => {
                self.set_options(args);
                Outcome::None
            }
            Ex::Marks => {
                self.panel = Some(self.marks_panel());
                Outcome::None
            }
            Ex::DelMarks(marks) => {
                for m in marks {
                    self.tab.reader.marks.map.remove(&m);
                }
                Outcome::None
            }
            Ex::DelAllMarks => {
                self.tab.reader.marks.map.clear();
                Outcome::None
            }
            Ex::FoldClose { all } => {
                let f = if all {
                    Fold::CloseRecursive
                } else {
                    Fold::Close
                };
                self.tab.reader.apply(&self.tab.layout, Command::Fold(f))
            }
            Ex::FoldOpen { all } => {
                let f = if all { Fold::OpenRecursive } else { Fold::Open };
                self.tab.reader.apply(&self.tab.layout, Command::Fold(f))
            }
            Ex::Write { path, force } => {
                self.write(&path, force);
                Outcome::None
            }
            Ex::Highlights { path, force } => {
                self.export_highlights(&path, force);
                Outcome::None
            }
            Ex::YankAll => Outcome::CopyDocument,
            Ex::YankLine => {
                let target = YankTarget::Line;
                self.tab.reader.apply(
                    &self.tab.layout,
                    Command::Yank {
                        target,
                        count: None,
                    },
                )
            }
            Ex::Outline => Outcome::OpenOutline,
            Ex::Help => Outcome::ToggleHelp,
        };
        self.handle_outcome(outcome)
    }

    pub(super) fn error(&mut self, e: String) {
        self.message = Some(e);
        self.message_is_error = true;
    }

    /// An error that does not replace one still on screen.
    pub(super) fn also_error(&mut self, e: String) {
        match self.message.take().filter(|_| self.message_is_error) {
            Some(before) => self.error(format!("{before}; {e}")),
            None => self.error(e),
        }
    }

    /// A command from the leader menu (`Space`).
    pub(super) fn leader(&mut self, cmd: LeaderCmd) {
        use super::review::Tab;
        use crate::document::view::ViewMode;
        match cmd {
            LeaderCmd::Pick(kind) => self.open_picker(kind),
            LeaderCmd::SetReview(mode) => {
                let mode = match mode {
                    ReviewMode::Markup => ViewMode::Markup,
                    ReviewMode::Final => ViewMode::Final,
                    ReviewMode::Original => ViewMode::Original,
                };
                self.set_review(mode);
                self.message = Some(format!("Review: {}", super::review::mode_name(mode)));
            }
            LeaderCmd::SidebarTab(kind) => self.sidebar_on(match kind {
                ReviewKind::Change => Tab::Changes,
                ReviewKind::Comment => Tab::Comments,
                ReviewKind::Note => Tab::Notes,
                ReviewKind::Own => Tab::Own,
                ReviewKind::Any => Tab::All,
                _ => Tab::Citations,
            }),
            LeaderCmd::Toggle(toggle) => self.toggle(toggle),
            LeaderCmd::CopyReference => {
                let refs = self.cited_references();
                if refs.is_empty() {
                    self.message = Some("No citation here".into());
                    return;
                }
                self.message = Some(match self.copy(&refs.join("\n")) {
                    Ok(()) if refs.len() == 1 => "Copied the reference".into(),
                    Ok(()) => format!("Copied {} references", refs.len()),
                    Err(e) => e,
                });
            }
            LeaderCmd::CopyCitekey => self.copy_citekey(),
            LeaderCmd::CopyReply => self.copy_reply(),
            LeaderCmd::Settings => self.panel = Some(self.options_panel()),
            LeaderCmd::ToggleTheme => self.toggle(UiToggle::Background),
            LeaderCmd::OpenFile => {
                let path = self.tab.document.metadata.file_path.clone();
                match super::review::open_external(&path) {
                    Ok(()) => self.message = Some(format!("Opening {path}")),
                    Err(e) => self.error(e),
                }
            }
            LeaderCmd::NextTab => self.next_tab(),
            LeaderCmd::PreviousTab => self.previous_tab(),
            LeaderCmd::PickTab => self.label_tabs(),
            LeaderCmd::TabList => self.open_tab_list(false),
            LeaderCmd::LastTab => self.last_tab(),
            LeaderCmd::CloseOtherTabs => self.close_other_tabs(),
            LeaderCmd::UndoClose => self.undo_close(),
            LeaderCmd::FindFile => self.open_finder(super::Scope::Library),
            LeaderCmd::FindConversation => self.open_finder(super::Scope::Conversations),
            LeaderCmd::FindInFolder => {
                let scope = self.this_folder();
                self.open_finder(scope);
            }
            LeaderCmd::SearchFiles => self.open_grep(super::Scope::Library),
            LeaderCmd::SearchFolder => {
                let scope = self.this_folder();
                self.open_grep(scope);
            }
            LeaderCmd::Resume => {
                if !self.resume_grep() {
                    self.resume_picker();
                }
            }
            LeaderCmd::GrepWord => {
                match crate::reader::text::word_under(&self.tab.layout, self.tab.reader.cursor) {
                    Some(word) => self.open_picker_with(PickKind::Text, &word),
                    None => self.message = Some("No word under the cursor".into()),
                }
            }
        }
    }

    /// `Space y y`: the citekey of the selected (else first visible)
    /// citation's work, from Better BibTeX.
    fn copy_citekey(&mut self) {
        use crate::layout::AnchorKind;
        let l = &self.tab.layout;
        let doc = &self.tab.document;
        let cites = |a: &&crate::layout::Anchor| {
            a.kind == AnchorKind::Citation
                && doc.citations.get(a.id).is_some_and(|c| !c.bibliography)
        };
        let selected = self
            .tab
            .reader
            .selected(l)
            .and_then(|(_, anchors)| anchors.iter().find(cites).copied());
        let top = self.tab.reader.top;
        let bottom = top + self.text_area.height as usize;
        let visible = || {
            l.anchors
                .iter()
                .filter(cites)
                .find(|a| (top..bottom).contains(&l.screen_pos(a.start).line))
                .copied()
        };
        let Some(a) = selected.or_else(visible) else {
            self.message = Some("No citation selected or on screen".into());
            return;
        };
        let items = doc.citations[a.id].items.clone();
        // Markdown cites by the key itself.
        let written: Vec<&str> = items.iter().filter_map(|i| i.citekey.as_deref()).collect();
        if !written.is_empty() {
            let text = written.join(",");
            self.message = Some(match self.copy(&text) {
                Ok(()) => format!("Copied {text}"),
                Err(e) => e,
            });
            return;
        }
        let mut keys = Vec::new();
        for item in &items {
            match crate::zotero::item_key(item) {
                Ok(Some(k)) => keys.push(k),
                Ok(None) => {}
                Err(e) => return self.error(e),
            }
        }
        if keys.is_empty() {
            self.message = Some("Not in your Zotero library".into());
            return;
        }
        match crate::zotero::citekeys(&keys) {
            Ok(found) if found.is_empty() => {
                self.message = Some("Better BibTeX has no citekey for this work".into())
            }
            Ok(found) => {
                // Several works: one list, as \cite{a,b} takes them.
                let text = found.join(",");
                let missing = items.len() - found.len();
                self.message = Some(match self.copy(&text) {
                    Ok(()) if missing > 0 => format!("Copied {text} ({missing} not in Zotero)"),
                    Ok(()) => format!("Copied {text}"),
                    Err(e) => e,
                });
            }
            Err(e) => self.error(e),
        }
    }

    /// The leader menu's `u` group: switch a setting and say how it is now.
    fn toggle(&mut self, toggle: UiToggle) {
        let (name, on) = match toggle {
            UiToggle::TextWidth => {
                match self.max_width.take() {
                    Some(w) => self.full_width_from = Some(w),
                    None => self.max_width = Some(self.full_width_from.unwrap_or(100)),
                }
                self.tab.relayout_needed = true;
                let state = match self.max_width {
                    Some(w) => format!("Text width: {w} columns"),
                    None => "Text width: full".into(),
                };
                self.message = Some(state);
                return;
            }
            UiToggle::Background => {
                use crate::theme::Background;
                self.background = match self.background {
                    Background::Dark => Background::Light,
                    Background::Light => Background::Dark,
                };
                self.tab.relayout_needed = true;
                self.message = Some(format!("Background: {}", self.background.name()));
                return;
            }
            UiToggle::Highlight => {
                self.tab.reader.highlight = !self.tab.reader.highlight;
                ("Search highlights", self.tab.reader.highlight)
            }
            UiToggle::Images => ("Pictures", self.flip("images")),
            UiToggle::Color => ("Colour", self.flip("color")),
            UiToggle::SmoothScroll => ("Smooth scrolling", self.flip("smoothscroll")),
            UiToggle::WhichKey => ("Which-key popup", self.flip("whichkey")),
            UiToggle::Latex => ("Equations as LaTeX", self.flip("latex")),
            UiToggle::Diagrams => ("Diagrams drawn", self.flip("diagrams")),
            UiToggle::Number => ("Line numbers", self.flip("number")),
            UiToggle::RelativeNumber => ("Relative line numbers", self.flip("relativenumber")),
        };
        self.message = Some(format!("{name} {}", if on { "on" } else { "off" }));
    }

    /// Switch a boolean option; its new value.
    fn flip(&mut self, name: &str) -> bool {
        let on = !self.get_bool(name);
        if let Err(e) = self.set_bool(name, on) {
            self.error(e);
        }
        self.get_bool(name)
    }

    fn set_options(&mut self, args: Vec<SetArg>) {
        if args.is_empty() || args.contains(&SetArg::All) {
            self.panel = Some(self.options_panel());
            return;
        }
        for arg in args {
            if let Err(e) = self.set_one(arg) {
                self.error(e);
                return;
            }
        }
    }

    fn set_one(&mut self, arg: SetArg) -> Result<(), String> {
        match arg {
            SetArg::Query(name) => {
                self.message = Some(self.option_text(&name));
                Ok(())
            }
            SetArg::On(name) => self.set_bool(&name, true),
            SetArg::Off(name) => self.set_bool(&name, false),
            SetArg::Toggle(name) => {
                let on = self.get_bool(&name);
                self.set_bool(&name, !on)
            }
            SetArg::Assign(name, value) if name == "background" => {
                match crate::theme::Background::parse(&value) {
                    Some(b) => {
                        self.background = b;
                        self.tab.relayout_needed = true;
                        Ok(())
                    }
                    None => Err(format!("E474: Invalid argument: background={value}")),
                }
            }
            SetArg::Assign(name, value) if name == "review" => {
                match super::review::parse_mode(&value) {
                    Some(mode) => {
                        self.set_review(mode);
                        Ok(())
                    }
                    None => Err(format!("E474: Invalid argument: review={value}")),
                }
            }
            SetArg::Assign(name, value) => {
                let n: usize = value
                    .parse()
                    .map_err(|_| format!("E521: Number required after =: {name}={value}"))?;
                self.set_number(&name, n)
            }
            SetArg::All => Ok(()),
        }
    }

    fn get_bool(&self, name: &str) -> bool {
        match name {
            "smoothscroll" => self.smooth_scroll,
            "images" => self.images,
            "color" => self.color,
            "whichkey" => self.which_key,
            "number" => self.number,
            "latex" => self.latex,
            "diagrams" => self.diagrams,
            "relativenumber" => self.relative_number,
            _ => false,
        }
    }

    fn get_number(&self, name: &str) -> usize {
        match name {
            "scrolloff" => self.tab.reader.scrolloff as usize,
            "textwidth" => self.max_width.map_or(0, usize::from),
            "foldlevel" => self.fold_level() as usize,
            _ => 0,
        }
    }

    fn set_bool(&mut self, name: &str, on: bool) -> Result<(), String> {
        match name {
            "smoothscroll" => self.smooth_scroll = on,
            "whichkey" => self.which_key = on,
            "number" => self.number = on,
            "relativenumber" => self.relative_number = on,
            "color" => {
                self.color = on;
                self.tab.relayout_needed = true;
            }
            "latex" => {
                self.latex = on;
                self.tab.relayout_needed = true;
            }
            "diagrams" => {
                self.diagrams = on;
                self.tab.relayout_needed = true;
            }
            "images" => {
                self.images = on;
                self.tab.relayout_needed = true;
            }
            _ => return Err(format!("E474: Invalid argument: {name}")),
        }
        Ok(())
    }

    fn set_number(&mut self, name: &str, n: usize) -> Result<(), String> {
        match name {
            "scrolloff" => {
                self.tab.reader.scrolloff = n.min(u16::MAX as usize) as u16;
                self.tab
                    .reader
                    .set_height(&self.tab.layout, self.tab.reader.height);
            }
            "textwidth" => {
                self.max_width = (n > 0).then(|| n.min(u16::MAX as usize) as u16);
            }
            "foldlevel" => {
                let level = n.min(u8::MAX as usize) as u8;
                self.tab.reader.folds = self
                    .tab
                    .layout
                    .sections
                    .iter()
                    .filter(|s| s.level > level)
                    .map(|s| s.element)
                    .collect();
                self.tab.reader.refold = true;
            }
            _ => return Err(format!("E474: Invalid argument: {name}={n}")),
        }
        Ok(())
    }

    /// The fold level that matches the closed folds (as `zm`/`zr` see it).
    fn fold_level(&self) -> u8 {
        let sections = &self.tab.layout.sections;
        let closed = sections
            .iter()
            .filter(|s| self.tab.reader.folds.contains(&s.element))
            .map(|s| s.level)
            .min();
        match closed {
            Some(level) => level.saturating_sub(1),
            None => sections.iter().map(|s| s.level).max().unwrap_or(0),
        }
    }

    /// `name=value` or `name` / `noname`, as vim prints it.
    fn option_text(&self, name: &str) -> String {
        match ex::option(name).map(|o| o.kind) {
            Some(OptKind::Bool) if self.get_bool(name) => name.to_string(),
            Some(OptKind::Bool) => format!("no{name}"),
            Some(OptKind::Number) => format!("{name}={}", self.get_number(name)),
            Some(OptKind::Text) if name == "background" => {
                format!("{name}={}", self.background.name())
            }
            Some(OptKind::Text) => format!("{name}={}", super::review::mode_name(self.tab.review)),
            None => format!("E518: Unknown option: {name}"),
        }
    }

    fn options_panel(&self) -> Panel {
        Panel {
            title: "Options".into(),
            entries: OPTIONS
                .iter()
                .map(|o| (self.option_text(o.name), String::new()))
                .collect(),
        }
    }

    pub(super) fn marks_panel(&self) -> Panel {
        let mut entries = Vec::new();
        let l = &self.tab.layout;
        if let Some(t) = self.tab.reader.marks.last_jump {
            entries.push(("'".to_string(), line_preview(l, l.screen_pos(t).line)));
        }
        let mut marks: Vec<_> = self.tab.reader.marks.map.iter().collect();
        marks.sort();
        for (c, t) in marks {
            entries.push((c.to_string(), line_preview(l, l.screen_pos(*t).line)));
        }
        if entries.is_empty() {
            entries.push((String::new(), "No marks set".into()));
        }
        Panel {
            title: "Marks".into(),
            entries,
        }
    }

    /// `:w file`: export the document in the format its extension names.
    fn write(&mut self, path: &str, force: bool) {
        let mut path = expand_home(path);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        // A copy for Word is kept with the document, unless told where.
        let folder = self.tab.path().parent();
        if let Some(folder) = folder.filter(|_| ext == "docx" && path.is_relative()) {
            path = folder.join(&path);
        }
        if path.exists() && !force {
            return self.error("E13: File exists (add ! to override)".into());
        }
        if ext == "docx" {
            return self.write_reviewed(&path);
        }
        // Exports read the final text, as `--export` does; JSON keeps everything.
        use crate::document::view::{view, with_notes, ViewMode};
        let final_text = view(&self.tab.source, ViewMode::Final);
        let with_notes = with_notes(final_text.clone());
        let markdown = crate::document::formats::is_markdown(self.tab.path());
        let text = match ext.as_str() {
            // A Markdown file is its own best Markdown.
            "md" | "markdown" if markdown => {
                std::fs::read_to_string(self.tab.path()).map_err(|e| e.to_string())
            }
            "md" | "markdown" => Ok(format_as_markdown(&final_text)),
            "json" => serde_json::to_string_pretty(&self.tab.source).map_err(|e| e.to_string()),
            "csv" => Ok(format_as_csv(&with_notes)),
            "ans" | "ansi" => {
                let options = AnsiOptions {
                    terminal_width: self.tab.layout.width.max(20) as usize,
                    color_depth: ColorDepth::Auto,
                };
                export_to_ansi_with_options(&with_notes, &options).map_err(|e| e.to_string())
            }
            _ => Ok(format_as_text(&with_notes)),
        };
        let written = text.and_then(|t| {
            std::fs::write(&path, &t)
                .map(|_| t.lines().count())
                .map_err(|e| format!("E212: Can't open file for writing: {e}"))
        });
        match written {
            Ok(lines) => self.message = Some(format!("\"{}\" {lines}L written", path.display())),
            Err(e) => self.error(e),
        }
    }
}

/// Completions of `:e {path}`: folders and readable files, the typed part
/// kept as it is. None when the line is another command.
fn complete_path(line: &str) -> Option<Vec<String>> {
    let (cmd, typed) = line.trim_start().split_once(' ')?;
    if !matches!(ex::parse(&format!("{cmd} x")), Ok(Ex::Edit(_))) {
        return None;
    }
    let typed = typed.trim_start();
    let split = typed.rfind(std::path::is_separator).map_or(0, |i| i + 1);
    let (folder, start) = typed.split_at(split);
    let read = match folder {
        "" => PathBuf::from("."),
        folder => expand_home(folder),
    };
    let start = start.to_lowercase();
    let mut found: Vec<String> = std::fs::read_dir(read)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let hidden = name.starts_with('.') && !start.starts_with('.');
            if hidden || !name.to_lowercase().starts_with(&start) {
                return None;
            }
            let path = entry.path();
            if path.is_dir() {
                Some(format!("{cmd} {folder}{name}{}", std::path::MAIN_SEPARATOR))
            } else {
                crate::document::formats::is_readable(&path)
                    .then(|| format!("{cmd} {folder}{name}"))
            }
        })
        .collect();
    found.sort_by_key(|s| s.to_lowercase());
    Some(found)
}

/// `line` number and its text, shortened, for mark lists.
pub(super) fn line_preview(l: &crate::layout::DocLayout, line: usize) -> String {
    let text: String = l
        .lines
        .get(line)
        .map(|v| v.cells.iter().map(|c| c.c).collect())
        .unwrap_or_default();
    let text = text.trim();
    let short: String = text.chars().take(48).collect();
    let more = if text.chars().count() > 48 { "…" } else { "" };
    format!("{:>5}  {short}{more}", line + 1)
}

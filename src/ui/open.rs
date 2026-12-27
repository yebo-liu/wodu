//! Opening documents while reading: files load on threads of their own, and
//! the event loop takes them when they are ready.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

use anyhow::Result;

use super::figures::{self, Figures};
use super::tab::{self, DocTab, Stamp};
use super::{App, Startup};
use crate::document::{self, Document, ImageOptions};
use crate::reader::Mode;

/// Where a document goes when it has loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Goes {
    /// In a new tab, in front.
    Front,
    /// The same, at this place in it.
    At(Option<String>),
    /// The same, at a paragraph found by searching inside files.
    Found(super::grep::Wanted),
    /// Behind the tab in front: the nth file on the command line.
    Behind(usize),
    /// Among the tabs of last time: the nth, and whether it was in front.
    Reopened { nth: usize, front: bool },
    /// Where it was among the tabs before it was closed.
    Back,
    /// Where a link in document `from` was followed, at this place.
    Here {
        from: PathBuf,
        place: Option<String>,
    },
    /// In place of its older self.
    Again,
}

impl Goes {
    /// The reader waits to see it.
    fn shown(&self) -> bool {
        !matches!(
            self,
            Goes::Behind(_) | Goes::Again | Goes::Reopened { front: false, .. }
        )
    }
}

/// A file that has loaded, or failed to.
struct Loaded {
    path: PathBuf,
    /// The file as it was just before it was read.
    stamp: Option<Stamp>,
    result: Result<(Document, Figures)>,
}

/// The files being loaded.
pub(super) struct Opener {
    send: Sender<Loaded>,
    receive: Receiver<Loaded>,
    loading: Vec<(PathBuf, Goes)>,
    ready: VecDeque<Loaded>,
}

impl Default for Opener {
    fn default() -> Self {
        let (send, receive) = channel();
        Opener {
            send,
            receive,
            loading: Vec::new(),
            ready: VecDeque::new(),
        }
    }
}

impl Opener {
    pub(super) fn is_loading(&self) -> bool {
        !self.loading.is_empty()
    }
}

pub(super) use crate::state::absolute;

/// The same file, whatever links lead to it.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || match (a.canonicalize(), b.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy())
        .to_string()
}

/// What is known of the closed tab that has loaded again.
fn back_from(coming: &mut Vec<tab::Closed>, goes: &Goes, path: &Path) -> Option<tab::Closed> {
    let at = coming.iter().position(|c| c.path == path)?;
    let closed = coming.remove(at);
    (*goes == Goes::Back).then_some(closed)
}

impl App {
    /// Open `path`: go to the tab that has it, else load it.
    pub(super) fn open_path(&mut self, path: &Path, goes: Goes) {
        let path = absolute(path);
        let open = self.tabs().position(|t| same_file(t.path(), &path));
        if let Some(i) = open {
            if !matches!(goes, Goes::Here { .. }) && goes.shown() {
                self.go_to_tab(i);
            }
            if let Goes::Found(wanted) = goes {
                self.sync_layout();
                self.go_to_found(&wanted, true);
            }
            return;
        }
        self.load(&path, goes);
    }

    /// Load `path` (from the root), whether or not a tab has it.
    pub(super) fn load(&mut self, path: &Path, goes: Goes) {
        let path = path.to_path_buf();
        if !path.exists() {
            return self.cannot_open(format!("File not found: {}", path.display()));
        }
        let seen = goes.shown();
        if seen {
            self.message = Some(format!("Opening {}…", file_name(&path)));
            self.message_is_error = false;
        }
        if let Some((_, to)) = self.opener.loading.iter_mut().find(|(p, _)| *p == path) {
            if seen {
                *to = goes;
            }
            return;
        }
        let options = ImageOptions {
            enabled: self.images,
            ..self.image_options.clone()
        };
        // Only this thread may ask the terminal how it draws pictures.
        let graphics = self.images.then(|| self.graphics());
        let background = self.background;
        let send = self.opener.send.clone();
        self.opener.loading.push((path.clone(), goes));
        std::thread::spawn(move || {
            let stamp = tab::stamp(&path);
            let load = || {
                let document = document::load_document(&path, options)?;
                let figures = match graphics {
                    Some(g) => Figures::decode(&document, g, background),
                    None => Figures::default(),
                };
                Ok((document, figures))
            };
            // A panic in a parser must not leave the file loading for ever.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(load))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("wodu could not read this file")));
            let _ = send.send(Loaded {
                path,
                stamp,
                result,
            });
        });
    }

    /// Something lies over the text, or stands in its place: a file does not
    /// load, nor load again, under it.
    pub(super) fn reading_aside(&self) -> bool {
        self.tab.popup.is_some()
            || self.note.is_some()
            || self.panel.is_some()
            || self.help.is_some()
            || matches!(self.tab.reader.mode, Mode::Visual { .. })
    }

    /// How this terminal draws pictures, asked once.
    pub(super) fn graphics(&mut self) -> ratatui_image::picker::Picker {
        self.graphics
            .get_or_insert_with(figures::terminal_picker)
            .clone()
    }

    /// Take the files that have loaded; true when the screen changed. A new
    /// tab does not come to the front in the middle of typing.
    pub(super) fn take_loaded(&mut self) -> bool {
        self.opener.ready.extend(self.opener.receive.try_iter());
        let typing = self.cmdline.is_some() || self.tab.reader.mode == Mode::Prompt;
        // Nor between two keys of one command, nor while letters wait for one.
        let midway =
            self.tab_letters || !self.parser.is_idle() || self.tab.reader.mode == Mode::Label;
        if typing
            || midway
            || self.reading_aside()
            || self.picker.is_some()
            || self.finder.is_some()
            || self.grep.is_some()
            || self.tab_list.is_some()
        {
            return false;
        }
        let mut changed = false;
        while let Some(loaded) = self.opener.ready.pop_front() {
            let mut at = self.opener.loading.iter();
            let at = at.position(|(p, _)| *p == loaded.path);
            let goes = at.map_or(Goes::Front, |i| self.opener.loading.remove(i).1);
            self.finish_open(loaded, goes);
            changed = true;
        }
        changed
    }

    fn finish_open(&mut self, loaded: Loaded, goes: Goes) {
        match loaded.result {
            Ok((document, figures)) => {
                let notice = document
                    .extra
                    .notice
                    .clone()
                    .or_else(|| document::convert::notice(&loaded.path));
                // A file that loads behind leaves an error where it is.
                let shown = goes.shown();
                if shown || (notice.is_some() && !self.message_is_error) {
                    self.message = notice;
                    self.message_is_error = false;
                }
                let place = match &goes {
                    Goes::Here { place, .. } | Goes::At(place) => place.clone(),
                    _ => None,
                };
                let found = match &goes {
                    Goes::Found(wanted) => Some(wanted.clone()),
                    _ => None,
                };
                let mut startup = Startup {
                    place,
                    found,
                    ..Startup::default()
                };
                let back = back_from(&mut self.coming_back, &goes, &loaded.path);
                if let Some(back) = &back {
                    startup.saved = back.saved.clone();
                }
                if goes == Goes::Again {
                    if absolute(self.tab.path()) != loaded.path {
                        // Looked at again when it is next in front.
                        return;
                    }
                    // Where the reader is, rather than what was last saved.
                    startup.saved = self.tab.saved_state(&self.cmd_history);
                }
                if !matches!(goes, Goes::Again | Goes::Back | Goes::Reopened { .. }) {
                    self.count_opening(&loaded.path);
                }
                let mut tab = self.new_tab(document, figures, startup);
                tab.stamp = loaded.stamp;
                match goes {
                    Goes::Again => self.show_again(tab),
                    Goes::Here { from, .. } if self.tab.path() == from => self.visit(tab),
                    // Another tab came to the front meanwhile.
                    Goes::Here { .. } => self.show_in_front(tab),
                    Goes::Front | Goes::At(_) | Goes::Found(_) => self.show_in_front(tab),
                    Goes::Back => self.put_at(back.map_or(0, |b| b.at), tab),
                    Goes::Reopened { nth, front } => {
                        tab.order = Some(nth);
                        self.put_among(tab, front);
                    }
                    Goes::Behind(n) => {
                        tab.order = Some(n);
                        if self.tab.blank {
                            self.show_in_front(tab);
                        } else {
                            self.put_behind(tab);
                        }
                    }
                }
            }
            Err(e) => {
                back_from(&mut self.coming_back, &goes, &loaded.path);
                // The status line has one row: the first line of the reason.
                let reason = e.to_string();
                let reason = reason.lines().next().unwrap_or_default();
                if goes == Goes::Again {
                    // The text read before stays, until the file changes again.
                    self.tab.stamp = loaded.stamp.or(self.tab.stamp);
                    return self.also_error(format!("Could not read it again: {reason}"));
                }
                self.cannot_open(format!("{}: {reason}", file_name(&loaded.path)));
            }
        }
    }

    /// Say why a file did not open; with nothing else open, go back to
    /// choosing one.
    pub(super) fn cannot_open(&mut self, reason: String) {
        if self.tab.blank && !self.opener.is_loading() {
            self.open_finder(self.last_scope.clone());
        }
        self.also_error(reason);
    }

    /// A tab for `document`, at the place saved for it.
    pub(super) fn new_tab(&self, document: Document, figures: Figures, startup: Startup) -> DocTab {
        let path = Path::new(&document.metadata.file_path);
        let saved = startup
            .saved
            .or_else(|| self.restore.then(|| self.load_state(path)).flatten());
        DocTab::new(
            document,
            figures,
            self.new_reader(),
            self.default_review,
            Startup { saved, ..startup },
        )
    }
}

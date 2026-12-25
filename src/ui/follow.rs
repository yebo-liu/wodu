//! Following links, from note to note and within one, and reading a file
//! again when it changes.

use std::path::{Path, PathBuf};
use std::time::Instant;

use super::finder::Scope;
use super::grep::About;
use super::open::{absolute, file_name};
use super::review::{self, open_external};
use super::{App, Goes, LOOK_EVERY};
use crate::document::formats;
use crate::document::markdown::links::{decode, is_address, slug};
use crate::document::DocumentElement;
use crate::layout::wrap::{MISSING, TAG};
use crate::layout::{Anchor, AnchorKind, Pos, TextPos};
use crate::reader::{place, Mode};

/// `path#place` as a file there is, and the place in it. A file's own name
/// may hold a `#`.
fn file_and_place(target: &str) -> Option<(PathBuf, Option<String>)> {
    if Path::new(target).exists() {
        return Some((target.into(), None));
    }
    target.match_indices('#').find_map(|(i, _)| {
        let path = Path::new(&target[..i]);
        path.exists()
            .then(|| (path.into(), Some(target[i + 1..].to_string())))
    })
}

impl App {
    /// Open what a link names.
    pub(super) fn follow(&mut self, link: &str) {
        if let Some(name) = link.strip_prefix(MISSING) {
            self.message = Some(format!("No such file: {name}"));
            return;
        }
        if let Some(tag) = link.strip_prefix(TAG) {
            return self.open_mentions(About::Tag(tag.to_string()));
        }
        let markdown = formats::is_markdown(self.tab.path());
        if let Some(place) = link.strip_prefix('#') {
            match markdown {
                true => self.goto_place(place, true),
                false => self.message = Some(format!("Link inside the document: {link}")),
            }
            return;
        }
        let file = link.strip_prefix("file://");
        if file.is_none() && is_address(link) {
            return match open_external(link) {
                Ok(()) => self.message = Some(format!("Opening {link}")),
                Err(e) => self.error(e),
            };
        }
        // Markdown's links are whole paths already; Word writes them from
        // the document's folder, as addresses.
        let folder = absolute(self.tab.path());
        let folder = folder.parent().unwrap_or(Path::new(""));
        let whole = |s: &str| absolute(&folder.join(s)).to_string_lossy().to_string();
        let file = file.unwrap_or(link);
        // `file:///C:/x` has a slash too many.
        let file = match file.strip_prefix('/') {
            Some(rest) if rest.chars().nth(1) == Some(':') => rest,
            _ => file,
        };
        let found = file_and_place(&whole(file)).or_else(|| file_and_place(&whole(&decode(file))));
        let Some((path, place)) = found else {
            self.message = Some(format!("No such file: {file}"));
            return;
        };
        if path.is_dir() {
            self.open_finder(Scope::Folder(path));
        } else if !formats::is_readable(&path) {
            match open_external(&path.to_string_lossy()) {
                Ok(()) => self.message = Some(format!("Opening {}", file_name(&path))),
                Err(e) => self.error(e),
            }
        } else if path == absolute(self.tab.path()) {
            match place {
                Some(place) => self.goto_place(&place, true),
                None => self.message = Some("This is the document it leads to".into()),
            }
        } else {
            let from = self.tab.path().to_path_buf();
            self.load(&path, Goes::Here { from, place });
        }
    }

    /// Go to the heading or block a link names; `jump` so that `Ctrl-o`
    /// comes back.
    pub(super) fn goto_place(&mut self, place: &str, jump: bool) {
        let doc = &self.tab.source;
        let l = &self.tab.layout;
        let found = match place.strip_prefix('^') {
            Some(id) => doc.extra.places.get(id).copied(),
            None => {
                // `#Methods#Samples`: the last one is the one.
                let wanted = slug(place.rsplit('#').next().unwrap_or(place));
                let named = |wanted: &str, nth: usize| {
                    doc.elements
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| match e {
                            DocumentElement::Heading { text, .. } => slug(text) == wanted,
                            _ => false,
                        })
                        .nth(nth)
                        .map(|(i, _)| (i, 0))
                };
                // GitHub numbers headings that are the same: `#part-1` is
                // the second one.
                let again = || {
                    let (base, n) = wanted.rsplit_once('-')?;
                    named(base, n.parse().ok()?)
                };
                named(&wanted, 0)
                    .or_else(|| doc.extra.places.get(&format!("#{wanted}")).copied())
                    .or_else(again)
            }
        };
        let block = found.and_then(|(element, nth)| {
            let first = l.blocks.iter().position(|b| b.element == element)?;
            let there = |b: &usize| l.blocks.get(*b).is_some_and(|b| b.element == element);
            Some(Some(first + nth).filter(there).unwrap_or(first))
        });
        let Some(block) = block else {
            self.message = Some(format!("No “{place}” in this document"));
            return;
        };
        let to = TextPos { block, ch: 0 };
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
    }

    /// Ask Zotero for the works that Markdown citations among `anchors`
    /// name by citekey, once.
    pub(super) fn look_up_citekeys(&mut self, anchors: &[Anchor]) {
        for a in anchors.iter().filter(|a| a.kind == AnchorKind::Citation) {
            let Some(citation) = self.tab.source.citations.get(a.id) else {
                continue;
            };
            let mut items = citation.items.clone();
            for item in &mut items {
                let (Some(key), None) = (&item.citekey, &item.title) else {
                    continue;
                };
                match crate::zotero::by_citekey(key) {
                    Ok(Some(found)) => *item = found,
                    Ok(None) => self.message = Some(format!("Not in your Zotero library: @{key}")),
                    Err(e) => return self.error(e),
                }
            }
            for doc in [&mut self.tab.source, &mut self.tab.document] {
                if let Some(c) = doc.citations.get_mut(a.id) {
                    c.items.clone_from(&items);
                }
            }
        }
    }

    /// See whether the file in front was changed by another program, and
    /// read it again once it has stayed the same between two looks.
    pub(super) fn look_at_file(&mut self) {
        if self.looked_at.elapsed() < LOOK_EVERY || self.opener.is_loading() || self.reading_aside()
        {
            return;
        }
        self.looked_at = Instant::now();
        let Some(read) = self.tab.stamp else { return };
        // A file being replaced is gone for a moment.
        let now = super::tab::stamp(self.tab.path()).filter(|now| *now != read);
        let settled = now.is_some() && now == self.changed;
        self.changed = now;
        if settled {
            self.changed = None;
            let path = absolute(self.tab.path());
            self.load(&path, Goes::Again);
        }
    }

    /// The file in front, read again: the reader stays where they are.
    pub(super) fn show_again(&mut self, mut tab: super::tab::DocTab) {
        let old = &mut self.tab;
        // The top of the window may be a blank line below its text.
        let l = &old.layout;
        let top = old.reader.top;
        let text = l.text_pos(Pos { line: top, col: 0 });
        let below = top.saturating_sub(l.screen_pos(text).line);
        tab.older = std::mem::take(&mut old.older);
        tab.newer = std::mem::take(&mut old.newer);
        tab.order = old.order;
        tab.seat = old.seat;
        tab.sidebar = old.sidebar.take();
        tab.last_picker = old.last_picker.take();
        tab.highlights = std::mem::take(&mut old.highlights);
        tab.outline_folds =
            super::outline::moved_folds(&old.outline, &old.outline_folds, &tab.outline);
        let last = tab.outline.len().checked_sub(1);
        tab.outline_bar = old.outline_bar.take().zip(last).map(|(mut o, last)| {
            o.selected = o.selected.min(last);
            o
        });
        tab.reader.scrolloff = old.reader.scrolloff;
        if old.reader.mode == Mode::Cursor {
            tab.reader.mode = Mode::Cursor;
        }
        let highlight = old.reader.highlight;
        // The places jumped from move with their text, as marks do.
        let mut jumps = std::mem::take(&mut old.reader.jumps);
        let last_jump = old.reader.marks.last_jump;
        let before = std::mem::take(&mut old.layout);
        if tab.review != old.review {
            tab.review = old.review;
            tab.document = review::derive(&tab.source, old.review);
        }
        self.tab = tab;
        self.message = Some("Reloaded: the file was changed".into());
        self.message_is_error = false;
        self.sync_layout();
        let l = &self.tab.layout;
        let moved = |t: TextPos| {
            let text = place::snippet_of(&before, t.block);
            let block = place::find(l, t.block, &text)?;
            Some(TextPos { block, ..t })
        };
        jumps.retain_map(moved);
        self.tab.reader.jumps = jumps;
        self.tab.reader.marks.last_jump = last_jump.and_then(moved);
        self.tab.reader.highlight = highlight;
        let last = l.last_line();
        self.tab.reader.top = (self.tab.reader.top + below).min(last);
    }
}

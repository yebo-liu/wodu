//! Making, changing and showing the reader's own highlights, and the box a
//! note is written in.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    layout::Rect,
    text::Line,
    widgets::{Block, Borders, Paragraph},
    Frame,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::App;
use crate::config::expand_home;
use crate::highlights::{self, Highlight, Ink};
use crate::layout::{Anchor, AnchorKind};
use crate::reader::{review, select, Mode};
use crate::vim::line_edit::LineEdit;
use crate::vim::{Command, Fold, ReviewKind, Scroll};

/// A note being written is kept after a pause this long.
const PAUSE: Duration = Duration::from_secs(1);

/// The note being written.
#[derive(Debug)]
pub(super) struct NoteBox {
    id: u64,
    edit: LineEdit,
    /// The note as it was, for Ctrl-c, and as it was kept last.
    before: String,
    kept: String,
    typed: Instant,
}

impl App {
    /// The file highlights are kept in; None where nothing is kept.
    fn highlight_file(&self) -> Option<PathBuf> {
        let kept = self.persist && !crate::piped::is_piped(self.tab.path());
        kept.then(highlights::file).flatten()
    }

    /// Read the highlights of the document in front, and place them.
    pub(super) fn load_highlights(&mut self) {
        let Some(file) = self.highlight_file() else {
            return;
        };
        let path = super::open::absolute(self.tab.path());
        match highlights::load(&file, &path) {
            Ok(list) if list.is_empty() => {
                self.tab.highlights.clear();
                self.place_highlights();
                let here = |list: &[Highlight]| {
                    let found = list.iter().filter(|h| h.find(&self.tab.layout).is_some());
                    found.count()
                };
                let moved = highlights::of_gone(&file, &path).into_iter();
                let most = moved.max_by_key(|list| here(list));
                let Some(list) = most.filter(|list| here(list) * 2 >= list.len()) else {
                    return;
                };
                self.change_highlights(|now| *now = list);
            }
            Ok(list) => {
                self.tab.highlights = list;
                self.place_highlights();
            }
            Err(e) => self.also_error(e.to_string()),
        }
        let lost = self.tab.highlights.len() - self.tab.layout.own.len();
        if lost > 0 && self.message.is_none() {
            let which = match lost {
                1 => "1 of your highlights is".to_string(),
                n => format!("{n} of your highlights are"),
            };
            self.message = Some(format!(
                "{which} not shown: the text changed (:highlights copies all)"
            ));
        }
    }

    /// Mark the highlights in the layout there is.
    fn place_highlights(&mut self) {
        self.tab.layout.set_own(&self.tab.highlights);
    }

    /// Change the highlights, keep them and show them. False when they could
    /// not be kept: then nothing changed.
    fn change_highlights(&mut self, change: impl FnOnce(&mut Vec<Highlight>)) -> bool {
        match self.highlight_file() {
            Some(file) => {
                let path = super::open::absolute(self.tab.path());
                match highlights::change(&file, &path, change) {
                    Ok(list) => self.tab.highlights = list,
                    Err(e) => {
                        self.error(format!("{e:#}"));
                        return false;
                    }
                }
            }
            None => change(&mut self.tab.highlights),
        }
        self.place_highlights();
        true
    }

    /// The highlight selected in normal mode.
    pub(super) fn own_selected(&self) -> Option<(Anchor, &Highlight)> {
        if self.tab.reader.mode != Mode::Normal {
            return None;
        }
        let (_, anchors) = self.tab.reader.selected(&self.tab.layout)?;
        let a = *anchors.first().filter(|a| a.kind == AnchorKind::Own)?;
        Some((a, self.tab.layout.own.get(a.id)?))
    }

    /// `cmd`, or the colour its keys stand for while a highlight is
    /// selected: `zr` folds the text, but makes a highlight red.
    pub(super) fn for_highlight(&self, cmd: Command) -> Command {
        let ink = match cmd {
            Command::Fold(Fold::Less) => Ink::Red,
            Command::Fold(Fold::More) => Ink::Magenta,
            Command::Fold(Fold::Open) => Ink::Orange,
            Command::Scroll {
                scroll: Scroll::CursorBottom,
                ..
            } => Ink::Blue,
            _ => return cmd,
        };
        match self.own_selected() {
            Some(_) => Command::Highlight(ink),
            None => cmd,
        }
    }

    /// `zy` and the other colours: highlight the selected text, or change
    /// the colour of the selected highlight.
    pub(super) fn highlight(&mut self, ink: Ink) {
        if let Some((_, h)) = self.own_selected() {
            let id = h.id;
            self.change_highlights(|list| {
                let mine = list.iter_mut().filter(|h| h.id == id);
                mine.for_each(|h| h.ink = ink);
            });
            return;
        }
        if self.make_highlight(ink, true).is_some() {
            let name = ink.name();
            self.message = Some(format!(
                "Highlighted {name}: Enter writes a note, dd removes it"
            ));
        }
    }

    /// `za`: highlight the selected text and write a note.
    pub(super) fn highlight_with_note(&mut self) {
        if let Some(id) = self.make_highlight(Ink::Yellow, false) {
            self.open_note(id);
        }
    }

    /// A highlight of the selected text; one that is there already gets the
    /// colour if `recolour`.
    fn make_highlight(&mut self, ink: Ink, recolour: bool) -> Option<u64> {
        let l = &self.tab.layout;
        let selected = match self.tab.reader.mode {
            Mode::Visual { .. } => self.tab.reader.selection(),
            _ => None,
        };
        let Some((a, b, kind)) = selected else {
            self.message = Some("Select text first: v, V or the mouse, then zy".into());
            return None;
        };
        let new = select::visual_range(l, a, b, kind)
            .and_then(|(start, end)| Highlight::new(l, start, end, ink));
        let Some(new) = new else {
            self.message = Some("No text selected".into());
            return None;
        };
        let place = new.find(l);
        let same = l.own.iter().find(|h| h.find(l) == place);
        let id = same.map_or(new.id, |h| h.id);
        let at = new.at;
        let kept = self.change_highlights(|list| match list.iter_mut().find(|h| h.id == id) {
            Some(h) if recolour => h.ink = ink,
            Some(_) => {}
            None => list.push(new),
        });
        if !kept {
            return None;
        }
        self.tab.reader.mode = Mode::Normal;
        self.tab.reader.selection = Some(review::Selection {
            target: review::Target::Review(ReviewKind::Own),
            at,
        });
        self.tab.reader.park(&self.tab.layout);
        Some(id)
    }

    /// `dd`: remove the selected highlight; one with a note asks for it
    /// again. `again` is the highlight the `dd` just before was for.
    pub(super) fn delete_highlight(&mut self, again: Option<u64>) {
        let Some((_, h)) = self.own_selected() else {
            self.message = Some("No highlight selected (]a and [a select one)".into());
            return;
        };
        let id = h.id;
        if !h.note.is_empty() && again != Some(id) {
            self.deleting = Some(id);
            self.message = Some("It has a note: dd again removes both".into());
            return;
        }
        if self.change_highlights(|list| list.retain(|h| h.id != id)) {
            self.tab.reader.selection = None;
            self.message = Some("Highlight removed".into());
        }
    }

    /// Write the note of highlight `id`.
    pub(super) fn open_note(&mut self, id: u64) {
        let Some(h) = self.tab.highlights.iter().find(|h| h.id == id) else {
            return;
        };
        let mut edit = LineEdit::new();
        edit.text.clone_from(&h.note);
        self.message = None;
        self.note = Some(NoteBox {
            id,
            before: h.note.clone(),
            kept: h.note.clone(),
            edit,
            typed: Instant::now(),
        });
    }

    /// Keep `text` as the note of highlight `id`.
    fn keep_note(&mut self, id: u64, text: &str) -> bool {
        let text = text.trim().to_string();
        self.change_highlights(|list| {
            let mine = list.iter_mut().filter(|h| h.id == id);
            mine.for_each(|h| h.note.clone_from(&text));
        })
    }

    /// A key while a note is written: as in Zotero Vim Plus, Enter starts a
    /// new line and Esc keeps the note.
    pub(super) fn note_key(&mut self, key: KeyEvent) {
        let Some(mut note) = self.note.take() else {
            return;
        };
        note.typed = Instant::now();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('c') if ctrl => {
                if note.kept != note.before {
                    self.keep_note(note.id, &note.before);
                }
                self.message = Some("The note is as it was".into());
                return;
            }
            KeyCode::Esc => {
                if note.edit.text == note.kept || self.keep_note(note.id, &note.edit.text) {
                    return;
                }
                // It could not be kept: it stays here, to be copied or tried
                // again.
            }
            KeyCode::Enter => note.edit.text.push('\n'),
            KeyCode::Tab => note.edit.text.push_str("  "),
            _ => {
                note.edit.key(key, &[]);
            }
        }
        self.note = Some(note);
    }

    /// Keep what is written so far, in a pause of the typing.
    pub(super) fn tick_note(&mut self) {
        let Some(note) = &mut self.note else { return };
        if note.edit.text == note.kept || note.typed.elapsed() < PAUSE {
            return;
        }
        // Once for each pause, also when it fails.
        note.kept.clone_from(&note.edit.text);
        let (id, text) = (note.id, note.edit.text.clone());
        if !self.keep_note(id, &text) {
            if let Some(note) = &mut self.note {
                note.kept.clone_from(&note.before);
            }
        }
    }

    /// `:highlights`: all of them as Markdown, to the clipboard or a file.
    pub(super) fn export_highlights(&mut self, path: &str, force: bool) {
        let list = &self.tab.highlights;
        if list.is_empty() {
            self.message = Some("No highlights in this document".into());
            return;
        }
        let what = match list.len() {
            1 => "1 highlight".to_string(),
            n => format!("{n} highlights"),
        };
        let name = super::open::file_name(self.tab.path());
        let text = highlights::as_markdown(&self.tab.layout, &name, list);
        if path.is_empty() {
            self.message = Some(match self.copy(&text) {
                Ok(()) => format!("Copied {what} as Markdown"),
                Err(e) => e,
            });
            return;
        }
        let path = expand_home(path);
        if path.exists() && !force {
            return self.error("E13: File exists (add ! to override)".into());
        }
        match std::fs::write(&path, text) {
            Ok(()) => self.message = Some(format!("{what} written to {}", path.display())),
            Err(e) => self.error(format!("E212: Can't open file for writing: {e}")),
        }
    }

    /// The highlights as the text in front reads them, in its order and
    /// without the numbers of its headings, which are the reader's; those
    /// whose text is gone come last, as they were made.
    fn highlights_as_read(&self) -> Vec<Highlight> {
        let l = &self.tab.layout;
        let mut found = Vec::new();
        let mut gone = Vec::new();
        for h in &self.tab.highlights {
            let read = h.find(l).and_then(|(start, end)| {
                let now = Highlight::new(l, start, end, h.ink)?.without_numbers(l);
                Some((
                    start,
                    Highlight {
                        text: now.text,
                        before: now.before,
                        after: now.after,
                        ..h.clone()
                    },
                ))
            });
            match read {
                Some(read) => found.push(read),
                None => gone.push(h.clone()),
            }
        }
        found.sort_by_key(|(start, _)| *start);
        found.into_iter().map(|(_, h)| h).chain(gone).collect()
    }

    /// `:w copy.docx`: a copy of the Word document with the highlights and
    /// notes in it, as comments. The document itself is never written.
    pub(super) fn write_reviewed(&mut self, path: &Path) {
        use crate::document::{annotate, convert, formats};
        let source = self.tab.path().to_path_buf();
        let word = !formats::is_markdown(&source)
            && !formats::is_plain(&source)
            && matches!(convert::format(&source), Ok(convert::Format::Docx));
        if !word {
            return self.error("Only a .docx document can be written as a .docx".into());
        }
        let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        };
        if same(path, &source) {
            let e = "That is the document itself: give the copy another name";
            return self.error(e.into());
        }
        let marks = self.highlights_as_read();
        if marks.is_empty() {
            let e = "No highlights to write as comments: select text, then zy, or za for a note";
            return self.error(e.into());
        }
        let author = self.comments.author();
        let written = std::fs::read(&source)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| annotate::annotate(&bytes, &marks, &author, self.tab.review));
        let written = match written {
            Ok(written) => written,
            Err(e) => return self.error(format!("No copy was written: {e:#}")),
        };
        // Written beside and moved into place, never half a file.
        let beside = path.with_extension(format!("docx.{}", std::process::id()));
        let kept =
            std::fs::write(&beside, &written.package).and_then(|_| std::fs::rename(&beside, path));
        if let Err(e) = kept {
            let _ = std::fs::remove_file(&beside);
            return self.error(format!("E212: Can't open file for writing: {e}"));
        }
        let comments = match written.comments {
            1 => "1 comment".to_string(),
            n => format!("{n} comments"),
        };
        let loose = match written.loose {
            0 => String::new(),
            1 => " (1 at the top: its text was not found)".to_string(),
            n => format!(" ({n} at the top: their text was not found)"),
        };
        // The file last: of a long line, its end is what is cut.
        let file = path.display();
        self.message = Some(format!("{comments} by {author}{loose} written to {file}"));
    }

    /// The highlights and notes as a reply, each passage quoted, and how
    /// many they are; else why there is none. In a conversation they are
    /// those of the last answer on screen: an answer is all that stands
    /// under the message it answers.
    pub(super) fn reply(&self) -> Result<(String, usize), String> {
        let l = &self.tab.layout;
        let element = |block: usize| l.blocks.get(block).map(|b| b.element);
        let own = l.anchors.iter().filter(|a| a.kind == AnchorKind::Own);
        let mut list: Vec<(usize, &Highlight)> = own
            .filter_map(|a| Some((element(a.start.block)?, l.own.get(a.id)?)))
            .collect();
        let all = list.len();
        if crate::claude::is_conversation(self.tab.path()) {
            let top = self.tab.reader.top;
            let bottom = (top + self.text_area.height as usize).min(l.lines.len());
            let shown = l.lines.get(top..bottom).unwrap_or_default().iter();
            let last = shown.filter_map(|v| element(v.block?)).max().unwrap_or(0);
            let turn = l
                .sections
                .iter()
                .rfind(|s| s.level == 1 && s.element <= last);
            if let Some(turn) = turn {
                list.retain(|(e, _)| (turn.element..turn.end).contains(e));
            }
        }
        match (list.len(), all) {
            (0, 0) => Err("No highlights yet: select text, then zy, or za for a note".into()),
            (0, 1) => Err("No highlights in this answer (1 in another)".into()),
            (0, n) => Err(format!("No highlights in this answer ({n} in others)")),
            (n, _) => {
                let list: Vec<&Highlight> = list.into_iter().map(|(_, h)| h).collect();
                Ok((highlights::as_reply(&list), n))
            }
        }
    }

    /// `Space y h`: copy that reply, to paste where the answer goes.
    pub(super) fn copy_reply(&mut self) {
        let (reply, passages) = match self.reply() {
            Ok(reply) => reply,
            Err(none) => return self.message = Some(none),
        };
        let what = match passages {
            1 => "1 passage".to_string(),
            n => format!("{n} passages"),
        };
        let to = match crate::claude::is_conversation(self.tab.path()) {
            true => ": paste it to Claude",
            false => "",
        };
        self.message = Some(match self.copy(&reply) {
            Ok(()) => format!("Copied a reply that quotes {what}{to}"),
            Err(e) => e,
        });
    }

    pub(super) fn draw_note(&self, f: &mut Frame, area: Rect) {
        let Some(note) = &self.note else { return };
        let width = area.width.saturating_sub(4).clamp(20, 72).min(area.width);
        // A column stays free for the cursor.
        let lines = wrapped(&note.edit.text, usize::from(width.saturating_sub(3)).max(1));
        let height = (lines.len() as u16 + 2).max(5).min(area.height);
        // Below the highlight, else above it.
        let l = &self.tab.layout;
        let own = |a: &&Anchor| a.kind == AnchorKind::Own && l.own[a.id].id == note.id;
        let row = |line: usize| {
            let row = line.saturating_sub(self.tab.reader.top);
            area.y + u16::try_from(row).unwrap_or(u16::MAX).min(area.height)
        };
        let (top, bottom) = l.anchors.iter().find(own).map_or((area.y, area.y), |a| {
            (
                row(l.screen_pos(a.start).line),
                row(l.screen_pos(a.end).line) + 1,
            )
        });
        let y = if bottom + height <= area.bottom() {
            bottom
        } else if top >= area.y + height {
            top - height
        } else {
            area.bottom() - height
        };
        let rect = Rect {
            x: area.x + (area.width - width) / 2,
            y,
            width,
            height,
        };
        super::draw::clear(f, rect);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(crate::theme::accent())
            .title(" Note ")
            .title_bottom(Line::styled(
                " Esc keeps it · Enter new line · Ctrl-c cancels ",
                crate::theme::muted(),
            ));
        let inner = block.inner(rect);
        let rows = usize::from(inner.height);
        let first = lines.len().saturating_sub(rows);
        let shown: Vec<Line> = lines[first..].iter().map(|s| Line::raw(&**s)).collect();
        let last = shown.last().map_or(0, Line::width) as u16;
        let row = shown.len().saturating_sub(1) as u16;
        f.render_widget(Paragraph::new(shown).block(block), rect);
        if inner.height > 0 && inner.width > 0 {
            f.set_cursor_position((
                (inner.x + last).min(inner.right() - 1),
                (inner.y + row).min(inner.bottom() - 1),
            ));
        }
    }
}

/// `text` in lines of `width` columns, broken after spaces where it can be.
/// Nothing is left out: the last line ends where the cursor is. A space may
/// stand past the end.
fn wrapped(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for typed in text.split('\n') {
        let mut line = String::new();
        for c in typed.chars() {
            let room = width + usize::from(c == ' ');
            if line.width() + c.width().unwrap_or(0) > room {
                let rest = line.rfind(' ').map(|i| line.split_off(i + 1));
                let rest = rest.unwrap_or_default();
                lines.push(std::mem::replace(&mut line, rest));
            }
            line.push(c);
        }
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_wraps_at_its_words() {
        assert_eq!(wrapped("", 8), [""]);
        assert_eq!(wrapped("sow peas now", 8), ["sow peas ", "now"]);
        assert_eq!(wrapped("a\n\nb\n", 8), ["a", "", "b", ""]);
        assert_eq!(wrapped("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrapped("板块重建", 5), ["板块", "重建"]);
        assert_eq!(wrapped("four five", 4), ["four ", "five"]);
    }
}

//! The reader's own highlights and notes. They are kept beside wodu's
//! settings, by the document's path, and never written into the document.
//! Each keeps its words and a little of the text around them, and is found
//! again by those when the document changes.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::layout::{DocLayout, TextPos};

/// Characters kept from each side of a highlight.
pub(crate) const AROUND: usize = 32;
/// Words this short stand in many places: the text around them must agree.
pub(crate) const SHORT: usize = 12;
/// The least text on each side that places a highlight whose own words
/// changed.
const ENOUGH: usize = 8;

/// The colours, those of Zotero and with the letters of Zotero Vim Plus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ink {
    Yellow,
    Red,
    Green,
    Blue,
    Purple,
    Magenta,
    Orange,
    Gray,
}

impl Ink {
    pub fn from_letter(letter: char) -> Option<Self> {
        Some(match letter {
            'y' => Ink::Yellow,
            'r' => Ink::Red,
            'g' => Ink::Green,
            'b' => Ink::Blue,
            'p' => Ink::Purple,
            'm' => Ink::Magenta,
            'o' => Ink::Orange,
            's' => Ink::Gray,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Ink::Yellow => "yellow",
            Ink::Red => "red",
            Ink::Green => "green",
            Ink::Blue => "blue",
            Ink::Purple => "purple",
            Ink::Magenta => "magenta",
            Ink::Orange => "orange",
            Ink::Gray => "grey",
        }
    }

    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            Ink::Yellow => (255, 212, 0),
            Ink::Red => (255, 102, 102),
            Ink::Green => (95, 178, 54),
            Ink::Blue => (46, 168, 229),
            Ink::Purple => (162, 138, 229),
            Ink::Magenta => (229, 110, 238),
            Ink::Orange => (241, 152, 55),
            Ink::Gray => (170, 170, 170),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Highlight {
    pub id: u64,
    /// When it was made, local time: `2026-12-30T09:15:00`.
    pub made: String,
    pub ink: Ink,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The words, those of each block apart.
    pub text: Vec<String>,
    /// The text just before and after, in the same block.
    #[serde(default)]
    pub before: String,
    #[serde(default)]
    pub after: String,
    /// Where it was.
    pub at: TextPos,
}

impl Highlight {
    /// A highlight of the text from `start` to `end`, both inclusive,
    /// without the white space at its ends. None when that leaves nothing.
    pub fn new(l: &DocLayout, start: TextPos, end: TextPos, ink: Ink) -> Option<Self> {
        let mut first = None;
        let mut last = TextPos::default();
        let blocks = l.blocks.iter().enumerate().take(end.block + 1);
        for (block, b) in blocks.skip(start.block) {
            let from = if block == start.block { start.ch } else { 0 };
            let chars = &b.chars;
            let to = if block == end.block {
                (end.ch + 1).min(chars.len())
            } else {
                chars.len()
            };
            for (ch, c) in chars.iter().enumerate().take(to).skip(from) {
                if !c.is_whitespace() {
                    last = TextPos { block, ch };
                    first.get_or_insert(last);
                }
            }
        }
        let first = first?;
        let text = (first.block..=last.block)
            .filter(|&b| l.blocks[b].len > 0)
            .map(|b| {
                let chars = &l.blocks[b].chars;
                let from = if b == first.block { first.ch } else { 0 };
                let to = if b == last.block {
                    last.ch + 1
                } else {
                    chars.len()
                };
                chars[from..to].iter().collect()
            })
            .collect();
        let head = &l.blocks[first.block].chars[..first.ch];
        let tail = &l.blocks[last.block].chars[last.ch + 1..];
        let now = jiff::Zoned::now();
        Some(Highlight {
            id: u64::try_from(now.timestamp().as_nanosecond()).unwrap_or_default(),
            made: now.strftime("%Y-%m-%dT%H:%M:%S").to_string(),
            ink,
            note: String::new(),
            text,
            before: head[head.len().saturating_sub(AROUND)..].iter().collect(),
            after: tail[..tail.len().min(AROUND)].iter().collect(),
            at: first,
        })
    }

    /// This highlight, just read from `l`, without the numbers the reader
    /// puts before headings: a document mostly does not hold them.
    pub fn without_numbers(mut self, l: &DocLayout) -> Self {
        let number = |block: usize| l.blocks[block].number;
        let blocks = (self.at.block..l.blocks.len()).filter(|b| l.blocks[*b].len > 0);
        let parts = self.text.iter().zip(blocks).enumerate();
        let bare = parts.map(|(i, (part, block))| {
            let from = if i == 0 { self.at.ch } else { 0 };
            let cut = number(block).saturating_sub(from);
            part.chars().skip(cut).collect::<String>()
        });
        let bare: Vec<String> = bare.filter(|part| !part.trim().is_empty()).collect();
        if bare.is_empty() {
            return self;
        }
        let kept = self.before.chars().count();
        let cut = number(self.at.block).saturating_sub(self.at.ch.saturating_sub(kept));
        self.before = self.before.chars().skip(cut).collect();
        self.text = bare;
        self
    }

    /// The words on one line.
    pub fn words(&self) -> String {
        let words = self.text.iter().flat_map(|t| t.split_whitespace());
        words.collect::<Vec<_>>().join(" ")
    }

    /// Where it is in `l`, both ends inclusive. None when its text is gone.
    pub fn find(&self, l: &DocLayout) -> Option<(TextPos, TextPos)> {
        let pieces: Vec<Vec<char>> = self.text.iter().map(|t| t.chars().collect()).collect();
        let first = pieces.first().filter(|p| !p.is_empty())?;
        let around = self.before.chars().count() + self.after.chars().count();
        let agrees = |start: TextPos, end: TextPos| {
            let head = l.blocks[start.block].chars[..start.ch].iter().rev();
            let tail = l.blocks[end.block].chars[end.ch + 1..].iter();
            let same = |a: &(char, &char)| a.0 == *a.1;
            self.before.chars().rev().zip(head).take_while(same).count()
                + self.after.chars().zip(tail).take_while(same).count()
        };
        // Most often nothing has changed.
        if let Some(end) = matches_at(l, self.at, &pieces) {
            if agrees(self.at, end) == around {
                return Some((self.at, end));
            }
        }
        let length: usize = pieces.iter().map(Vec::len).sum();
        type Like = (usize, Reverse<(usize, usize)>);
        let mut best: Option<(Like, TextPos, TextPos)> = None;
        for (block, b) in l.blocks.iter().enumerate() {
            let mut places: Vec<usize> = if pieces.len() > 1 {
                b.len.checked_sub(first.len()).into_iter().collect()
            } else {
                let bytes = b.text.match_indices(self.text[0].as_str());
                bytes.map(|(at, _)| b.text[..at].chars().count()).collect()
            };
            places.retain(|&ch| l.blocks[block].chars[ch..].starts_with(first));
            for ch in places {
                let start = TextPos { block, ch };
                let Some(end) = matches_at(l, start, &pieces) else {
                    continue;
                };
                let agree = agrees(start, end);
                if length < SHORT && agree * 2 < around {
                    continue;
                }
                let far = (block.abs_diff(self.at.block), ch.abs_diff(self.at.ch));
                let like = (agree, Reverse(far));
                if best.as_ref().is_none_or(|(b, ..)| like > *b) {
                    best = Some((like, start, end));
                }
            }
        }
        best.map(|(_, start, end)| (start, end))
            .or_else(|| self.between(l, length))
    }

    /// Its words changed, but the text on both sides did not: what stands
    /// between them now.
    fn between(&self, l: &DocLayout, length: usize) -> Option<(TextPos, TextPos)> {
        let (before, after) = (self.before.trim_start(), self.after.trim_end());
        let enough = |s: &str| s.chars().count() >= ENOUGH;
        if self.text.len() != 1 || !enough(before) || !enough(after) {
            return None;
        }
        let near = |b: &usize| b.abs_diff(self.at.block);
        let mut blocks: Vec<usize> = (0..l.blocks.len()).collect();
        blocks.sort_by_key(near);
        blocks.into_iter().find_map(|block| {
            let text = &l.blocks[block].text;
            let from = text.find(before)? + before.len();
            let now = &text[from..from + text[from..].find(after)?];
            let count = now.chars().count();
            if now.trim().is_empty() || count > length * 3 + 20 {
                return None;
            }
            let ch = text[..from].chars().count();
            let end = ch + count - 1;
            Some((TextPos { block, ch }, TextPos { block, ch: end }))
        })
    }
}

/// The last character of `pieces` when they stand at `start`: the first to
/// the end of its block, the next ones each a block, the last at the start
/// of one.
fn matches_at(l: &DocLayout, start: TextPos, pieces: &[Vec<char>]) -> Option<TextPos> {
    let (first, rest) = pieces.split_first()?;
    let chars = &l.blocks.get(start.block)?.chars;
    let stands = chars.get(start.ch..)?.starts_with(first);
    let mut end = TextPos {
        block: start.block,
        ch: (start.ch + first.len()).checked_sub(1)?,
    };
    if !stands || !rest.is_empty() && end.ch + 1 != chars.len() {
        return None;
    }
    let mut blocks = (start.block + 1..l.blocks.len()).filter(|&b| l.blocks[b].len > 0);
    for (i, piece) in rest.iter().enumerate() {
        let block = blocks.next()?;
        let chars = &l.blocks[block].chars;
        let whole = i + 1 == rest.len() || chars.len() == piece.len();
        if !whole || !chars.starts_with(piece) {
            return None;
        }
        let ch = piece.len().checked_sub(1)?;
        end = TextPos { block, ch };
    }
    Some(end)
}

/// `list` as Markdown, in the order of the text and under its headings.
/// What is not in `l` any more comes last.
pub fn as_markdown(l: &DocLayout, name: &str, list: &[Highlight]) -> String {
    let mut found = Vec::new();
    let mut gone = Vec::new();
    for h in list {
        match h.find(l) {
            Some((start, _)) => found.push((start, h)),
            None => gone.push(h),
        }
    }
    found.sort_by_key(|(start, _)| *start);
    let mut out = format!("# Highlights in {name}\n");
    let mut under = None;
    for (start, h) in found {
        let section = l.sections.iter().rfind(|s| s.block <= start.block);
        let section = section.map(|s| s.block);
        if section != under {
            under = section;
            let title = section.map_or("", |b| l.blocks[b].text.trim());
            out.push_str(&format!("\n## {title}\n"));
        }
        let page = l.page_of(l.screen_pos(start).line).map(|(page, _)| page);
        push_markdown(&mut out, h, page);
    }
    if !gone.is_empty() {
        out.push_str("\n## No longer in the text\n");
    }
    for h in gone {
        push_markdown(&mut out, h, None);
    }
    out
}

/// `list` as a reply to whoever wrote the text: each passage quoted, and
/// the note on it below. It ends where the reply goes on.
pub fn as_reply(list: &[&Highlight]) -> String {
    let mut out = String::new();
    for h in list {
        push_quoted(&mut out, h);
        out.push('\n');
        if !h.note.trim().is_empty() {
            out.push_str(&format!("{}\n\n", h.note.trim()));
        }
    }
    out
}

/// The words of `h` as a Markdown quotation.
fn push_quoted(out: &mut String, h: &Highlight) {
    for (i, piece) in h.text.iter().enumerate() {
        if i > 0 {
            out.push_str(">\n");
        }
        for line in piece.lines() {
            out.push_str(&format!("> {line}\n"));
        }
    }
}

fn push_markdown(out: &mut String, h: &Highlight, page: Option<usize>) {
    out.push('\n');
    push_quoted(out, h);
    let page = page.map_or(String::new(), |page| format!(", p. {page}"));
    out.push_str(&format!("\n*{}{page}*\n", h.ink.name()));
    if !h.note.trim().is_empty() {
        out.push_str(&format!("\n{}\n", h.note.trim()));
    }
}

/// The file of all highlights.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    /// By the document's absolute path.
    documents: BTreeMap<String, Vec<Highlight>>,
}

/// Where highlights are kept.
pub fn file() -> Option<PathBuf> {
    let config = dirs::config_dir()?;
    Some(crate::config::app_dir(&config).join("highlights.json"))
}

fn read(file: &Path) -> Result<Kept> {
    match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text)
            .with_context(|| format!("Your highlights could not be read ({})", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Kept::default()),
        Err(e) => Err(e)
            .with_context(|| format!("Your highlights could not be read ({})", file.display())),
    }
}

/// The highlights of the document whose absolute path is `document`.
pub fn load(file: &Path, document: &Path) -> Result<Vec<Highlight>> {
    let mut kept = read(file)?;
    Ok(kept.documents.remove(&key(document)).unwrap_or_default())
}

/// Those of documents of the same name that are gone: this one may be one
/// of them, moved.
pub fn of_gone(file: &Path, document: &Path) -> Vec<Vec<Highlight>> {
    let same = |path: &Path| path.file_name() == document.file_name() && !path.exists();
    let kept = read(file).unwrap_or_default().documents.into_iter();
    kept.filter(|(path, list)| !list.is_empty() && same(Path::new(path)))
        .map(|(_, list)| list)
        .collect()
}

/// Change the highlights of `document` and keep them; how they are now. The
/// file is read again first: another wodu may have added some. One that
/// cannot be read is left as it is.
pub fn change(
    file: &Path,
    document: &Path,
    change: impl FnOnce(&mut Vec<Highlight>),
) -> Result<Vec<Highlight>> {
    let mut kept = read(file)?;
    let key = key(document);
    let list = kept.documents.entry(key.clone()).or_default();
    change(list);
    let now = list.clone();
    if now.is_empty() {
        kept.documents.remove(&key);
    }
    let save = || -> Result<()> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Written beside and moved into place, never half a file.
        let beside = file.with_extension(format!("json.{}", std::process::id()));
        std::fs::write(&beside, serde_json::to_string_pretty(&kept)?)?;
        std::fs::rename(&beside, file)?;
        Ok(())
    };
    save().context("Your highlights could not be saved")?;
    Ok(now)
}

fn key(document: &Path) -> String {
    document.to_string_lossy().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_util::*;

    fn at(block: usize, ch: usize) -> TextPos {
        TextPos { block, ch }
    }

    fn laid(texts: &[&str]) -> DocLayout {
        let d = doc(texts.iter().map(|t| para(t)).collect());
        DocLayout::build(&d, 40, &opts())
    }

    fn mark(l: &DocLayout, start: TextPos, end: TextPos) -> Highlight {
        Highlight::new(l, start, end, Ink::Yellow).unwrap()
    }

    #[test]
    fn the_numbers_of_headings_are_not_the_documents() {
        let d = doc(vec![
            para("Peas climb."),
            heading(1, "Beans", Some("2.1")),
            para("They stand."),
        ]);
        let l = DocLayout::build(&d, 40, &opts());
        let title = l.blocks.iter().position(|b| b.text == "2.1 Beans").unwrap();
        // From the paragraph before, over the number, into the title.
        let over = mark(&l, at(title - 1, 5), at(title, 6)).without_numbers(&l);
        assert_eq!(over.text, ["climb.", "Bea"]);
        assert_eq!(over.before, "Peas ");
        // What stands before the title's words is its number alone.
        let word = mark(&l, at(title, 4), at(title, 8)).without_numbers(&l);
        assert_eq!(
            (word.text, word.before.as_str()),
            (vec!["Beans".to_string()], "")
        );
        let whole = mark(&l, at(title, 0), at(title + 1, 3)).without_numbers(&l);
        assert_eq!(whole.text, ["Beans", "They"]);
        // A number alone stays as it is shown.
        let number = mark(&l, at(title, 0), at(title, 2)).without_numbers(&l);
        assert_eq!(number.text, ["2.1"]);
    }

    #[test]
    fn a_reply_quotes_each_passage_above_its_note() {
        let l = laid(&["Peas need water.", "Beans need sun."]);
        let mut first = mark(&l, at(0, 0), at(1, 4));
        first.note = " Both?\nOr one? ".into();
        let second = mark(&l, at(1, 6), at(1, 13));
        assert_eq!(
            as_reply(&[&first, &second]),
            "> Peas need water.\n>\n> Beans\n\nBoth?\nOr one?\n\n> need sun\n\n"
        );
    }

    #[test]
    fn a_highlight_moves_with_its_words() {
        let l = laid(&["Peas need water.", "Beans need water and sun."]);
        let h = mark(&l, at(1, 5), at(1, 16));
        assert_eq!((h.words().as_str(), h.at), ("need water", at(1, 6)));
        assert_eq!(h.find(&l), Some((at(1, 6), at(1, 15))));
        // The same words stand in two places: the text around them tells.
        let l = laid(&["New.", "Peas need water.", "So beans need water and sun."]);
        assert_eq!(h.find(&l), Some((at(2, 9), at(2, 18))));
        // Around it all is new: the nearest, of words that are not few.
        let l = laid(&["x", "Beans need water and sun."]);
        let long = mark(&l, at(1, 0), at(1, 19));
        let l = laid(&[
            "Do beans? Beans need water and",
            "x",
            "y",
            "Beans need water and",
        ]);
        assert_eq!(long.find(&l), Some((at(0, 10), at(0, 29))));
        assert_eq!(h.find(&laid(&["Nothing."])), None);
        assert_eq!(h.find(&laid(&[])), None);
    }

    #[test]
    fn a_short_word_is_not_found_just_anywhere() {
        let l = laid(&["Carrots like deep sand, not clay."]);
        let h = mark(&l, at(0, 18), at(0, 21));
        assert_eq!(h.words(), "sand");
        assert_eq!(h.find(&laid(&["The sand of the beach."])), None);
        let moved = laid(&["x", "Carrots like deep sand, not clay."]);
        assert_eq!(h.find(&moved), Some((at(1, 18), at(1, 21))));
    }

    #[test]
    fn edited_words_are_found_by_what_is_around_them() {
        let l = laid(&["The first frost came in early May that year."]);
        let h = mark(&l, at(0, 24), at(0, 32));
        assert_eq!(h.words(), "early May");
        let l = laid(&["x", "The first frost came in late April that year."]);
        assert_eq!(h.find(&l), Some((at(1, 24), at(1, 33))));
        assert_eq!(h.find(&laid(&["The first frost came in"])), None);
    }

    #[test]
    fn several_paragraphs_are_one_highlight() {
        let l = laid(&["Sow in May.", "", "Water well.", "Weed often."]);
        let h = mark(&l, at(0, 4), at(3, 3));
        assert_eq!(h.text, ["in May.", "Water well.", "Weed"]);
        assert_eq!(h.find(&l), Some((at(0, 4), at(3, 3))));
        let l = laid(&["New.", "Sow in May.", "Water well.", "Weed often."]);
        assert_eq!(h.find(&l), Some((at(1, 4), at(3, 3))));
        let l = laid(&["Sow in May.", "Water less.", "Weed often."]);
        assert_eq!(h.find(&l), None);
    }

    #[test]
    fn white_space_alone_is_nothing_to_highlight() {
        let l = laid(&["a   b", ""]);
        assert!(Highlight::new(&l, at(0, 1), at(0, 3), Ink::Red).is_none());
        assert!(Highlight::new(&laid(&[]), at(0, 0), at(0, 0), Ink::Red).is_none());
        let l = laid(&["板块重建", "é😀"]);
        assert_eq!(mark(&l, at(0, 2), at(1, 1)).text, ["重建", "é😀"]);
    }

    #[test]
    fn markdown_follows_the_text() {
        let d = doc(vec![
            para("Before."),
            heading(1, "Sowing", None),
            para("In May."),
            para("Or June."),
        ]);
        let l = DocLayout::build(&d, 40, &opts());
        let mut june = mark(&l, at(3, 3), at(3, 6));
        june.note = "Too late?\n\nAsk.".into();
        let mut gone = mark(&l, at(0, 0), at(0, 5));
        gone.text = vec!["Potatoes and beets".into()];
        gone.ink = Ink::Gray;
        let list = [june, gone, mark(&l, at(2, 0), at(2, 6))];
        assert_eq!(
            as_markdown(&l, "garden.md", &list),
            "# Highlights in garden.md\n\n## Sowing\n\n> In May.\n\n*yellow*\n\n> June\n\n\
             *yellow*\n\nToo late?\n\nAsk.\n\n## No longer in the text\n\n\
             > Potatoes and beets\n\n*grey*\n"
        );
    }

    #[test]
    fn highlights_are_kept_by_document() {
        let dir = std::env::temp_dir().join(format!("wodu_highlights_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("wodu").join("highlights.json");
        let l = laid(&["Sow in May."]);
        let h = mark(&l, at(0, 0), at(0, 2));
        let (one, two) = (dir.join("a/garden.md"), dir.join("b/garden.md"));
        assert!(load(&file, &one).unwrap().is_empty());
        change(&file, &one, |list| list.push(h.clone())).unwrap();
        assert_eq!(load(&file, &one).unwrap(), std::slice::from_ref(&h));
        assert!(load(&file, &two).unwrap().is_empty());
        // `a/garden.md` does not exist: it may have been moved to `b`.
        assert_eq!(of_gone(&file, &two), [[h.clone()]]);
        std::fs::create_dir_all(one.parent().unwrap()).unwrap();
        std::fs::write(&one, "").unwrap();
        assert!(of_gone(&file, &two).is_empty());
        change(&file, &one, Vec::clear).unwrap();
        assert!(!std::fs::read_to_string(&file).unwrap().contains("garden"));
        // What cannot be read is not written over.
        std::fs::write(&file, "{ broken").unwrap();
        assert!(load(&file, &one).is_err());
        assert!(change(&file, &one, |list| list.push(h)).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ broken");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

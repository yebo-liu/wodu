//! The text of a paragraph: comrak's inline nodes as runs, with pictures
//! apart, and what comrak leaves in the text: citations and tags.

use std::borrow::Cow;
use std::path::PathBuf;

use comrak::nodes::{AstNode, NodeValue};
use once_cell::sync::Lazy;
use regex::Regex;

use super::html;
use super::links::Breaks;
use super::Reader;
use crate::document::models::{
    Citation, CitationSource, CitedItem, FormattedRun, RunMeta, TextFormatting,
};
use crate::document::parsing::runs::superscript;
use crate::layout::wrap::TAG;

/// A part of a paragraph.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Run(FormattedRun),
    Picture {
        /// The address as written, or a wikilink's target.
        target: String,
        wikilink: bool,
        description: String,
        /// `|300`, in pixels.
        width: Option<u32>,
    },
    /// `![[note]]`: a note, or a part of one, to show here.
    Note {
        path: PathBuf,
        place: String,
        name: String,
    },
    /// `$$…$$`
    Math(String),
    /// `^name` at the end of a paragraph.
    Place(String),
}

/// A bracket that may cite: `[see @smith2020, p. 4; @lee2019]`.
static BRACKET: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[[^\[\]]*@[^\[\]]+\]").unwrap());
/// A citekey in such a bracket.
static KEY: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:^|[\s;,\[(–—-])@(?:\{([^}]+)\}|([\p{L}\d_][\p{L}\d_:.#$%&+?<>~/-]*))").unwrap()
});
/// A citekey in running text. One without a year is more likely a person's
/// handle.
static BARE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?:^|[\s(;,–—])(@[\p{L}_][\p{L}\d_:.#$%&+?<>~/-]*)").unwrap());
static HASHTAG: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?:^|[\s(,;])(#[\p{L}\d_/-]*[\p{L}_][\p{L}\d_/-]*)").unwrap());

/// `10^-3^`, as Pandoc writes what stands high.
static HIGH: Lazy<Regex> = Lazy::new(|| Regex::new(r"\^([^\s^]{1,12})\^").unwrap());
/// `:rocket:`
static EMOJI: Lazy<Regex> = Lazy::new(|| Regex::new(r":([a-z0-9_+-]+):").unwrap());
/// A field of Dataview's at the start of a line, `status:: growing`, and in
/// the text, `[status:: growing]`.
static FIELD: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([\p{L}\d][\p{L}\d _/'-]{0,39})::(?:\s|$)").unwrap());
static FIELD_INSIDE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[\[(]([\p{L}\d][\p{L}\d _/'-]{0,39})::\s").unwrap());

/// `text` with its small raised characters and its emoji in place of how
/// they are typed. What has no such character stays as it is.
fn typed(text: &str) -> Cow<'_, str> {
    let mut text = Cow::Borrowed(text);
    if text.contains('^') {
        let raised = HIGH.replace_all(&text, |c: &regex::Captures| {
            // `2^10^5` raises nothing.
            let (whole, high) = (c.get(0).unwrap(), &c[1]);
            let more = text[whole.end()..].starts_with(|c: char| c.is_ascii_digit());
            // `^1,2^`, as affiliations are written: there is no raised comma.
            let parts = high.split(',').map(|part| {
                let small = html::Script::Super.of(part);
                (small != part).then_some(small)
            });
            let small = parts.collect::<Option<Vec<_>>>();
            let small = small.map_or(high.to_string(), |s| s.join(","));
            match small == high || more {
                true => whole.as_str().to_string(),
                false => small,
            }
        });
        text = Cow::Owned(raised.into_owned());
    }
    if text.contains(':') {
        let shown = EMOJI.replace_all(&text, |c: &regex::Captures| {
            let whole = c.get(0).unwrap();
            // `10:100:30` is a time or a ratio.
            let joined = text[..whole.start()].ends_with(char::is_alphanumeric)
                || text[whole.end()..].starts_with(char::is_alphanumeric);
            match emojis::get_by_shortcode(&c[1]).filter(|_| !joined) {
                Some(emoji) => emoji.as_str().to_string(),
                None => whole.as_str().to_string(),
            }
        });
        text = Cow::Owned(shown.into_owned());
    }
    text
}

/// Punctuation that ends a sentence, not a key.
fn key_only(key: &str) -> &str {
    key.trim_end_matches(['.', ':', ',', ';', '?', '/', '-', '>'])
}

/// The state while walking a paragraph's nodes.
#[derive(Clone, Default)]
struct Style {
    formatting: TextFormatting,
    link: Option<String>,
    /// Inside `<sub>` or `<sup>`.
    script: Option<html::Script>,
}

pub struct Inline<'r> {
    reader: &'r mut Reader,
    pieces: Vec<Piece>,
    /// A line break in the file that joins lines, waiting for the text after.
    joins: bool,
    /// How many nodes are open.
    depth: usize,
}

impl<'r> Inline<'r> {
    /// The pieces of the inline nodes under `node`.
    pub fn read<'a>(reader: &'r mut Reader, node: &'a AstNode<'a>) -> Vec<Piece> {
        let mut inline = Inline {
            reader,
            pieces: Vec::new(),
            joins: false,
            depth: 0,
        };
        let mut style = Style::default();
        inline.children(node, &mut style);
        inline.pieces
    }

    fn children<'a>(&mut self, node: &'a AstNode<'a>, style: &mut Style) {
        if self.depth >= super::DEEPEST {
            return self.push(&text_of(node), style);
        }
        self.depth += 1;
        for child in node.children() {
            self.node(child, style);
        }
        self.depth -= 1;
    }

    /// The children in `style` changed by `change`.
    fn within<'a>(&mut self, node: &'a AstNode<'a>, style: &Style, change: impl Fn(&mut Style)) {
        let mut style = style.clone();
        change(&mut style);
        self.children(node, &mut style);
    }

    fn node<'a>(&mut self, node: &'a AstNode<'a>, style: &mut Style) {
        let value = node.data.borrow().value.clone();
        match value {
            NodeValue::Text(text) => self.text(&text, style),
            NodeValue::SoftBreak if self.joined(node) => self.joins = true,
            NodeValue::SoftBreak | NodeValue::LineBreak => self.push("\n", style),
            NodeValue::Code(code) => {
                let mut style = style.clone();
                style.formatting.code = true;
                if style.link.is_none() {
                    style.link = self.reader.vault.written(&code.literal);
                }
                self.push(&code.literal, &style);
            }
            NodeValue::Emph(_) => self.within(node, style, |s| s.formatting.italic = true),
            NodeValue::Strong(_) => self.within(node, style, |s| s.formatting.bold = true),
            NodeValue::Strikethrough(_) => {
                self.within(node, style, |s| s.formatting.strikethrough = true)
            }
            // `H~2~O`. Otherwise a tilde on each side, kept as written.
            NodeValue::Subscript => {
                let low = text_of(node);
                let small = html::Script::Sub.of(&low);
                let after = match self.pieces.last() {
                    Some(Piece::Run(last)) if !self.joins => last.text.chars().last(),
                    _ => None,
                };
                // `5~10~km` is about a number.
                if small != low && after.is_some_and(|c| c.is_alphabetic() || ")]".contains(c)) {
                    return self.push(&small, style);
                }
                self.text("~", style);
                self.children(node, style);
                self.text("~", style);
            }
            NodeValue::Highlight => self.within(node, style, |s| s.formatting.highlight = true),
            NodeValue::Underline | NodeValue::Insert => {
                self.within(node, style, |s| s.formatting.underline = true)
            }
            NodeValue::Link(link) => {
                let target = match link.url.as_str() {
                    "" => None,
                    url => Some(self.reader.vault.link(url)),
                };
                if node.first_child().is_none() {
                    // `[](note.md)`: something to see and to press.
                    let style = Style {
                        link: target,
                        ..style.clone()
                    };
                    return self.push(&link.url, &style);
                }
                self.within(node, style, |s| s.link = target.clone());
            }
            NodeValue::WikiLink(link) if link.embed => {
                let words = text_of(node);
                let (description, width) = sized(&words);
                self.picture(link.url.clone(), true, description, width, style);
            }
            NodeValue::WikiLink(link) => {
                let target = self.reader.vault.wikilink(&link.url);
                self.within(node, style, |s| s.link = Some(target.clone()));
            }
            NodeValue::Image(image) => {
                let words = text_of(node);
                let (description, width) = sized(&words);
                self.picture(image.url.clone(), false, description, width, style);
            }
            NodeValue::Math(math) if math.display_math => {
                self.join("$");
                self.pieces.push(Piece::Math(math.literal.trim().into()));
            }
            NodeValue::Math(math) => {
                let mut style = style.clone();
                style.formatting.math = crate::maths::likely(&math.literal);
                self.push(&format!("${}$", math.literal), &style)
            }
            NodeValue::FootnoteReference(reference) => {
                let Some(&note) = self.reader.notes.get(&reference.name) else {
                    return;
                };
                let run = FormattedRun {
                    text: superscript(note + 1),
                    meta: RunMeta {
                        note: Some(note),
                        ..RunMeta::default()
                    },
                    ..FormattedRun::default()
                };
                self.pieces.push(Piece::Run(run));
            }
            NodeValue::HtmlInline(tag) => self.tag(&tag, style),
            NodeValue::BlockId(id) => {
                // The space before it goes too.
                if let Some(Piece::Run(last)) = self.pieces.last_mut() {
                    last.text.truncate(last.text.trim_end().len());
                }
                self.pieces.push(Piece::Place(id.name.clone()));
            }
            NodeValue::CommentInline(_) => {}
            _ => self.children(node, style),
        }
    }

    /// A picture where it can be shown, else a link to what it names.
    fn picture(
        &mut self,
        target: String,
        wikilink: bool,
        description: String,
        width: Option<u32>,
        style: &Style,
    ) {
        if !html::is_web(&target) && super::is_picture(&target) {
            return self.pieces.push(Piece::Picture {
                target,
                wikilink,
                description,
                width,
            });
        }
        let note = match html::is_web(&target) {
            true => None,
            false => self.reader.vault.note(&target, wikilink),
        };
        if let Some((path, place)) = note {
            let of = path.file_stem().unwrap_or_default().to_string_lossy();
            let part = place.trim_start_matches(['#', '^']).replace('#', " › ");
            let name = match (description.is_empty() || description == target, &*part) {
                (false, _) => description,
                (true, "") => of.into_owned(),
                (true, part) => format!("{of} › {part}"),
            };
            return self.pieces.push(Piece::Note { path, place, name });
        }
        let link = match wikilink {
            true => self.reader.vault.wikilink(&target),
            false => self.reader.vault.link(&target),
        };
        let name = match description.is_empty() {
            true if wikilink => target,
            true => target.rsplit('/').next().unwrap_or(&target).to_string(),
            false => description,
        };
        // A badge that links somewhere goes there.
        let style = Style {
            link: style.link.clone().or(Some(link)),
            ..style.clone()
        };
        self.push(&name, &style);
    }

    fn tag(&mut self, tag: &str, style: &mut Style) {
        let Some(tag) = html::Tag::parse(tag) else {
            return;
        };
        let on = !tag.closes;
        let f = &mut style.formatting;
        match tag.name.as_str() {
            "br" => self.push("\n", style),
            "b" | "strong" => f.bold = on,
            "i" | "em" | "cite" | "var" => f.italic = on,
            "u" | "ins" => f.underline = on,
            "s" | "del" | "strike" => f.strikethrough = on,
            "mark" => f.highlight = on,
            "code" | "kbd" | "samp" => f.code = on,
            "sub" => style.script = on.then_some(html::Script::Sub),
            "sup" => style.script = on.then_some(html::Script::Super),
            "a" => {
                style.link = tag
                    .get("href")
                    .filter(|_| on)
                    .map(|url| self.reader.vault.link(url))
            }
            "img" => {
                if let Some(src) = tag.get("src") {
                    let description = tag.get("alt").unwrap_or_default().to_string();
                    let width = tag.get("width").and_then(|w| w.parse().ok());
                    self.picture(src.to_string(), false, description, width, style);
                }
            }
            _ => {}
        }
    }

    /// Text as the file has it: lines joined, paths, citations and tags
    /// found.
    fn text(&mut self, text: &str, style: &Style) {
        if let Some(script) = style.script {
            return self.push(&script.of(text), style);
        }
        if style.formatting.code {
            return self.push(text, style);
        }
        let text = &*typed(text);
        if style.link.is_some() {
            return self.push(text, style);
        }
        let text = self.field(text, style);
        let mut at = 0;
        for (start, end, target) in self.reader.vault.paths_in(text) {
            self.words(&text[at..start], style);
            let link = Style {
                link: Some(target),
                ..style.clone()
            };
            self.push(&text[start..end], &link);
            at = end;
        }
        self.words(&text[at..], style);
    }

    /// The key of a field that starts a line, and the rest of `text`. Its two
    /// colons become one.
    fn field<'t>(&mut self, text: &'t str, style: &Style) -> &'t str {
        let last = match self.pieces.last() {
            Some(Piece::Run(last)) if !self.joins => Some(last),
            Some(Piece::Run(_)) => return text,
            _ => None,
        };
        if last.is_none_or(|run| run.text.ends_with('\n')) {
            let Some(key) = FIELD.captures(text).and_then(|c| c.get(1)) else {
                return text;
            };
            self.key(key.as_str(), style);
            return &text[key.end() + 1..];
        }
        // `**status**:: growing`
        let named = last.is_some_and(|run| run.formatting.bold && run.meta.is_empty());
        let after = text.strip_prefix("::").filter(|_| named);
        match after.is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace)) {
            true => &text[1..],
            false => text,
        }
    }

    fn key(&mut self, key: &str, style: &Style) {
        let mut style = style.clone();
        style.formatting.bold = true;
        self.push(key, &style);
    }

    /// Text without links: its citations, fields and tags found.
    fn words(&mut self, text: &str, style: &Style) {
        // `[status:: growing]`: the key, and one colon.
        if let Some(key) = FIELD_INSIDE.captures(text).and_then(|c| c.get(1)) {
            self.words(&text[..key.start()], style);
            self.key(key.as_str(), style);
            return self.words(&text[key.end() + 1..], style);
        }
        let mut found: Vec<(usize, usize, Vec<CitedItem>)> = Vec::new();
        for m in BRACKET.find_iter(text) {
            let items: Vec<CitedItem> = KEY
                .captures_iter(m.as_str())
                .filter_map(|c| c.get(1).or(c.get(2)))
                .map(|key| cited(key_only(key.as_str())))
                .collect();
            if !items.is_empty() {
                found.push((m.start(), m.end(), items));
            }
        }
        for m in BARE.captures_iter(text).filter_map(|c| c.get(1)) {
            let key = key_only(m.as_str());
            let end = m.start() + key.len();
            let inside = found.iter().any(|f| f.0 < end && m.start() < f.1);
            if !inside && key.contains(|c: char| c.is_ascii_digit()) {
                found.push((m.start(), end, vec![cited(&key[1..])]));
            }
        }
        for m in HASHTAG.captures_iter(text).filter_map(|c| c.get(1)) {
            if !found.iter().any(|f| f.0 < m.end() && m.start() < f.1) {
                found.push((m.start(), m.end(), Vec::new()));
            }
        }
        found.sort_by_key(|f| f.0);

        let mut at = 0;
        for (start, end, items) in found {
            self.push(&text[at..start], style);
            at = end;
            let words = &text[start..end];
            self.join(words);
            let mut run = FormattedRun {
                text: words.to_string(),
                formatting: style.formatting.clone(),
                ..FormattedRun::default()
            };
            if items.is_empty() {
                run.formatting.tag = true;
                run.meta.link = Some(format!("{TAG}{}", &words[1..]));
            } else {
                run.meta.citation = Some(self.reader.citations.len());
                self.reader.citations.push(Citation {
                    source: CitationSource::Citekey,
                    bibliography: false,
                    text: words.to_string(),
                    items,
                });
            }
            self.pieces.push(Piece::Run(run));
        }
        self.push(&text[at..], style);
    }

    /// Whether the line break `node` only parts the source.
    fn joined<'a>(&self, node: &'a AstNode<'a>) -> bool {
        match self.reader.vault.breaks {
            Breaks::Keep => false,
            Breaks::Join => true,
            Breaks::Meant => {
                let line = node.data.borrow().sourcepos.start.line;
                !self.reader.breaks.contains(&line)
            }
        }
    }

    /// The space a joined line break becomes before `next`. Chinese and
    /// Japanese have none between lines.
    fn join(&mut self, next: &str) {
        if !std::mem::take(&mut self.joins) {
            return;
        }
        let Some(Piece::Run(last)) = self.pieces.last_mut() else {
            return;
        };
        let wide = |c: Option<char>| c.is_some_and(|c| ('\u{2E80}'..='\u{9FFF}').contains(&c));
        if !(wide(last.text.chars().last()) && wide(next.chars().next())) {
            last.text.push(' ');
        }
    }

    fn push(&mut self, text: &str, style: &Style) {
        if text.is_empty() {
            return;
        }
        self.join(text);
        let run = FormattedRun {
            text: text.to_string(),
            formatting: style.formatting.clone(),
            meta: RunMeta {
                link: style.link.clone(),
                ..RunMeta::default()
            },
        };
        match self.pieces.last_mut() {
            Some(Piece::Run(last))
                if last.formatting == run.formatting && last.meta == run.meta =>
            {
                last.text.push_str(text)
            }
            _ => self.pieces.push(Piece::Run(run)),
        }
    }
}

fn cited(key: &str) -> CitedItem {
    CitedItem {
        citekey: Some(key.to_string()),
        ..CitedItem::default()
    }
}

/// The plain text under `node`.
pub fn text_of<'a>(node: &'a AstNode<'a>) -> String {
    let mut out = String::new();
    for n in node.descendants().skip(1) {
        match &n.data.borrow().value {
            NodeValue::Text(text) => out.push_str(text),
            NodeValue::Code(code) => out.push_str(&code.literal),
            NodeValue::Math(math) => out.push_str(&format!("${}$", math.literal)),
            NodeValue::SoftBreak | NodeValue::LineBreak => out.push(' '),
            _ => {}
        }
    }
    out
}

/// A picture's words and its width: `A map|300`, `300`, `300x200`.
fn sized(words: &str) -> (String, Option<u32>) {
    let (rest, last) = match words.rsplit_once('|') {
        Some((rest, last)) => (rest, last),
        None => ("", words),
    };
    let width = last.trim().split('x').next().unwrap_or_default();
    match width.parse() {
        Ok(width) => (rest.trim().to_string(), Some(width)),
        Err(_) => (words.trim().to_string(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_after_a_bar() {
        assert_eq!(sized("A map|300"), ("A map".into(), Some(300)));
        assert_eq!(sized("300x200"), ("".into(), Some(300)));
        assert_eq!(sized("Figure 3"), ("Figure 3".into(), None));
        assert_eq!(sized("a|b"), ("a|b".into(), None));
    }
}

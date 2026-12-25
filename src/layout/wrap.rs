//! Word wrapping of formatted runs.
//!
//! Graphemes are buffered into words until a space or newline, so a word that
//! does not fit moves to the next line whole. A word wider than the whole line
//! (a long URL or DOI) is split across lines rather than clipped.

use ratatui::style::{Color, Modifier, Style};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::document::{FormattedRun, RevisionKind, RunMeta, TextFormatting};

/// How the target of a link to nothing starts (see `RunMeta::link`).
pub const MISSING: &str = "missing:";
/// What the link of a `#tag` starts with; the tag follows.
pub const TAG: &str = "tag:";

/// A link's address for the reader to see: a tag as it is written.
pub fn shown_address(link: &str) -> String {
    match link.strip_prefix(TAG) {
        Some(tag) => format!("#{tag}"),
        None => link.to_string(),
    }
}

/// One grapheme of a paragraph, with its style and source char index.
pub struct Grapheme<'a> {
    pub s: &'a str,
    pub style: Style,
    pub ch: usize,
    pub width: usize,
}

/// Style for a run's formatting (colour only when `color` is on).
pub fn run_style(f: &TextFormatting, color: bool) -> Style {
    let mut style = Style::default();
    if f.bold {
        style = style.add_modifier(Modifier::BOLD);
    }
    if f.italic {
        style = style.add_modifier(Modifier::ITALIC);
    }
    if f.underline {
        style = style.add_modifier(Modifier::UNDERLINED);
    }
    if f.strikethrough {
        style = style.add_modifier(Modifier::CROSSED_OUT);
    }
    if color {
        if let Some(c) = f.color.as_deref().and_then(hex_to_color) {
            style = style.fg(c);
        }
    }
    style
}

/// `style` with the review marks of `meta`: insertions underlined, deletions
/// struck through, and with colour: insertions green, deletions red,
/// commented text on a dim yellow background, links in the accent colour and
/// underlined, citations and tags in the accent colour, code on a fill.
pub fn review_style(
    mut style: Style,
    meta: &RunMeta,
    color: bool,
    background: crate::theme::Background,
) -> Style {
    if let Some(rev) = &meta.change {
        let (m, c) = match rev.kind {
            RevisionKind::Insert => (Modifier::UNDERLINED, Color::Green),
            RevisionKind::Delete => (Modifier::CROSSED_OUT, Color::Red),
        };
        style = style.add_modifier(m);
        if color {
            style = style.fg(c);
        }
    }
    if meta.link.as_deref().is_some_and(|l| l.starts_with(MISSING)) {
        style = style.add_modifier(Modifier::DIM);
        if color {
            style = style.fg(background.muted());
        }
    } else if let Some(link) = &meta.link {
        if !link.starts_with(TAG) {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        if color && meta.change.is_none() {
            style = style.fg(background.accent());
        }
    }
    if color && meta.change.is_none() && (meta.citation.is_some() || meta.note.is_some()) {
        style = style.fg(background.accent());
    }
    if color && !meta.comments.is_empty() {
        style = style.bg(background.comment());
    }
    style
}

/// "#RRGGBB" to a ratatui colour.
pub fn hex_to_color(hex: &str) -> Option<Color> {
    let (r, g, b) = crate::color::parse_hex_rgb(hex)?;
    Some(Color::Rgb(r, g, b))
}

/// A tab in running text is a space: a terminal would drop it.
fn shown(g: &str) -> &str {
    match g {
        "\t" => " ",
        g => g,
    }
}

/// Split runs into graphemes, numbering source chars from 0.
pub fn graphemes(
    runs: &[FormattedRun],
    color: bool,
    background: crate::theme::Background,
) -> Vec<Grapheme<'_>> {
    let mut out = Vec::new();
    let mut ch = 0;
    for run in runs {
        let mut style = run_style(&run.formatting, color);
        if color && run.formatting.code {
            style = style.bg(background.fill());
        }
        let mut style = review_style(style, &run.meta, color, background);
        if run.formatting.highlight {
            style = if color {
                style.bg(background.comment())
            } else {
                style.add_modifier(Modifier::REVERSED)
            };
        }
        for g in run.text.graphemes(true) {
            out.push(Grapheme {
                s: shown(g),
                style,
                ch,
                width: shown(g).width(),
            });
            ch += g.chars().count();
        }
    }
    out
}

/// Graphemes of a plain string in one style.
pub fn plain_graphemes(text: &str, style: Style) -> Vec<Grapheme<'_>> {
    let mut out = Vec::new();
    let mut ch = 0;
    for g in text.graphemes(true) {
        out.push(Grapheme {
            s: shown(g),
            style,
            ch,
            width: shown(g).width(),
        });
        ch += g.chars().count();
    }
    out
}

/// A Chinese or Japanese character, or their punctuation.
pub fn is_cjk(c: char) -> bool {
    matches!(c, '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FE30}'..='\u{FE4F}'
        | '\u{FF00}'..='\u{FFEF}' | '\u{20000}'..='\u{3FFFF}')
}

/// Whether a line may end between `a` and `b`, which no space parts: beside
/// a Chinese or Japanese character, but not before a comma or a closing
/// bracket, nor after an opening one.
fn parts(a: &str, b: &str) -> bool {
    let (Some(a), Some(b)) = (a.chars().next_back(), b.chars().next()) else {
        return false;
    };
    (is_cjk(a) || is_cjk(b))
        && !"，。、；：？！）》」』】〉〕］｝”’…—～·ー々％,.;:?!)]}%'\"".contains(b)
        && !"（《「『【〈〔［｛“‘([{#@$￥¥".contains(a)
}

/// Wrap graphemes to `width` columns. Returns, per line, the indices of the
/// graphemes drawn on it. Newlines end a line and are not drawn; a space that
/// would overflow a full line is dropped. Always returns at least one line.
pub fn wrap(gs: &[Grapheme], width: usize) -> Vec<Vec<usize>> {
    if width == 0 {
        return vec![Vec::new()];
    }
    let mut w = Wrapper {
        gs,
        width,
        lines: Vec::new(),
        line: Vec::new(),
        line_w: 0,
        word: Vec::new(),
        word_w: 0,
    };
    for (i, g) in gs.iter().enumerate() {
        if g.s == " " || g.s == "\n" {
            w.flush_word();
            if g.s == "\n" {
                w.break_line();
            } else if w.line_w < width {
                w.line.push(i);
                w.line_w += 1;
            }
        } else {
            if w.word.last().is_some_and(|&last| parts(gs[last].s, g.s)) {
                w.flush_word();
            }
            w.word.push(i);
            w.word_w += g.width;
        }
    }
    w.flush_word();
    if !w.line.is_empty() || w.lines.is_empty() {
        w.break_line();
    }
    w.lines
}

struct Wrapper<'a, 'g> {
    gs: &'a [Grapheme<'g>],
    width: usize,
    lines: Vec<Vec<usize>>,
    line: Vec<usize>,
    line_w: usize,
    word: Vec<usize>,
    word_w: usize,
}

impl Wrapper<'_, '_> {
    fn break_line(&mut self) {
        self.lines.push(std::mem::take(&mut self.line));
        self.line_w = 0;
    }

    fn flush_word(&mut self) {
        if self.word.is_empty() {
            return;
        }
        if self.line_w + self.word_w > self.width && self.line_w > 0 {
            self.break_line();
        }
        if self.word_w > self.width {
            // Too wide for any line: split it.
            for i in std::mem::take(&mut self.word) {
                let gw = self.gs[i].width;
                if self.line_w + gw > self.width && self.line_w > 0 {
                    self.break_line();
                }
                self.line.push(i);
                self.line_w += gw;
            }
        } else {
            self.line.append(&mut self.word);
            self.line_w += self.word_w;
        }
        self.word.clear();
        self.word_w = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap_text(s: &str, width: usize) -> Vec<String> {
        let gs = plain_graphemes(s, Style::default());
        wrap(&gs, width)
            .into_iter()
            .map(|l| l.iter().map(|&i| gs[i].s).collect())
            .collect()
    }

    #[test]
    fn moves_whole_word_to_next_line() {
        assert_eq!(wrap_text("hello world", 8), vec!["hello ", "world"]);
    }

    #[test]
    fn chinese_breaks_between_characters() {
        // Not a word to be moved whole to the next line.
        assert_eq!(wrap_text("Li: 板块重建", 8), ["Li: 板块", "重建"]);
        assert_eq!(wrap_text("和Merdith模型", 9), ["和Merdith", "模型"]);
        assert_eq!(wrap_text("和Merdith模型", 8), ["和", "Merdith", "模型"]);
        // No line starts with a comma or ends with an open bracket.
        assert_eq!(wrap_text("板块，重建", 4), ["板", "块，", "重建"]);
        assert_eq!(wrap_text("板块（重建）", 6), ["板块", "（重", "建）"]);
    }

    #[test]
    fn does_not_split_short_words() {
        assert_eq!(wrap_text("aaa bbb ccc", 7), vec!["aaa bbb", "ccc"]);
    }

    #[test]
    fn splits_a_word_wider_than_the_line() {
        assert_eq!(
            wrap_text("see https://doi.org/10.1/abc now", 10),
            vec!["see ", "https://do", "i.org/10.1", "/abc now"]
        );
    }

    #[test]
    fn newline_ends_a_line() {
        assert_eq!(wrap_text("one\ntwo", 20), vec!["one", "two"]);
    }

    #[test]
    fn zero_width_gives_one_empty_line() {
        assert_eq!(wrap_text("abc", 0), vec![""]);
    }

    #[test]
    fn empty_text_gives_one_empty_line() {
        assert_eq!(wrap_text("", 10), vec![""]);
    }
}

//! Which line breaks in a paragraph its author meant. Standard Markdown joins
//! the lines, for the sake of text wrapped at a column by an editor; but in a
//! chat, an address or a list of facts each line is one by itself.

use std::collections::HashSet;

use comrak::nodes::{AstNode, NodeValue};
use once_cell::sync::Lazy;
use regex::Regex;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::layout::wrap::is_cjk;

/// Editors wrap at a column between these.
const COLUMNS: std::ops::RangeInclusive<usize> = 40..=130;

/// Wrapped lines edited since, and list items, end so far before the column.
const RAGGED: usize = 12;

/// What a line of its own starts with: a stamp, a name and a colon.
static LABEL: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(?:[*_]{1,2})?[^\s:：.,;!?][^:：.,;!?]{0,30}[:：]").unwrap());

/// A line break in the text, after line `line`, counted from 1.
struct Break {
    line: usize,
    /// The next word had no room: where an editor would have broken it.
    full: bool,
    /// The lines on both sides start in one way.
    alike: bool,
}

/// The lines of `text` after which the break is meant: all of them, but in a
/// file wrapped at a column only those between lines that start alike.
pub fn meant<'a>(text: &str, root: &'a AstNode<'a>) -> HashSet<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let breaks: Vec<Break> = root
        .descendants()
        .filter(|n| matches!(n.data.borrow().value, NodeValue::Paragraph))
        .flat_map(|n| {
            let at = n.data.borrow().sourcepos;
            let paragraph = lines.get(at.start.line.max(1) - 1..at.end.line.min(lines.len()));
            breaks(paragraph.unwrap_or_default(), at.start.line)
        })
        .collect();
    let full = breaks.iter().filter(|b| b.full && !b.alike).count();
    let wrapped = full * 2 >= breaks.len();
    breaks
        .iter()
        .filter(|b| !wrapped || b.alike)
        .map(|b| b.line)
        .collect()
}

/// The breaks in a paragraph whose first line is number `first`.
fn breaks(lines: &[&str], first: usize) -> Vec<Break> {
    let width = |line: &str| line.trim_end().width();
    let widest = lines.iter().map(|l| width(l)).max().unwrap_or(0);
    let column = COLUMNS.contains(&widest);
    let breaks = lines.windows(2).enumerate().map(|(i, pair)| {
        let (this, next) = (words(pair[0]), words(pair[1]));
        Break {
            line: first + i,
            full: column && width(pair[0]) + first_word(next) + RAGGED > widest,
            alike: this.starts_with('[') && next.starts_with('[')
                || LABEL.is_match(this) && LABEL.is_match(next),
        }
    });
    breaks.collect()
}

/// A line without the marks of the quote or list it stands in.
fn words(line: &str) -> &str {
    let line = line.trim_start_matches([' ', '\t', '>']);
    ["- [ ] ", "- [x] ", "- ", "* ", "+ "]
        .iter()
        .find_map(|mark| line.strip_prefix(mark))
        .unwrap_or(line)
}

/// The width of what cannot be parted at the start of `line`.
fn first_word(line: &str) -> usize {
    match line.chars().next() {
        Some(c) if is_cjk(c) => c.width().unwrap_or(0),
        _ => line
            .split(|c: char| c.is_whitespace() || is_cjk(c))
            .next()
            .map_or(0, UnicodeWidthStr::width),
    }
}

//! Mermaid diagrams drawn with lines and letters. The drawing is done by
//! `mermaid-text`; here it is kept from doing harm: a diagram that takes too
//! long, that it cannot read, or that loses words is shown as code.

pub mod picture;
mod tint;

use std::collections::HashMap;
use std::sync::mpsc::channel;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use mermaid_text::{Error, RenderOptions};
use regex::Regex;
use unicode_width::UnicodeWidthStr;

/// The longest a diagram may take. The reader waits for it.
const PATIENCE: Duration = Duration::from_millis(500);
/// Drawings kept: each window size has its own.
const KEPT: usize = 256;

/// Why a diagram is shown as code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The window is narrower than the drawing.
    Wide,
    /// Words on its arrows would be missing.
    Loses,
    /// It is not a diagram that can be drawn.
    Unknown,
}

pub type Drawing = Result<Vec<String>, Why>;

type Drawings = HashMap<(String, usize), Arc<Drawing>>;
static DRAWN: LazyLock<Mutex<Drawings>> = LazyLock::new(Default::default);

/// Whether a code block with this after its fence is a diagram.
pub fn is_mermaid(language: Option<&str>) -> bool {
    language.is_some_and(|l| l.eq_ignore_ascii_case("mermaid"))
}

/// The rows of the diagram `source`, at most `width` columns wide.
pub fn draw(source: &str, width: usize) -> Arc<Drawing> {
    let key = (source.to_string(), width);
    if let Ok(drawn) = DRAWN.lock() {
        if let Some(known) = drawn.get(&key) {
            return known.clone();
        }
    }
    // On a thread of its own, which may be left behind or come to grief.
    let (send, receive) = channel();
    let text = source.to_string();
    let _ = std::thread::Builder::new().spawn(move || {
        let _ = send.send(rendered(&text, width));
    });
    let drawing = receive.recv_timeout(PATIENCE).unwrap_or(Err(Why::Unknown));
    let drawing = Arc::new(drawing);
    if let Ok(mut drawn) = DRAWN.lock() {
        if drawn.len() >= KEPT {
            drawn.clear();
        }
        drawn.insert(key, drawing.clone());
    }
    drawing
}

fn rendered(source: &str, width: usize) -> Drawing {
    match at_most(source, width) {
        // Boxes side by side may fit one below the other.
        Err(Why::Wide) => match downwards(source) {
            Some(source) => at_most(&source, width),
            None => Err(Why::Wide),
        },
        drawing => drawing,
    }
}

/// The flowchart `source`, which goes from side to side, going down.
fn downwards(source: &str) -> Option<String> {
    static ACROSS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?mi)^(\s*(?:flowchart|graph)\s+)(LR|RL)\b").expect("a valid pattern")
    });
    ACROSS
        .is_match(source)
        .then(|| ACROSS.replace(source, "${1}TD").into_owned())
}

fn at_most(source: &str, width: usize) -> Drawing {
    let options = RenderOptions {
        max_width: Some(width),
        ..RenderOptions::default()
    };
    let text = match mermaid_text::render_with_options(source, &options) {
        Ok(text) => text,
        Err(Error::TooWide { .. }) => return Err(Why::Wide),
        Err(_) => return Err(Why::Unknown),
    };
    let mut rows: Vec<String> = text.lines().map(|l| l.trim_end().to_string()).collect();
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    let blank = rows.iter().take_while(|r| r.is_empty()).count();
    rows.drain(..blank);
    if loses_words(source, &rows) {
        return Err(Why::Loses);
    }
    if has_long_arrows(source) {
        shorten(&mut rows);
    }
    if rows.is_empty() {
        return Err(Why::Unknown);
    }
    if rows.iter().any(|r| r.width() > width) {
        return Err(Why::Wide);
    }
    Ok(rows)
}

/// Whether `source` is boxes joined by arrows. In a chart, the distance
/// between two rows means something.
fn has_long_arrows(source: &str) -> bool {
    static BOXES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?mi)^\s*(flowchart|graph|stateDiagram|classDiagram|erDiagram)\b")
            .expect("a valid pattern")
    });
    BOXES.is_match(source)
}

/// Whether words on the arrows of a flowchart are not in its drawing: there
/// is no room for them in a narrow subgraph.
fn loses_words(source: &str, rows: &[String]) -> bool {
    static FLOWCHART: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?mi)^\s*(flowchart|graph)\b").expect("a valid pattern"));
    static ON_ARROWS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\|([^|\n]+)\||(?:--|==|-\.)[ \t]+([^|>\n]*?[^|>\n \t])[ \t]+(?:--|==|\.-)")
            .expect("a valid pattern")
    });
    if !FLOWCHART.is_match(source) {
        return false;
    }
    let mut wanted: HashMap<String, usize> = HashMap::new();
    for on_arrow in ON_ARROWS.captures_iter(source) {
        let text = on_arrow.get(1).or(on_arrow.get(2));
        let text = text
            .map_or("", |m| m.as_str())
            .replace("<br/>", " ")
            .replace("<br>", " ");
        for word in words(&text).filter(|w| w.chars().count() > 1) {
            *wanted.entry(word.to_string()).or_default() += 1;
        }
    }
    let drawn = rows.join("\n");
    for word in words(&drawn) {
        if let Some(n) = wanted.get_mut(word) {
            *n = n.saturating_sub(1);
        }
    }
    wanted.values().any(|&n| n > 0)
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

/// Leave one of the rows, alike and following each other, where lines only
/// go down.
fn shorten(rows: &mut Vec<String>) {
    let only_down = |row: &str| {
        row.chars()
            .all(|c| matches!(c, ' ' | '│' | '┃' | '║' | '┆' | '┊'))
    };
    rows.dedup_by(|row, above| row == above && only_down(row));
}

/// What a character of a drawing is, for its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Boxes, arrows and the empty part of a bar.
    Line,
    Bar,
    Word,
}

pub fn part(g: &str) -> Part {
    match g.chars().next() {
        Some('\u{2591}'..='\u{2593}' | '\u{2500}'..='\u{257f}') => Part::Line,
        Some('\u{2580}'..='\u{259f}') => Part::Bar,
        Some('\u{25a0}'..='\u{25ff}' | '\u{2190}'..='\u{21ff}') => Part::Line,
        _ => Part::Word,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(source: &str, width: usize) -> String {
        draw(source, width).as_ref().clone().unwrap().join("\n")
    }

    #[test]
    fn a_flowchart_is_drawn() {
        let drawn = text("flowchart LR\n  A[Survey] --> B[Map]", 60);
        assert_eq!(drawn.lines().count(), 3, "{drawn}");
        assert!(drawn.contains("│ Survey │"), "{drawn}");
        assert!(drawn.contains("▸│ Map │"), "{drawn}");
    }

    #[test]
    fn a_wide_flowchart_goes_down_instead() {
        let source =
            "flowchart LR\n  A[Survey the dunes] --> B[Trace the crests] --> C[Fit a rate]";
        let across = text(source, 100);
        let down = text(source, 30);
        assert!(across.lines().count() < down.lines().count(), "{down}");
        assert!(down.lines().all(|l| l.width() <= 30), "{down}");
        assert_eq!(*draw(source, 8), Err(Why::Wide));
    }

    #[test]
    fn arrows_are_short_and_whole() {
        let drawn = text(
            "flowchart TD\n  A[One] --> B[Two]\n  A -->|why| C[Three]",
            60,
        );
        let rows: Vec<&str> = drawn.lines().collect();
        assert!(rows.windows(2).all(|r| r[0] != r[1]), "{drawn}");
        assert!(rows.len() < 14, "{drawn}");
        for words in ["One", "Two", "Three", "why"] {
            assert!(drawn.contains(words), "{drawn}");
        }
        // The rows of a chart stay as they are.
        assert!(!has_long_arrows("xychart-beta\n  line [1, 2]"));
        assert!(has_long_arrows("%% note\nstateDiagram-v2\n  a --> b"));
    }

    #[test]
    fn words_on_arrows_are_not_lost() {
        let source = "flowchart TD\n  subgraph S\n  A[x1] -- in house --> B[x2]\n  end";
        assert_eq!(*draw(source, 80), Err(Why::Loses));
        let free = "flowchart TD\n  A[x1] -- in house --> B[x2]\n  B -.->|not<br/>here| C";
        assert!(text(free, 80).contains("in house"));
    }

    #[test]
    fn what_is_not_a_diagram_is_left_alone() {
        for source in [
            "",
            "Dear Elin,",
            "flowchart LR\n",
            "pie\n  nonsense [",
            "\u{0}",
        ] {
            if let Err(why) = &*draw(source, 80) {
                assert_eq!(*why, Why::Unknown, "{source:?}");
            }
        }
        assert_eq!(*draw("Dear Elin,", 80), Err(Why::Unknown));
    }

    #[test]
    fn the_word_after_the_fence() {
        assert!(is_mermaid(Some("mermaid")) && is_mermaid(Some("Mermaid")));
        assert!(!is_mermaid(Some("rust")) && !is_mermaid(None));
    }

    #[test]
    fn lines_are_told_from_words() {
        assert_eq!(
            ["─", "▸", "→", "░", "█", "S", "é"].map(part),
            [
                Part::Line,
                Part::Line,
                Part::Line,
                Part::Line,
                Part::Bar,
                Part::Word,
                Part::Word
            ]
        );
    }
}

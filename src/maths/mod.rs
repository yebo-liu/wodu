//! LaTeX maths as it is read: `\alpha^2` is α², and a fraction stands on its
//! own lines. What is not known here is left to be shown as LaTeX.

mod draw;
mod line;
mod parse;
pub mod symbols;

use once_cell::sync::Lazy;
use regex::Regex;

/// How letters look.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
}

/// Text in one look.
pub type Piece = (String, Look);

/// An equation drawn on lines of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// Each with no spaces at its end.
    pub rows: Vec<Vec<Piece>>,
    /// The row that a number beside the equation goes on.
    pub base: usize,
}

/// `latex` on one line, as in running text. None when something in it is
/// not known, or needs more lines.
pub fn line(latex: &str) -> Option<Vec<Piece>> {
    line::pieces(&parse::parse(latex)?, false)
}

/// As `line`, without the looks.
pub fn plain(latex: &str) -> Option<String> {
    Some(line(latex)?.into_iter().map(|(text, _)| text).collect())
}

/// `latex` drawn in `width` columns. None when something in it is not known,
/// or it does not fit.
pub fn draw(latex: &str, width: usize) -> Option<Drawing> {
    draw::drawing(&parse::parse(latex)?, width)
}

/// The LaTeX of a run of maths, which stands between dollar signs.
pub fn inside(run: &str) -> Option<&str> {
    run.trim().strip_prefix('$')?.strip_suffix('$')
}

/// Whether what stands between two dollar signs in a text is maths, not the
/// names of a program: `$HOME/bin:$PATH`.
pub fn likely(latex: &str) -> bool {
    if latex.contains(['"', '`', '@']) {
        return false;
    }
    if latex.contains('\\') {
        return true;
    }
    // Words are only in scripts: T_{max}.
    let mut depth = 0;
    let mut letters = 0;
    for c in latex.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        letters = if c.is_ascii_alphabetic() {
            letters + 1
        } else {
            0
        };
        if letters > 2 && depth == 0 {
            return false;
        }
    }
    true
}

/// An equation as its LaTeX, or text with maths between dollar signs, on one
/// line for a list.
pub fn on_one_line(source: &str) -> String {
    let shown = |latex: &str| plain(latex).unwrap_or_else(|| latex.to_string());
    let text: String = match source.contains('$') {
        false => shown(source),
        true => (source.split('$').enumerate())
            .map(|(i, part)| if i % 2 == 1 { shown(part) } else { part.into() })
            .collect(),
    };
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Nothing but equations and a number: "$E=mc^{2}$ (1)", "(2)", "".
static EQUATION_LINE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\s*(?:\$[^$]+\$\s*)*(?:\(\s*[A-Z]?\d+(?:\.\d+)*[a-z]?\s*\))?\s*$").unwrap()
});

/// Whether `text`, with its maths as LaTeX, is an equation that stands by
/// itself, with its number or without; or nothing.
pub fn is_equation_line(text: &str) -> bool {
    EQUATION_LINE.is_match(text)
}

#[cfg(test)]
mod tests;

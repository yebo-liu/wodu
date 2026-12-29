//! Screen-line layout of a document.
//!
//! [`DocLayout::build`] turns a [`Document`] into the lines drawn for a given
//! text width. Every line remembers which text block it shows and, per
//! grapheme, which source character, so the cursor, search, selection and
//! saved positions can move between screen coordinates ([`Pos`]) and source
//! coordinates ([`TextPos`]). Source positions survive a relayout.

mod build;
mod line;
pub mod search;
#[cfg(test)]
pub mod test_util;
pub mod wrap;

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use ratatui::text::Span;
use serde::{Deserialize, Serialize};

use crate::document::{Document, Revision};
use crate::highlights::Highlight;

pub use search::{search, Match, Query};

/// A position in source text: char index `ch` in the text of block `block`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct TextPos {
    pub block: usize,
    pub ch: usize,
}

/// A screen position in layout coordinates: line index and display column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Pos {
    pub line: usize,
    pub col: u16,
}

/// One drawn grapheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// Display column where it starts.
    pub col: u16,
    /// Display width (2 for CJK).
    pub width: u8,
    /// Source char index in the line's block; None for decoration.
    pub ch: Option<usize>,
    /// First char of the grapheme.
    pub c: char,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Text,
    Blank,
    Rule,
    /// Row `row` of figure `figure` (an index into [`DocLayout::figures`]).
    Figure {
        figure: usize,
        row: u16,
    },
}

#[derive(Debug, Clone)]
pub struct VLine {
    pub spans: Vec<Span<'static>>,
    pub kind: LineKind,
    pub block: Option<usize>,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Heading(u8),
    Paragraph,
    ListItem,
    TableRow,
    Caption,
    Code,
    TextBox,
    Equation,
    Figure,
    /// The first line of a callout, `<details>` or the properties.
    Fold,
}

/// A unit of text: a paragraph, heading, list item, table row, ...
// `kind` and `text` are read by tests and by the review sidebar (later parts).
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Block {
    pub element: usize,
    pub kind: BlockKind,
    /// Plain, unwrapped text (what yank and search see).
    pub text: String,
    /// `text` as chars, for char-indexed access.
    pub chars: Vec<char>,
    /// Length of `text` in chars.
    pub len: usize,
    /// Lines that show this block.
    pub lines: Range<usize>,
    /// False for table rows after the first row of their table, so `{` `}`
    /// treat a table as one paragraph.
    pub para_start: bool,
    /// An equation that stands by itself, with its number or without.
    pub equation: bool,
    /// What is copied for the whole of an equation or a diagram: its LaTeX or
    /// its code, where `text` is something else.
    pub source: Option<String>,
    /// Inside a closed fold: `lines` is empty, at the closed heading's first line.
    pub hidden: bool,
    /// How many of its first characters are the reader's and not the
    /// document's: the number of a heading, with the blank after it.
    pub number: usize,
}

// `level`, `element` and `block` are for folds and the sidebar (later parts).
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct HeadingRef {
    pub line: usize,
    pub level: u8,
    pub title: String,
    pub element: usize,
    pub block: usize,
}

#[derive(Debug, Clone)]
pub struct FigureRef {
    pub first_line: usize,
    pub rows: u16,
    /// Where it starts, and the columns it may take.
    pub x: u16,
    pub cols: u16,
    pub element: usize,
    /// Which of the pictures in the cells of a table; 0 for a figure of its
    /// own.
    pub nth: usize,
}

#[derive(Debug, Clone, Default)]
pub struct LayoutOptions {
    /// Use document and theme colours.
    pub color: bool,
    /// The terminal's background, for colours painted behind text.
    pub background: crate::theme::Background,
    /// Rows for each figure that can be drawn, by element index. Figures not
    /// listed are shown as a caption line only.
    pub figure_rows: HashMap<usize, u16>,
    /// The pictures in table cells that can be drawn, by the table's element
    /// index and their number in it: rows for each column of their width.
    pub cell_pictures: HashMap<(usize, usize), f32>,
    /// Rows a picture in a cell may take.
    pub tallest: u16,
    /// Show maths as LaTeX, not as it is read.
    pub latex: bool,
    /// Draw Mermaid diagrams, not show their code.
    pub diagrams: bool,
    /// Element indices of headings whose section is folded (closed).
    pub folds: HashSet<usize>,
}

/// A heading's section: the heading and every element up to the next heading
/// of the same or a higher level. Listed whatever the folds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Section {
    /// Element index of the heading.
    pub element: usize,
    pub level: u8,
    /// First element after the section (exclusive end).
    pub end: usize,
    /// The heading's block.
    pub block: usize,
}

/// What an [`Anchor`] marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AnchorKind {
    Insert,
    Delete,
    Comment,
    Citation,
    Note,
    Link,
    /// One of the reader's own highlights.
    Own,
}

/// A stretch of text that carries review meta: a tracked change, a comment's
/// range, a citation, a note reference or a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Anchor {
    pub kind: AnchorKind,
    /// Comment, citation or note index in the document; for changes an index
    /// into [`DocLayout::changes`], for links into [`DocLayout::links`], for
    /// the reader's highlights into [`DocLayout::own`].
    pub id: usize,
    pub start: TextPos,
    /// Inclusive.
    pub end: TextPos,
}

impl Anchor {
    pub fn contains(&self, t: TextPos) -> bool {
        self.start <= t && t <= self.end
    }
}

#[derive(Debug, Clone, Default)]
pub struct DocLayout {
    pub width: u16,
    pub lines: Vec<VLine>,
    pub blocks: Vec<Block>,
    /// Element index to its first line.
    pub element_first_line: Vec<usize>,
    pub headings: Vec<HeadingRef>,
    pub figures: Vec<FigureRef>,
    /// Every heading's section, in document order.
    pub sections: Vec<Section>,
    /// Review marks, sorted by start.
    pub anchors: Vec<Anchor>,
    /// The revision of each change anchor.
    pub changes: Vec<Revision>,
    /// The target of each link anchor.
    pub links: Vec<String>,
    /// The reader's highlights whose text is here.
    pub own: Vec<Highlight>,
    /// First line of each Word page, page 1 at line 0; empty when the
    /// document records no pages. Several pages may start on one line when
    /// they are inside a closed section.
    pub page_starts: Vec<usize>,
    /// The page number at each entry of `page_starts`.
    pub page_numbers: Vec<usize>,
}

impl DocLayout {
    /// Lay out `doc` for a text column `width` columns wide.
    pub fn build(doc: &Document, width: u16, opts: &LayoutOptions) -> DocLayout {
        build::build(doc, width, opts)
    }

    /// Mark the highlights of `list` whose text is here, in place of those
    /// marked before.
    pub fn set_own(&mut self, list: &[Highlight]) {
        self.anchors.retain(|a| a.kind != AnchorKind::Own);
        self.own.clear();
        for h in list {
            if let Some((start, end)) = h.find(self) {
                self.anchors.push(Anchor {
                    kind: AnchorKind::Own,
                    id: self.own.len(),
                    start,
                    end,
                });
                self.own.push(h.clone());
            }
        }
        self.anchors.sort_by_key(|a| (a.start, a.kind));
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn last_line(&self) -> usize {
        self.lines.len().saturating_sub(1)
    }

    /// Index of the cell at or left of `p.col` on `p.line`.
    pub fn cell_index(&self, p: Pos) -> Option<usize> {
        let cells = &self.lines.get(p.line)?.cells;
        if cells.is_empty() {
            return None;
        }
        let i = cells.partition_point(|c| c.col <= p.col);
        Some(i.saturating_sub(1))
    }

    /// The cell start on `line` nearest at or left of `want_col` (column 0 for
    /// a line without cells).
    pub fn snap(&self, line: usize, want_col: u16) -> Pos {
        let line = line.min(self.last_line());
        let col = self
            .cell_index(Pos {
                line,
                col: want_col,
            })
            .map(|i| self.lines[line].cells[i].col)
            .unwrap_or(0);
        Pos { line, col }
    }

    /// Screen position of a source position. Out-of-range values are clamped;
    /// a char without a cell (a space dropped at a wrap) maps to the cell
    /// before it. Text inside a closed fold maps to the closed heading's first
    /// text cell.
    pub fn screen_pos(&self, t: TextPos) -> Pos {
        let index = t.block.min(self.blocks.len().saturating_sub(1));
        let Some(block) = self.blocks.get(index) else {
            return Pos::default();
        };
        if block.hidden {
            // A hidden block's empty range sits on the closed heading's first line.
            if let Some(heading) = self.lines.get(block.lines.start).and_then(|v| v.block) {
                if heading != index && !self.blocks[heading].hidden {
                    return self.screen_pos(TextPos {
                        block: heading,
                        ch: 0,
                    });
                }
            }
        }
        let mut best: Option<(usize, Pos)> = None;
        let mut first: Option<(usize, Pos)> = None;
        let lines = self.lines.get(block.lines.clone()).unwrap_or_default();
        for (line, v) in (block.lines.start..).zip(lines) {
            for cell in &v.cells {
                if let Some(ch) = cell.ch {
                    let p = Pos {
                        line,
                        col: cell.col,
                    };
                    if first.is_none_or(|(f, _)| ch < f) {
                        first = Some((ch, p));
                    }
                    if ch <= t.ch && best.is_none_or(|(b, _)| ch >= b) {
                        best = Some((ch, p));
                    }
                }
            }
        }
        best.or(first).map(|(_, p)| p).unwrap_or(Pos {
            line: block.lines.start.min(self.last_line()),
            col: 0,
        })
    }

    /// Source position nearest to a screen position. Lines without a block
    /// (blank lines, rules) map to the end of the block above, or the start of
    /// the block below when there is none above.
    pub fn text_pos(&self, p: Pos) -> TextPos {
        if self.lines.is_empty() {
            return TextPos::default();
        }
        let line = p.line.min(self.last_line());
        let v = &self.lines[line];
        if let Some(block) = v.block {
            let at = self
                .cell_index(Pos { line, col: p.col })
                .and_then(|i| v.cells[..=i].iter().rev().find_map(|c| c.ch));
            let ch = at
                .or_else(|| v.cells.iter().find_map(|c| c.ch))
                .unwrap_or(0);
            return TextPos { block, ch };
        }
        if let Some(block) = self.lines[..line].iter().rev().find_map(|v| v.block) {
            return TextPos {
                block,
                ch: self.blocks[block].len.saturating_sub(1),
            };
        }
        let block = self.lines[line..].iter().find_map(|v| v.block).unwrap_or(0);
        TextPos { block, ch: 0 }
    }

    /// The last heading at or above `line`.
    /// The page `line` is on and the number of pages, both from 1; None when
    /// the document records no pages.
    pub fn page_of(&self, line: usize) -> Option<(usize, usize)> {
        if self.page_starts.is_empty() {
            return None;
        }
        let i = self.page_starts.partition_point(|&s| s <= line).max(1) - 1;
        let total = self.page_numbers.last().copied().unwrap_or(1);
        Some((self.page_numbers.get(i).copied().unwrap_or(1), total))
    }

    pub fn heading_at(&self, line: usize) -> Option<&HeadingRef> {
        let i = self.headings.partition_point(|h| h.line <= line);
        i.checked_sub(1).map(|i| &self.headings[i])
    }

    /// The last line of the pictures drawn over `line`.
    pub fn pictures_end(&self, line: usize) -> Option<usize> {
        let ends = self.figures.iter().map(|f| {
            let end = f.first_line + usize::from(f.rows);
            (f.first_line..end).contains(&line).then(|| end - 1)
        });
        ends.max().flatten()
    }

    /// The figure drawn on `line`, with its index.
    pub fn figure_at(&self, line: usize) -> Option<(usize, &FigureRef)> {
        match self.lines.get(line)?.kind {
            LineKind::Figure { figure, .. } => Some((figure, &self.figures[figure])),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_util::*;
    use ratatui::style::{Color, Style};

    #[test]
    fn paragraph_wraps_and_maps_chars() {
        let d = doc(vec![para("alpha beta gamma delta")]);
        let l = DocLayout::build(&d, 11, &opts());
        let texts: Vec<String> = l.lines.iter().map(line_text).collect();
        assert_eq!(texts, vec!["alpha beta ", "gamma delta"]);
        assert_eq!(l.blocks.len(), 1);
        assert_eq!(l.blocks[0].text, "alpha beta gamma delta");
        assert_eq!(
            l.screen_pos(TextPos { block: 0, ch: 11 }),
            Pos { line: 1, col: 0 }
        );
        assert_eq!(
            l.text_pos(Pos { line: 1, col: 6 }),
            TextPos { block: 0, ch: 17 }
        );
    }

    #[test]
    fn headings_are_text_and_a_first_level_one_has_a_rule() {
        let d = doc(vec![heading(1, "Intro", Some("1"))]);
        let l = DocLayout::build(&d, 40, &opts());
        assert_eq!(line_text(&l.lines[0]), "1 Intro");
        assert_eq!(l.lines[1].kind, LineKind::Rule);
        assert_eq!(l.blocks[0].text, "1 Intro");
        assert_eq!(l.lines[0].cells[0].ch, Some(0));
        assert_eq!(l.headings[0].line, 0);
        assert_eq!(l.heading_at(5).map(|h| h.title.as_str()), Some("1 Intro"));
    }

    #[test]
    fn cjk_cells_are_two_columns_wide() {
        let d = doc(vec![para("古地磁学")]);
        let l = DocLayout::build(&d, 40, &opts());
        let cols: Vec<u16> = l.lines[0].cells.iter().map(|c| c.col).collect();
        assert_eq!(cols, vec![0, 2, 4, 6]);
        assert_eq!(l.snap(0, 3), Pos { line: 0, col: 2 });
    }

    #[test]
    fn element_first_line_indexes_elements() {
        let d = doc(vec![para("one"), para("two")]);
        let l = DocLayout::build(&d, 40, &opts());
        assert_eq!(l.element_first_line, vec![0, 2]);
    }

    #[test]
    fn blank_line_maps_to_end_of_block_above() {
        let d = doc(vec![para("one"), para("two")]);
        let l = DocLayout::build(&d, 40, &opts());
        assert_eq!(
            l.text_pos(Pos { line: 1, col: 0 }),
            TextPos { block: 0, ch: 2 }
        );
    }

    #[test]
    fn positions_survive_relayout() {
        let d = doc(vec![para("alpha beta gamma delta epsilon zeta eta theta")]);
        let narrow = DocLayout::build(&d, 12, &opts());
        let wide = DocLayout::build(&d, 30, &opts());
        let t = narrow.text_pos(Pos { line: 2, col: 0 });
        let back = wide.text_pos(wide.screen_pos(t));
        assert_eq!(back, t);
    }

    #[test]
    fn list_items_are_blocks_with_bullets() {
        let d = doc(vec![list(&["first item", "second"], false)]);
        let l = DocLayout::build(&d, 40, &opts());
        assert_eq!(line_text(&l.lines[0]), "• first item");
        assert_eq!(l.blocks.len(), 2);
        assert_eq!(l.blocks[1].kind, BlockKind::ListItem);
        assert_eq!(l.lines[0].cells[0].ch, None);
    }

    #[test]
    fn wide_characters_wrap_in_their_cell() {
        let d = doc(vec![table(&[
            &["名称", "值"],
            &["古地磁学研究进展与展望", "x"],
        ])]);
        let l = DocLayout::build(&d, 16, &opts());
        assert_eq!(line_text(&l.lines[2]).trim_end(), "古地磁学研 │ x");
        assert_eq!(line_text(&l.lines[3]).trim_end(), "究进展与展 │");
        assert!(l
            .lines
            .iter()
            .all(|v| unicode_width::UnicodeWidthStr::width(line_text(v).as_str()) <= 16));
        assert_eq!(
            l.blocks
                .iter()
                .filter(|b| b.kind == BlockKind::TableRow)
                .count(),
            2
        );
        assert!(!l.blocks[1].para_start);
        assert_eq!(l.blocks[1].text, "古地磁学研究进展与展望\tx");
    }

    #[test]
    fn figure_occupies_its_rows_then_caption() {
        let d = doc(vec![figure("Fig. 1 Map")]);
        let mut o = opts();
        o.figure_rows.insert(0, 4);
        let l = DocLayout::build(&d, 30, &o);
        assert!(matches!(
            l.lines[0].kind,
            LineKind::Figure { figure: 0, row: 0 }
        ));
        assert!(matches!(
            l.lines[3].kind,
            LineKind::Figure { figure: 0, row: 3 }
        ));
        assert!(line_text(&l.lines[4]).contains("Fig. 1 Map"));
        assert_eq!(l.figures[0].rows, 4);
        assert_eq!(l.blocks[0].kind, BlockKind::Figure);
        assert_eq!(l.screen_pos(TextPos { block: 0, ch: 0 }).line, 4);
        assert_eq!(
            l.text_pos(Pos { line: 1, col: 0 }),
            TextPos { block: 0, ch: 0 }
        );
    }

    #[test]
    fn a_diagram_with_a_picture_keeps_its_code() {
        let code = "graph TD\n  A-->B";
        let d = doc(vec![crate::document::DocumentElement::CodeBlock {
            text: code.into(),
            language: Some("mermaid".into()),
            tokens: Vec::new(),
        }]);
        let mut o = opts();
        o.diagrams = true;
        o.figure_rows.insert(0, 5);
        let l = DocLayout::build(&d, 30, &o);
        assert_eq!((l.figures[0].rows, l.figures[0].element), (5, 0));
        assert_eq!(l.blocks[0].kind, BlockKind::Figure);
        assert_eq!(l.blocks[0].source.as_deref(), Some(code));
        o.diagrams = false;
        assert!(DocLayout::build(&d, 30, &o).figures.is_empty());
    }

    #[test]
    fn figure_without_image_is_one_caption_line() {
        let d = doc(vec![figure("Fig. 2")]);
        let l = DocLayout::build(&d, 40, &opts());
        assert!(line_text(&l.lines[0]).contains("Fig. 2"));
        assert!(l.figures.is_empty());
    }

    #[test]
    fn long_word_never_leaves_the_column() {
        let d = doc(vec![para("https://doi.org/10.1029/2019GC008765")]);
        let l = DocLayout::build(&d, 10, &opts());
        assert!(l
            .lines
            .iter()
            .all(|v| v.cells.iter().all(|c| c.col + c.width as u16 <= 10)));
    }

    #[test]
    fn code_wraps_and_text_boxes_are_clipped() {
        let d = doc(vec![
            code("fn main() { println!(\"a very long line\"); }\nsecond"),
            text_box(&["a text box line that is long"]),
        ]);
        let l = DocLayout::build(&d, 16, &opts());
        for v in &l.lines {
            assert!(unicode_width::UnicodeWidthStr::width(line_text(v).as_str()) <= 16);
        }
        assert_eq!(l.blocks[0].text.lines().count(), 2);
        let second = l.blocks[0].text.chars().position(|c| c == 's').unwrap();
        assert_eq!(
            l.screen_pos(TextPos {
                block: 0,
                ch: second
            }),
            Pos { line: 3, col: 0 }
        );
        assert_eq!(line_text(&l.lines[1]), "↪ tln!(\"a very l");
        assert_eq!(
            l.lines[1].cells[0].ch, None,
            "the mark is not part of the code"
        );
    }

    #[test]
    fn main_headings_have_air_above_and_lesser_ones_stand_on_their_text() {
        let d = doc(vec![
            para("before"),
            heading(2, "Main", None),
            heading(3, "Lesser", None),
            para("text"),
            heading(4, "On a table", None),
            table(&[&["a", "b"], &["1", "2"]]),
        ]);
        let l = DocLayout::build(&d, 40, &opts());
        let shown: Vec<String> = texts(&l).iter().map(|t| t.trim_end().into()).collect();
        assert_eq!(
            shown[..11],
            [
                "before",
                "",
                "",
                "Main",
                "",
                "Lesser",
                "text",
                "",
                "On a table",
                "",
                "a   │ b"
            ]
        );
        // Closed, it keeps clear of what comes after.
        let d = doc(vec![
            heading(3, "One", None),
            para("text"),
            heading(3, "Two", None),
        ]);
        assert_eq!(texts(&folded(&d, 40, &[0])), ["One  ⋯ 2 lines", "", "Two"]);
    }

    #[test]
    fn code_stands_on_a_fill_with_colour_only() {
        let d = doc(vec![code("a = 1")]);
        let mut o = opts();
        assert_eq!(texts(&DocLayout::build(&d, 20, &o)), ["a = 1"]);
        o.color = true;
        let l = DocLayout::build(&d, 20, &o);
        assert_eq!(line_text(&l.lines[0]), " a = 1              ");
        let fill = Some(o.background.fill());
        assert!(l.lines[0].spans.iter().all(|s| s.style.bg == fill));
        // The fill is no text: the line ends where the code does.
        assert_eq!(l.lines[0].cells.last().map(|c| c.c), Some('1'));
    }

    // --- Folds -------------------------------------------------------------

    /// Unfolded at width 40:
    /// 0 "Intro", 3 "intro text", 6 "Background", 8 "background text",
    /// 11 "Methods", 14 "methods text" (rules and blank lines between).
    fn sectioned() -> Document {
        doc(vec![
            heading(1, "Intro", None),
            para("intro text"),
            heading(2, "Background", None),
            para("background text"),
            heading(1, "Methods", None),
            para("methods text"),
        ])
    }

    fn folded(d: &Document, width: u16, folds: &[usize]) -> DocLayout {
        let mut o = opts();
        o.folds = folds.iter().copied().collect();
        DocLayout::build(d, width, &o)
    }

    fn texts(l: &DocLayout) -> Vec<String> {
        l.lines.iter().map(line_text).collect()
    }

    #[test]
    fn sections_cover_nested_headings() {
        let l = DocLayout::build(&sectioned(), 40, &opts());
        let s = |element, level, end, block| Section {
            element,
            level,
            end,
            block,
        };
        assert_eq!(
            l.sections,
            vec![s(0, 1, 4, 0), s(2, 2, 4, 2), s(4, 1, 6, 4)]
        );
    }

    #[test]
    fn section_ends_at_next_heading_of_same_or_higher_level() {
        let d = doc(vec![
            para("front"),
            heading(1, "A", None),
            heading(3, "A.x", None),
            para("deep"),
            heading(2, "A.1", None),
            list(&["one", "two"], false),
            heading(1, "B", None),
        ]);
        let l = DocLayout::build(&d, 40, &opts());
        let got: Vec<(usize, u8, usize, usize)> = l
            .sections
            .iter()
            .map(|s| (s.element, s.level, s.end, s.block))
            .collect();
        // Blocks: 0 front, 1 A, 2 A.x, 3 deep, 4 A.1, 5-6 list items, 7 B.
        assert_eq!(
            got,
            vec![(1, 1, 6, 1), (2, 3, 4, 2), (4, 2, 6, 4), (6, 1, 7, 7)]
        );
    }

    #[test]
    fn no_folds_is_the_unfolded_layout() {
        let d = sectioned();
        let plain = DocLayout::build(&d, 40, &opts());
        let none = folded(&d, 40, &[]);
        assert_eq!(texts(&plain), texts(&none));
        let rule = "─".repeat(40);
        assert_eq!(
            texts(&plain),
            vec![
                "Intro",
                &rule,
                "",
                "intro text",
                "",
                "",
                "Background",
                "",
                "background text",
                "",
                "",
                "Methods",
                &rule,
                "",
                "methods text",
            ]
        );
        assert!(plain.blocks.iter().all(|b| !b.hidden));
    }

    #[test]
    fn closed_heading_hides_its_section_and_keeps_blocks() {
        let d = sectioned();
        let plain = DocLayout::build(&d, 40, &opts());
        let l = folded(&d, 40, &[0]);
        assert_eq!(
            texts(&l),
            vec![
                "Intro  ⋯ 7 lines",
                "",
                "Methods",
                &"─".repeat(40),
                "",
                "methods text"
            ]
        );
        assert_eq!(l.blocks.len(), plain.blocks.len());
        for (a, b) in l.blocks.iter().zip(&plain.blocks) {
            assert_eq!(a.text, b.text);
            assert_eq!(a.chars, b.chars);
            assert_eq!(a.element, b.element);
        }
        let hidden: Vec<bool> = l.blocks.iter().map(|b| b.hidden).collect();
        assert_eq!(hidden, vec![false, true, true, true, false, false]);
        for b in &l.blocks[1..4] {
            assert_eq!(b.lines, 0..0);
        }
        assert_eq!(l.blocks[0].lines, 0..1);
        assert_eq!(l.blocks[4].lines, 2..3);
        assert_eq!(l.blocks[5].lines, 5..6);
        assert_eq!(l.lines[2].block, Some(4));
    }

    #[test]
    fn fold_suffix_counts_hidden_lines_and_has_no_source() {
        let d = sectioned();
        let l = folded(&d, 40, &[2]);
        assert_eq!(line_text(&l.lines[6]), "Background  ⋯ 2 lines");
        let heading_cells = "Background".chars().count();
        let cells = &l.lines[6].cells;
        assert_eq!(cells.len(), "Background  ⋯ 2 lines".chars().count());
        assert!(cells[heading_cells..].iter().all(|c| c.ch.is_none()));
        assert_eq!(cells[heading_cells + 2].c, '⋯');
        // Wrapped hidden text counts every screen line it would take.
        let d = doc(vec![
            heading(1, "H", None),
            para("alpha beta gamma delta"),
            list(&["one", "two"], false),
        ]);
        let l = folded(&d, 11, &[0]);
        // 2 wrapped lines + blank + 2 items + blank.
        assert_eq!(line_text(&l.lines[0]), "H  ⋯ 6 line");
        let wide = folded(&d, 40, &[0]);
        assert_eq!(line_text(&wide.lines[0]), "H  ⋯ 5 lines");
    }

    #[test]
    fn fold_suffix_is_dark_grey_with_colour_and_plain_without() {
        let d = sectioned();
        let mut o = opts();
        o.folds.insert(0);
        let plain = DocLayout::build(&d, 40, &o);
        let last = plain.lines[0].spans.last().unwrap();
        assert_eq!(last.content.as_ref(), "  ⋯ 7 lines");
        assert_eq!(last.style, Style::default());
        o.color = true;
        let coloured = DocLayout::build(&d, 40, &o);
        let last = coloured.lines[0].spans.last().unwrap();
        assert_eq!(last.content.as_ref(), "  ⋯ 7 lines");
        assert_eq!(last.style.fg, Some(Color::DarkGray));
    }

    #[test]
    fn fold_suffix_is_cut_at_the_width() {
        let d = sectioned();
        for width in 6..20 {
            let l = folded(&d, width, &[0]);
            for v in &l.lines {
                assert!(
                    unicode_width::UnicodeWidthStr::width(line_text(v).as_str()) <= width as usize,
                    "width {width}: {:?}",
                    line_text(v)
                );
                assert!(v.cells.iter().all(|c| c.col + c.width as u16 <= width));
            }
        }
        // At 12 columns "background text" wraps: 8 lines.
        let l = folded(&d, 12, &[0]);
        assert_eq!(line_text(&l.lines[0]), "Intro  ⋯ 8 l");
    }

    #[test]
    fn nested_closed_folds_hide_with_the_outer_one() {
        let d = sectioned();
        let outer = folded(&d, 40, &[0]);
        let both = folded(&d, 40, &[0, 2]);
        assert_eq!(texts(&outer), texts(&both));
        assert!(both.blocks[2].hidden && both.blocks[3].hidden);
        assert_eq!(both.blocks[3].lines, 0..0);
    }

    #[test]
    fn closed_child_inside_open_parent() {
        let d = sectioned();
        let l = folded(&d, 40, &[2]);
        let rule = "─".repeat(40);
        assert_eq!(
            texts(&l),
            vec![
                "Intro",
                &rule,
                "",
                "intro text",
                "",
                "",
                "Background  ⋯ 2 lines",
                "",
                "Methods",
                &rule,
                "",
                "methods text",
            ]
        );
        let hidden: Vec<bool> = l.blocks.iter().map(|b| b.hidden).collect();
        assert_eq!(hidden, vec![false, false, false, true, false, false]);
        assert_eq!(l.blocks[3].lines, 6..6);
        let lines: Vec<usize> = l.headings.iter().map(|h| h.line).collect();
        assert_eq!(lines, vec![0, 6, 8]);
    }

    #[test]
    fn last_section_folds_to_the_end_without_trailing_blank() {
        let d = sectioned();
        let l = folded(&d, 40, &[4]);
        assert_eq!(l.lines.len(), 12);
        assert_eq!(line_text(&l.lines[11]), "Methods  ⋯ 2 lines");
        assert_eq!(l.element_first_line[5], 11);
        assert_eq!(l.blocks[5].lines, 11..11);
    }

    #[test]
    fn closed_heading_with_nothing_to_hide_has_no_suffix() {
        let d = doc(vec![heading(1, "A", None), heading(1, "B", None)]);
        let l = folded(&d, 40, &[0]);
        assert_eq!(texts(&l), vec!["A", "", "B", &"─".repeat(40)]);
    }

    #[test]
    fn hidden_headings_and_figures_are_left_out() {
        let d = doc(vec![
            heading(1, "A", None),
            figure("Fig. 1"),
            heading(2, "A.1", None),
            para("text"),
            heading(1, "B", None),
            figure("Fig. 2"),
        ]);
        let mut o = opts();
        o.figure_rows.insert(1, 3);
        o.figure_rows.insert(5, 2);
        o.folds.insert(0);
        let l = DocLayout::build(&d, 30, &o);
        let titles: Vec<&str> = l.headings.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(titles, vec!["A", "B"]);
        assert_eq!(l.headings[1].line, 2);
        assert_eq!(l.figures.len(), 1);
        assert_eq!(l.figures[0].element, 5);
        assert_eq!(l.figures[0].first_line, 5);
        assert!(matches!(
            l.lines[5].kind,
            LineKind::Figure { figure: 0, row: 0 }
        ));
        assert_eq!(l.heading_at(1).map(|h| h.title.as_str()), Some("A"));
    }

    #[test]
    fn screen_pos_of_hidden_text_is_the_closed_heading() {
        let d = sectioned();
        let l = folded(&d, 40, &[0]);
        let first_text = Pos { line: 0, col: 0 };
        assert_eq!(l.screen_pos(TextPos { block: 3, ch: 5 }), first_text);
        assert_eq!(l.screen_pos(TextPos { block: 1, ch: 0 }), first_text);
        assert_eq!(l.screen_pos(TextPos { block: 2, ch: 3 }), first_text);
        // Nested closed child of a closed parent: still the outer heading.
        let both = folded(&d, 40, &[0, 2]);
        assert_eq!(both.screen_pos(TextPos { block: 3, ch: 0 }), first_text);
        // A closed child: its own heading's first text cell.
        let child = folded(&d, 40, &[2]);
        assert_eq!(
            child.screen_pos(TextPos { block: 3, ch: 4 }),
            Pos { line: 6, col: 0 }
        );
        // Visible text is unaffected.
        assert_eq!(
            l.screen_pos(TextPos { block: 5, ch: 3 }),
            Pos { line: 5, col: 3 }
        );
    }

    #[test]
    fn element_first_line_of_hidden_elements_is_the_heading_line() {
        let d = sectioned();
        let l = folded(&d, 40, &[2]);
        assert_eq!(l.element_first_line, vec![0, 3, 6, 6, 8, 11]);
        let l = folded(&d, 40, &[0]);
        assert_eq!(l.element_first_line, vec![0, 0, 0, 0, 2, 5]);
    }

    #[test]
    fn text_pos_after_a_closed_heading_is_the_heading() {
        let d = sectioned();
        let l = folded(&d, 40, &[0]);
        assert_eq!(l.text_pos(Pos { line: 1, col: 0 }).block, 0);
        assert_eq!(l.text_pos(Pos { line: 0, col: 15 }).block, 0);
    }

    #[test]
    fn search_finds_text_in_hidden_blocks() {
        let d = sectioned();
        let l = folded(&d, 40, &[0]);
        let m = search(&l, &Query::new("background text"));
        assert_eq!(
            m,
            vec![Match {
                block: 3,
                start: 0,
                end: 15
            }]
        );
    }

    #[test]
    fn a_comment_on_a_heading_covers_the_heading() {
        let mut d = doc(vec![heading(1, "Results", Some("3"))]);
        if let crate::document::DocumentElement::Heading { comments, .. } = &mut d.elements[0] {
            comments.push(0);
        }
        let l = DocLayout::build(&d, 80, &opts());
        let comments: Vec<_> = l
            .anchors
            .iter()
            .filter(|a| a.kind == AnchorKind::Comment)
            .collect();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].id, 0);
        assert_eq!(comments[0].start.ch, 0);
        // Ends on the last char, as every anchor does.
        assert_eq!(comments[0].end.ch, "3 Results".chars().count() - 1);
    }

    #[test]
    fn pages_start_where_word_broke_them() {
        use crate::document::{DocumentElement, FormattedRun, RunMeta};
        let broken = DocumentElement::Paragraph {
            runs: vec![
                FormattedRun {
                    meta: RunMeta {
                        page_break: true,
                        ..RunMeta::default()
                    },
                    ..run("")
                },
                run("second page"),
            ],
        };
        let d = doc(vec![para("first page"), broken.clone(), para("more")]);
        let l = DocLayout::build(&d, 40, &opts());
        let second = l.element_first_line[1];
        assert_eq!(l.page_starts, vec![0, second]);
        assert_eq!(l.page_of(0), Some((1, 2)));
        assert_eq!(l.page_of(second), Some((2, 2)));
        assert_eq!(l.page_of(second + 2), Some((2, 2)));
        let plain = DocLayout::build(&doc(vec![para("a")]), 40, &opts());
        assert_eq!(plain.page_of(0), None);
        // Folding a section keeps the page numbers after it.
        let mut elements = vec![heading(1, "One", None)];
        elements.extend((0..3).map(|_| broken.clone()));
        elements.push(heading(1, "Two", None));
        elements.push(broken.clone());
        let folds = LayoutOptions {
            folds: [0].into_iter().collect(),
            ..opts()
        };
        let l = DocLayout::build(&doc(elements), 40, &folds);
        assert_eq!(l.page_of(l.last_line()), Some((5, 5)));
    }
}

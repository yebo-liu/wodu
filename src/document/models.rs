//! Core data structures for document representation
//!
//! This module defines all the public types used to represent a parsed document,
//! including elements, formatting, tables, and metadata.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

// Type aliases for convenience
pub type TableRows = Vec<Vec<TableCell>>;
pub type NumberingInfo = (i32, u8);

/// Image rendering options
#[derive(Debug, Clone, Default)]
pub struct ImageOptions {
    pub enabled: bool,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    pub scale: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub title: String,
    pub metadata: DocumentMetadata,
    pub elements: Vec<DocumentElement>,
    #[serde(skip)]
    pub image_options: ImageOptions,
    /// Comments and replies, in Word's order. `RunMeta::comments` indexes this.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<Comment>,
    /// Footnotes and endnotes. `RunMeta::note` indexes this.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    /// Citation and bibliography fields. `RunMeta::citation` indexes this.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub citations: Vec<Citation>,
    /// What only Markdown files have.
    #[serde(skip)]
    pub extra: Extra,
}

/// What a Markdown file has besides its elements. Elements are named by
/// their index.
#[derive(Debug, Clone, Default)]
pub struct Extra {
    /// What an element stands in, outermost first.
    pub frames: HashMap<usize, Vec<Frame>>,
    /// The text of headings, of the first lines of folds, of a note's
    /// properties and of the names of pictures, where it holds more than
    /// words: links, citations, code.
    pub titles: HashMap<usize, Vec<FormattedRun>>,
    /// What a link can name, as an element and which of its blocks: `id` for
    /// `[[note#^id]]`, and `#slug` for a heading inside a quote or a list.
    pub places: HashMap<String, (usize, usize)>,
    /// Something to tell the reader when the document opens.
    pub notice: Option<String>,
}

impl Document {
    /// The folds that are closed until the reader opens them.
    pub fn closed_at_first(&self) -> impl Iterator<Item = usize> + '_ {
        let each = self.elements.iter().enumerate();
        each.filter(|(_, e)| matches!(e, DocumentElement::Fold { closed: true, .. }))
            .map(|(i, _)| i)
    }
}

/// Something an element of a Markdown file is inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// A quotation: a bar at the left.
    Quote,
    /// A callout of this kind (`note`, `warning`): a bar in its colour.
    Callout(String),
    /// A list item, its text this many columns in.
    Indent(u8),
}

/// What a stretch of source code is, for its colour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Token {
    #[default]
    Plain,
    Comment,
    String,
    Number,
    Keyword,
    Function,
    Type,
    /// Attributes, tags and property names.
    Name,
}

/// A Word comment or reply.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Comment {
    /// Word's comment id.
    pub id: usize,
    pub author: String,
    /// ISO 8601, as Word stores it (may be empty).
    pub date: String,
    /// Paragraphs joined with newlines.
    pub text: String,
    /// Index in `Document::comments` of the comment this replies to.
    pub parent: Option<usize>,
    /// Marked resolved ("done") in Word.
    pub done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteKind {
    Footnote,
    Endnote,
}

/// A footnote or endnote.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Note {
    pub kind: NoteKind,
    /// Word's note id.
    pub id: i64,
    /// The number shown at the reference, counted per kind from 1.
    pub number: usize,
    /// Paragraphs joined with newlines.
    pub text: String,
    /// The paragraphs as runs, when they hold more than words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Vec<FormattedRun>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CitationSource {
    /// `ADDIN EN.CITE` / `EN.REFLIST`
    EndNote,
    /// `ADDIN ZOTERO_ITEM` / `ZOTERO_BIBL`
    Zotero,
    /// `ADDIN CSL_CITATION` / `CSL_BIBLIOGRAPHY` without Zotero's prefix (Mendeley and others)
    Csl,
    /// Typed as text, `(Smith et al., 2020)`, and found in the reference list
    Text,
    /// Pandoc's `[@smith2020]` in Markdown
    Citekey,
}

/// A citation field, or the bibliography field a reference manager keeps.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Citation {
    pub source: CitationSource,
    /// True for the bibliography field (`EN.REFLIST`, `ZOTERO_BIBL`).
    pub bibliography: bool,
    /// The text Word shows for the field.
    pub text: String,
    /// The cited works (empty for a bibliography).
    pub items: Vec<CitedItem>,
}

/// One cited work, as far as the field describes it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CitedItem {
    /// "Family, Given" (or a literal name), in order.
    pub authors: Vec<String>,
    pub title: Option<String>,
    pub year: Option<String>,
    /// Journal or book title.
    pub container: Option<String>,
    pub volume: Option<String>,
    pub issue: Option<String>,
    pub pages: Option<String>,
    pub doi: Option<String>,
    pub url: Option<String>,
    /// Item type, e.g. "Journal Article" or "article-journal".
    pub kind: Option<String>,
    /// Zotero item URI (`http://zotero.org/users/.../items/KEY`).
    pub zotero_uri: Option<String>,
    /// EndNote record number and library id.
    pub endnote_record: Option<String>,
    pub endnote_db: Option<String>,
    /// The entry as the document's reference list writes it (for citations
    /// typed as text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// The Better BibTeX citekey (for `[@smith2020]` in Markdown).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citekey: Option<String>,
}

impl CitedItem {
    /// A work cited in the text that the reference list lacks.
    pub fn is_missing(&self) -> bool {
        use super::parsing::text_citations::NOT_FOUND;
        self.reference
            .as_deref()
            .is_some_and(|r| r.ends_with(NOT_FOUND))
    }
}

/// A tracked change.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Revision {
    pub kind: RevisionKind,
    pub author: String,
    pub date: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RevisionKind {
    #[default]
    Insert,
    Delete,
}

/// What a run carries besides text and formatting.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RunMeta {
    /// Inserted or deleted with tracked changes. Deleted runs are kept so a
    /// review view can show them; readers of the final text skip them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<Revision>,
    /// Comments whose range covers this run (indices into `Document::comments`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<usize>,
    /// Hyperlink target: a URL, or `#bookmark` for a link inside the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Part of a citation or bibliography field (index into `Document::citations`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citation: Option<usize>,
    /// The reference mark of a note (index into `Document::notes`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<usize>,
    /// A Word page starts here (where Word last laid the page out, or at a
    /// page break). Set on an empty run at that spot.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_break: bool,
}

impl RunMeta {
    pub fn is_empty(&self) -> bool {
        *self == RunMeta::default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentMetadata {
    pub file_path: String,
    pub file_size: u64,
    pub word_count: usize,
    pub page_count: usize,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub author: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DocumentElement {
    Heading {
        level: u8,
        text: String,
        number: Option<String>,
        /// Comments on the heading (indices into `Document::comments`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        comments: Vec<usize>,
        /// A Word page starts in this heading.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        page_break: bool,
    },
    Paragraph {
        runs: Vec<FormattedRun>,
    },
    List {
        items: Vec<ListItem>,
        ordered: bool,
    },
    Table {
        table: TableData,
    },
    Image {
        description: String,
        width: Option<u32>,
        height: Option<u32>,
        relationship_id: Option<String>, // Link to DOCX relationship for image extraction
        image_path: Option<std::path::PathBuf>, // Path to extracted image file
    },
    Equation {
        latex: String,
        fallback: String,
    },
    CodeBlock {
        text: String,
        /// The language named after the fence.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        /// `text` as stretches of so many characters; empty without a
        /// language.
        #[serde(skip)]
        tokens: Vec<(usize, Token)>,
    },
    /// The first line of something that folds: a callout, `<details>` or a
    /// Markdown file's properties. The next `len` elements are inside it.
    Fold {
        kind: String,
        title: String,
        len: usize,
        /// Closed until the reader opens it.
        closed: bool,
    },
    TextBox {
        lines: Vec<String>,
    },
    PageBreak,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TextFormatting {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub font_size: Option<f32>,
    pub color: Option<String>,
    /// `code` in Markdown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub code: bool,
    /// `==highlighted==` in Markdown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub highlight: bool,
    /// A `#tag` in Markdown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tag: bool,
    /// LaTeX maths between dollar signs: a run of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub math: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FormattedRun {
    pub text: String,
    pub formatting: TextFormatting,
    #[serde(default, skip_serializing_if = "RunMeta::is_empty")]
    pub meta: RunMeta,
}

impl FormattedRun {
    /// Deleted with tracked changes: not part of the final text.
    pub fn is_deleted(&self) -> bool {
        matches!(
            &self.meta.change,
            Some(Revision {
                kind: RevisionKind::Delete,
                ..
            })
        )
    }

    /// The text of the runs that are not deleted.
    pub fn final_text(runs: &[FormattedRun]) -> String {
        runs.iter()
            .filter(|r| !r.is_deleted())
            .map(|r| r.text.as_str())
            .collect()
    }

    /// Consolidate adjacent runs with identical formatting into single runs
    pub fn consolidate_runs(runs: Vec<FormattedRun>) -> Vec<FormattedRun> {
        if runs.is_empty() {
            return runs;
        }

        let mut consolidated = Vec::new();
        let mut current_run = runs[0].clone();

        for run in runs.into_iter().skip(1) {
            if current_run.formatting == run.formatting && current_run.meta == run.meta {
                // Same formatting - merge the text
                current_run.text.push_str(&run.text);
            } else {
                // Different formatting - push current and start new
                consolidated.push(current_run);
                current_run = run;
            }
        }

        // last run
        consolidated.push(current_run);
        consolidated
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ListItem {
    pub runs: Vec<FormattedRun>,
    pub level: u8,
    /// What stands before the item when the list does not say: `3.`, `☐`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableData {
    pub headers: Vec<TableCell>,
    pub rows: Vec<Vec<TableCell>>,
    pub metadata: TableMetadata,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableCell {
    pub content: String,
    pub alignment: TextAlignment,
    pub formatting: TextFormatting,
    pub data_type: CellDataType,
    /// Parts of `content` that carry run metadata (note references,
    /// citations, links, comments, insertions) or formatting of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<CellMark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<CellPicture>,
    /// How many more columns it covers; an empty cell stands in each.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub across: usize,
    /// It is joined to the cell above it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub joins_above: bool,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl TableData {
    /// Whether the first of `rows` is a second row of headers: names under
    /// headers that cover several columns each.
    pub fn has_second_header(&self) -> bool {
        let Some(first) = self.rows.first().filter(|_| self.rows.len() > 1) else {
            return false;
        };
        let number = |c: &TableCell| {
            let mut chars = c.content.chars();
            chars.any(|c| c.is_ascii_digit())
                && c.content
                    .starts_with(|c: char| "+-−–.<>~≈$".contains(c) || c.is_ascii_digit())
        };
        let named = first.iter().filter(|c| !c.content.is_empty()).count();
        self.metadata.has_headers
            && self.headers.iter().any(|c| c.across > 0)
            && named * 2 > first.len()
            && !first.iter().any(number)
    }

    /// The pictures in the cells, row by row.
    pub fn pictures(&self) -> impl Iterator<Item = &CellPicture> {
        let rows = std::iter::once(&self.headers).chain(&self.rows);
        rows.flatten().flat_map(|cell| &cell.pictures)
    }

    /// Whether the table is there to set pictures beside each other, as
    /// journals ask for figures: each column that holds anything has one.
    pub fn is_of_pictures(&self) -> bool {
        let rows = || std::iter::once(&self.headers).chain(&self.rows);
        let columns = rows().map(Vec::len).max().unwrap_or(0);
        self.pictures().next().is_some()
            && (0..columns).all(|c| {
                let mut cells = rows().filter_map(|row| row.get(c));
                cells.clone().any(|cell| !cell.pictures.is_empty())
                    || cells.all(|cell| cell.content.is_empty())
            })
    }
}

/// A picture in a table cell.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellPicture {
    /// Path to the extracted image file.
    pub image_path: Option<std::path::PathBuf>,
    /// Its width on the page, in pixels of 1/96 inch.
    pub width: Option<u32>,
    /// It comes after the cell's text, not before it.
    pub below_text: bool,
}

impl TableCell {
    /// The content as runs: the marked parts, and the text between them.
    pub fn runs(&self) -> Vec<FormattedRun> {
        let chars: Vec<char> = self.content.chars().collect();
        let run = |from: usize, to: usize, mark: Option<&CellMark>| FormattedRun {
            text: chars[from.min(chars.len())..to.min(chars.len())]
                .iter()
                .collect(),
            meta: mark.map(|m| m.meta.clone()).unwrap_or_default(),
            formatting: mark
                .and_then(|m| m.formatting.clone())
                .unwrap_or_else(|| self.formatting.clone()),
        };
        let mut runs = Vec::new();
        let mut at = 0;
        for m in &self.marks {
            if m.start > at {
                runs.push(run(at, m.start, None));
            }
            let (start, end) = (m.start.max(at), m.start + m.len);
            if end > start {
                runs.push(run(start, end, Some(m)));
            }
            at = at.max(end);
        }
        if at < chars.len() {
            runs.push(run(at, chars.len(), None));
        }
        runs
    }

    /// Mark the parts of `runs`, which hold the content, that carry
    /// something or look different from the cell.
    pub fn mark(&mut self, runs: &[FormattedRun]) {
        let shown = self.content.chars().count();
        let mut at = 0;
        self.marks.clear();
        for run in runs {
            let (start, end) = (at, (at + run.text.chars().count()).min(shown));
            at = end;
            let same = run.formatting.looks_like(&self.formatting);
            if end > start && !(same && run.meta.is_empty()) {
                self.marks.push(CellMark {
                    start,
                    len: end - start,
                    meta: run.meta.clone(),
                    formatting: (!same).then(|| run.formatting.clone()),
                });
            }
        }
    }
}

impl TextFormatting {
    /// Drawn the same (a terminal has one font size).
    pub fn looks_like(&self, other: &Self) -> bool {
        let sized = TextFormatting {
            font_size: other.font_size,
            ..self.clone()
        };
        sized == *other
    }
}

impl ListItem {
    /// What stands before item `n` (from 1) of its list.
    pub fn bullet(&self, n: usize, ordered: bool, plain: &str) -> String {
        match &self.marker {
            Some(marker) => format!("{marker} "),
            None if ordered => format!("{n}. "),
            None => plain.to_string(),
        }
    }
}

/// `len` characters of a cell's content from character `start`, and what
/// their run carried.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CellMark {
    pub start: usize,
    pub len: usize,
    #[serde(default, skip_serializing_if = "RunMeta::is_empty")]
    pub meta: RunMeta,
    /// Instead of the cell's formatting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formatting: Option<TextFormatting>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableMetadata {
    pub column_count: usize,
    pub row_count: usize,
    pub has_headers: bool,
    pub column_widths: Vec<usize>,
    pub column_alignments: Vec<TextAlignment>,
    pub title: Option<String>,
    /// A Word page starts inside the table.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_break: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
pub enum TextAlignment {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
pub enum CellDataType {
    #[default]
    Text,
    Number,
    Currency,
    Percentage,
    Date,
    Boolean,
    Empty,
}

#[derive(Debug, Clone)]
pub struct SearchResult {
    #[allow(dead_code)]
    pub element_index: usize,
    pub text: String,
    #[allow(dead_code)]
    pub start_pos: usize,
    #[allow(dead_code)]
    pub end_pos: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutlineItem {
    pub title: String,
    pub level: u8,
    pub element_index: usize,
}

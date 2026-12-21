//! Builders for synthetic documents in tests.

use super::{LayoutOptions, VLine};
use crate::document::*;

pub fn doc(elements: Vec<DocumentElement>) -> Document {
    Document {
        title: "test".into(),
        metadata: DocumentMetadata {
            file_path: "test.docx".into(),
            file_size: 0,
            word_count: 0,
            page_count: 1,
            created: None,
            modified: None,
            author: None,
        },
        elements,
        image_options: ImageOptions::default(),
        comments: Vec::new(),
        notes: Vec::new(),
        citations: Vec::new(),
        extra: Default::default(),
    }
}

pub fn run(text: &str) -> FormattedRun {
    FormattedRun {
        text: text.into(),
        formatting: TextFormatting::default(),
        ..Default::default()
    }
}

pub fn para(text: &str) -> DocumentElement {
    DocumentElement::Paragraph {
        runs: vec![run(text)],
    }
}

pub fn heading(level: u8, text: &str, number: Option<&str>) -> DocumentElement {
    DocumentElement::Heading {
        level,
        text: text.into(),
        number: number.map(String::from),
        comments: Vec::new(),
        page_break: false,
    }
}

pub fn list(items: &[&str], ordered: bool) -> DocumentElement {
    DocumentElement::List {
        items: items
            .iter()
            .map(|t| ListItem {
                runs: vec![run(t)],
                level: 0,
                ..Default::default()
            })
            .collect(),
        ordered,
    }
}

fn cell(text: &str) -> TableCell {
    TableCell {
        content: text.into(),
        alignment: TextAlignment::Left,
        formatting: TextFormatting::default(),
        data_type: CellDataType::Text,
        marks: Vec::new(),
        pictures: Vec::new(),
        across: 0,
        joins_above: false,
    }
}

/// First row is the header row.
pub fn table(rows: &[&[&str]]) -> DocumentElement {
    let headers: Vec<TableCell> = rows[0].iter().map(|t| cell(t)).collect();
    let body: Vec<Vec<TableCell>> = rows[1..]
        .iter()
        .map(|r| r.iter().map(|t| cell(t)).collect())
        .collect();
    let cols = headers.len();
    let widths = (0..cols)
        .map(|c| {
            rows.iter()
                .map(|r| r.get(c).map_or(0, |t| t.chars().count()))
                .max()
                .unwrap_or(1)
        })
        .collect();
    DocumentElement::Table {
        table: TableData {
            headers,
            rows: body,
            metadata: TableMetadata {
                column_count: cols,
                row_count: rows.len() - 1,
                has_headers: true,
                column_widths: widths,
                column_alignments: vec![TextAlignment::Left; cols],
                title: None,
                page_break: false,
            },
        },
    }
}

pub fn figure(description: &str) -> DocumentElement {
    DocumentElement::Image {
        description: description.into(),
        width: None,
        height: None,
        relationship_id: None,
        image_path: Some("/nonexistent.png".into()),
    }
}

pub fn code(text: &str) -> DocumentElement {
    DocumentElement::CodeBlock {
        text: text.into(),
        language: None,
        tokens: Vec::new(),
    }
}

pub fn text_box(lines: &[&str]) -> DocumentElement {
    DocumentElement::TextBox {
        lines: lines.iter().map(|s| s.to_string()).collect(),
    }
}

pub fn opts() -> LayoutOptions {
    LayoutOptions::default()
}

pub fn line_text(v: &VLine) -> String {
    v.spans.iter().map(|s| s.content.as_ref()).collect()
}

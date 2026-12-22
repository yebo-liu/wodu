//! Table extraction and processing
//!
//! This module handles extraction of table data from Word documents,
//! including header detection, column width calculation, and data type
//! inference for proper alignment.

use super::super::models::*;
use super::runs::RunWalker;
use crate::image_extractor::ImageExtractor;

/// Word's unit of length, in a pixel of 1/96 inch.
const EMU_PER_PIXEL: u32 = 9525;

/// Extract table data from a docx-rs Table. Cell text is the final text of
/// the cell's paragraphs as `walker` reads them (insertions, links and
/// content controls included, deletions left out), paragraphs joined with a
/// space.
pub(crate) fn extract_table_data(
    rows: &[docx_rs::TableChild],
    walker: &mut RunWalker,
    images: &Option<ImageExtractor>,
) -> Option<DocumentElement> {
    let mut header_cells = Vec::new();
    let mut data_rows = Vec::new();
    let mut page_break = false;

    let mut is_first_row = true;
    let mut _raw_headers = Vec::new();
    let mut raw_rows = Vec::new();

    // First pass: extract raw text content
    for table_child in rows {
        let docx_rs::TableChild::TableRow(row) = table_child;
        let mut row_cells = Vec::new();

        for row_child in &row.cells {
            let docx_rs::TableRowChild::TableCell(cell) = row_child;
            let mut parts = CellParts::default();
            parts.read(&cell.children, walker, images);
            page_break |= parts.page_break;
            let CellParts {
                text: cell_text,
                runs: mut cell_runs,
                formatting: cell_formatting,
                pictures,
                ..
            } = parts;

            // The spaces trimmed off the text go from its runs too.
            let mut lead = cell_text.chars().count() - cell_text.trim_start().chars().count();
            for run in &mut cell_runs {
                let cut = run.text.chars().take(lead).map(char::len_utf8).sum();
                lead -= run.text[..cut].chars().count();
                run.text.drain(..cut);
                if lead == 0 {
                    break;
                }
            }
            let content = cell_text.trim().to_string();
            let mut table_cell = TableCell::new(content).with_formatting(cell_formatting);
            table_cell.mark(&cell_runs);
            table_cell.pictures = pictures;
            (table_cell.across, table_cell.joins_above) = joined(cell);
            let covered = table_cell.across;
            row_cells.push(table_cell);
            row_cells.extend((0..covered).map(|_| TableCell::new(String::new())));
        }

        if !row_cells.is_empty() {
            let raw_text: Vec<String> = row_cells.iter().map(|c| c.content.clone()).collect();

            // Without what stands in the columns that wide cells cover.
            let mut covered = 0;
            let mut own = raw_text.clone();
            let mut cells = row_cells.iter();
            own.retain(|_| {
                let across = cells.next().map_or(0, |c| c.across);
                let kept = covered == 0;
                covered = if kept { across } else { covered - 1 };
                kept
            });
            if is_first_row && appears_to_be_header(&own) {
                _raw_headers = raw_text;
                header_cells = row_cells;
                is_first_row = false;
            } else {
                raw_rows.push(raw_text);
                data_rows.push(row_cells);
                is_first_row = false;
            }
        }
    }

    // If no headers were detected, use the first row as headers
    if header_cells.is_empty() && !data_rows.is_empty() {
        header_cells = data_rows.remove(0);
        raw_rows.remove(0);
    }

    // Return table only if it has content
    if !header_cells.is_empty() || !data_rows.is_empty() {
        let mut table_data = TableData::new(header_cells, data_rows);
        table_data.metadata.page_break = page_break;
        Some(DocumentElement::Table { table: table_data })
    } else {
        None
    }
}

/// A cell as it is read.
#[derive(Default)]
struct CellParts {
    text: String,
    /// The text again, as runs.
    runs: Vec<FormattedRun>,
    formatting: TextFormatting,
    pictures: Vec<CellPicture>,
    page_break: bool,
}

impl CellParts {
    /// Add what a cell holds: paragraphs with their text boxes, and tables,
    /// one line for each of their rows.
    fn read(
        &mut self,
        children: &[docx_rs::TableCellContent],
        walker: &mut RunWalker,
        images: &Option<ImageExtractor>,
    ) {
        for content in children {
            match content {
                docx_rs::TableCellContent::Paragraph(para) => self.paragraph(para, walker, images),
                docx_rs::TableCellContent::Table(table) => {
                    for docx_rs::TableChild::TableRow(row) in &table.rows {
                        self.separate("\n");
                        let row_start = self.text.len();
                        for docx_rs::TableRowChild::TableCell(cell) in &row.cells {
                            let mut inner = CellParts::default();
                            inner.read(&cell.children, walker, images);
                            if self.text.len() > row_start && !inner.text.trim().is_empty() {
                                self.separate(" | ");
                            }
                            self.append(inner);
                        }
                    }
                }
                // The preparation pass takes content controls apart.
                _ => {}
            }
        }
    }

    fn paragraph(
        &mut self,
        para: &docx_rs::Paragraph,
        walker: &mut RunWalker,
        images: &Option<ImageExtractor>,
    ) {
        let below_text = !self.text.trim().is_empty();
        self.pictures.extend(super::pictures::of(para).map(|pic| {
            CellPicture {
                image_path: images
                    .as_ref()
                    .and_then(|i| i.get_image_path(&pic.id).cloned()),
                width: Some(pic.size.0 / EMU_PER_PIXEL).filter(|w| *w > 0),
                below_text,
            }
        }));
        let walked = walker.paragraph(para);
        let mut runs = walked.runs;
        self.page_break |= runs.iter().any(|r| r.meta.page_break);
        // A cell has no room for an equation of its own.
        runs.extend(walked.display_math.into_iter().map(|m| FormattedRun {
            text: format!(" ${}$", m.latex),
            formatting: TextFormatting {
                math: true,
                ..TextFormatting::default()
            },
            ..FormattedRun::default()
        }));
        self.push(&runs);
        // Nor for a text box.
        for line in walked.text_boxes.into_iter().flatten() {
            self.push(&[FormattedRun {
                text: line,
                ..FormattedRun::default()
            }]);
        }
    }

    /// Add a paragraph's runs, after a space.
    fn push(&mut self, runs: &[FormattedRun]) {
        let shown = || runs.iter().filter(|run| !run.is_deleted());
        if shown().all(|run| run.text.trim().is_empty()) {
            return;
        }
        self.separate(" ");
        for run in shown() {
            // The first bold or italic run sets the cell's formatting, else
            // the last run does
            if !self.formatting.bold && !self.formatting.italic {
                self.formatting = run.formatting.clone();
            }
            self.text.push_str(&run.text);
            self.runs.push(run.clone());
        }
    }

    fn separate(&mut self, with: &str) {
        if !self.text.is_empty() && !self.text.ends_with([' ', '\n']) {
            self.text.push_str(with);
            self.runs.push(FormattedRun {
                text: with.into(),
                ..FormattedRun::default()
            });
        }
    }

    /// Add what a cell of an inner table holds.
    fn append(&mut self, inner: CellParts) {
        let below_text = !self.text.trim().is_empty();
        self.pictures
            .extend(inner.pictures.into_iter().map(|picture| CellPicture {
                below_text: picture.below_text || below_text,
                ..picture
            }));
        self.page_break |= inner.page_break;
        self.text.push_str(&inner.text);
        self.runs.extend(inner.runs);
    }
}

/// How many more columns `cell` covers, and whether it is joined to the one
/// above it. docx-rs keeps both to itself, but writes them out.
fn joined(cell: &docx_rs::TableCell) -> (usize, bool) {
    /// Word has no more columns than this.
    const COLUMNS: u64 = 63;
    if !cell.has_numbering && cell.property == docx_rs::TableCellProperty::new() {
        return (0, false);
    }
    let Ok(property) = serde_json::to_value(&cell.property) else {
        return (0, false);
    };
    let span = property["gridSpan"].as_u64().unwrap_or(1);
    let across = span.clamp(1, COLUMNS) - 1;
    (across as usize, property["verticalMerge"] == "continue")
}

/// Detect if a row appears to be a header based on heuristics
fn appears_to_be_header(row: &[String]) -> bool {
    // Heuristics to detect if a row is likely a header
    let total_chars: usize = row.iter().map(|cell| cell.len()).sum();
    let avg_length = if !row.is_empty() {
        total_chars / row.len()
    } else {
        0
    };

    // Headers tend to be shorter and more concise
    if avg_length > 50 {
        return false;
    }

    // Check if most cells contain typical header words or are short phrases
    let header_indicators = row
        .iter()
        .filter(|cell| {
            let cell_lower = cell.to_lowercase();
            let word_count = cell.split_whitespace().count();

            // Short phrases (1-3 words) are often headers
            if word_count <= 3 && !cell.trim().is_empty() {
                return true;
            }

            // Common header words
            if cell_lower.contains("name")
                || cell_lower.contains("date")
                || cell_lower.contains("amount")
                || cell_lower.contains("type")
                || cell_lower.contains("status")
                || cell_lower.contains("id")
                || cell_lower.contains("description")
                || cell_lower.contains("count")
            {
                return true;
            }

            false
        })
        .count();

    // If more than half the cells look like headers, treat the row as a header
    header_indicators > row.len() / 2
}

// Enhanced table processing functions
impl TableData {
    pub fn new(headers: Vec<TableCell>, rows: Vec<Vec<TableCell>>) -> Self {
        let column_count = headers.len();
        let row_count = rows.len();
        let has_headers = !headers.is_empty();

        // Calculate optimal column widths
        let column_widths = calculate_column_widths(&headers, &rows);

        // Determine column alignments
        let column_alignments = determine_column_alignments(&headers, &rows);

        let metadata = TableMetadata {
            column_count,
            row_count,
            has_headers,
            column_widths,
            column_alignments,
            title: None,
            page_break: false,
        };

        Self {
            headers,
            rows,
            metadata,
        }
    }

    pub fn _get_column_width(&self, column_index: usize) -> usize {
        self.metadata
            .column_widths
            .get(column_index)
            .copied()
            .unwrap_or(10)
    }

    pub fn _get_column_alignment(&self, column_index: usize) -> TextAlignment {
        self.metadata
            .column_alignments
            .get(column_index)
            .copied()
            .unwrap_or(TextAlignment::Left)
    }
}

impl TableCell {
    pub fn new(content: String) -> Self {
        let data_type = detect_cell_data_type(&content);
        let alignment = default_alignment_for_type(data_type);

        Self {
            content,
            alignment,
            formatting: TextFormatting::default(),
            data_type,
            marks: Vec::new(),
            pictures: Vec::new(),
            across: 0,
            joins_above: false,
        }
    }

    pub fn _with_alignment(mut self, alignment: TextAlignment) -> Self {
        self.alignment = alignment;
        self
    }

    pub fn with_formatting(mut self, formatting: TextFormatting) -> Self {
        self.formatting = formatting;
        self
    }

    pub fn display_width(&self) -> usize {
        // Calculate display width considering unicode characters
        unicode_segmentation::UnicodeSegmentation::graphemes(self.content.as_str(), true).count()
    }
}

/// Calculate optimal column widths based on content
fn calculate_column_widths(headers: &[TableCell], rows: &TableRows) -> Vec<usize> {
    if headers.is_empty() {
        return Vec::new();
    }

    let mut widths = headers
        .iter()
        .map(|h| h.display_width())
        .collect::<Vec<_>>();

    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if let Some(current_width) = widths.get_mut(i) {
                *current_width = (*current_width).max(cell.display_width());
            }
        }
    }

    // Ensure minimum width of 3 characters per column
    widths.iter_mut().for_each(|w| *w = (*w).max(3));

    widths
}

/// Determine column alignments based on data types
fn determine_column_alignments(headers: &[TableCell], rows: &TableRows) -> Vec<TextAlignment> {
    let column_count = headers.len();
    let mut alignments = vec![TextAlignment::Left; column_count];

    for (col_index, alignment) in alignments.iter_mut().enumerate().take(column_count) {
        let mut numeric_count = 0;
        let mut total_count = 0;

        // Check data types in this column
        for row in rows {
            if let Some(cell) = row.get(col_index) {
                total_count += 1;
                if matches!(
                    cell.data_type,
                    CellDataType::Number | CellDataType::Currency | CellDataType::Percentage
                ) {
                    numeric_count += 1;
                }
            }
        }

        // If more than 70% of cells are numeric, right-align the column
        if total_count > 0 && (numeric_count as f32 / total_count as f32) > 0.7 {
            *alignment = TextAlignment::Right;
        }
    }

    alignments
}

/// Detect the data type of a cell's content
fn detect_cell_data_type(content: &str) -> CellDataType {
    let trimmed = content.trim();

    if trimmed.is_empty() {
        return CellDataType::Empty;
    }

    // Check for currency
    if trimmed.starts_with('$')
        || trimmed.starts_with('\u{20AC}')
        || trimmed.starts_with('\u{00A3}')
    {
        return CellDataType::Currency;
    }

    // Check for percentage
    if trimmed.ends_with('%') {
        return CellDataType::Percentage;
    }

    // Check for boolean
    let lower = trimmed.to_lowercase();
    if matches!(lower.as_str(), "true" | "false" | "yes" | "no" | "y" | "n") {
        return CellDataType::Boolean;
    }

    // Check for number (including with commas)
    let number_candidate = trimmed.replace(',', "");
    if number_candidate.parse::<f64>().is_ok() {
        return CellDataType::Number;
    }

    // Check for date patterns (basic)
    if trimmed.contains('/') || trimmed.contains('-') {
        let parts: Vec<&str> = trimmed.split(['/', '-']).collect();
        if parts.len() == 3 && parts.iter().all(|p| p.parse::<u32>().is_ok()) {
            return CellDataType::Date;
        }
    }

    CellDataType::Text
}

/// Get default alignment for a data type
fn default_alignment_for_type(data_type: CellDataType) -> TextAlignment {
    match data_type {
        CellDataType::Number | CellDataType::Currency | CellDataType::Percentage => {
            TextAlignment::Right
        }
        CellDataType::Boolean => TextAlignment::Center,
        _ => TextAlignment::Left,
    }
}

#[cfg(test)]
mod tests {
    use super::super::prep::Prepared;
    use super::*;
    use docx_rs::{Paragraph, Run, Table, TableRow};
    use std::collections::HashMap;

    fn docx_cell(text: &str) -> docx_rs::TableCell {
        docx_rs::TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text(text)))
    }

    fn docx_row(cells: &[&str]) -> TableRow {
        TableRow::new(cells.iter().map(|c| docx_cell(c)).collect())
    }

    // --- detect_cell_data_type ---

    #[test]
    fn detect_cell_data_type_empty() {
        assert_eq!(detect_cell_data_type(""), CellDataType::Empty);
        assert_eq!(detect_cell_data_type("   "), CellDataType::Empty);
    }

    #[test]
    fn detect_cell_data_type_currency() {
        assert_eq!(detect_cell_data_type("$1,234.56"), CellDataType::Currency);
        assert_eq!(detect_cell_data_type("\u{20AC}99"), CellDataType::Currency); // Euro
        assert_eq!(detect_cell_data_type("\u{00A3}50"), CellDataType::Currency);
        // Pound
    }

    #[test]
    fn detect_cell_data_type_percentage() {
        assert_eq!(detect_cell_data_type("42%"), CellDataType::Percentage);
    }

    #[test]
    fn detect_cell_data_type_boolean_is_case_insensitive() {
        for v in ["true", "FALSE", "Yes", "no", "Y", "n"] {
            assert_eq!(
                detect_cell_data_type(v),
                CellDataType::Boolean,
                "input: {v}"
            );
        }
    }

    #[test]
    fn detect_cell_data_type_number_handles_commas() {
        assert_eq!(detect_cell_data_type("1234"), CellDataType::Number);
        assert_eq!(detect_cell_data_type("1,234,567.89"), CellDataType::Number);
        assert_eq!(detect_cell_data_type("-42.5"), CellDataType::Number);
    }

    #[test]
    fn detect_cell_data_type_date_requires_three_numeric_parts() {
        assert_eq!(detect_cell_data_type("2026-07-07"), CellDataType::Date);
        assert_eq!(detect_cell_data_type("07/07/2026"), CellDataType::Date);
        // Two parts only (looks like a fraction or a range, not a date).
        assert_eq!(detect_cell_data_type("10/20"), CellDataType::Text);
    }

    #[test]
    fn detect_cell_data_type_falls_back_to_text() {
        assert_eq!(detect_cell_data_type("Widget A"), CellDataType::Text);
    }

    // --- default_alignment_for_type ---

    #[test]
    fn default_alignment_for_type_matches_expected_layout() {
        assert_eq!(
            default_alignment_for_type(CellDataType::Number),
            TextAlignment::Right
        );
        assert_eq!(
            default_alignment_for_type(CellDataType::Currency),
            TextAlignment::Right
        );
        assert_eq!(
            default_alignment_for_type(CellDataType::Percentage),
            TextAlignment::Right
        );
        assert_eq!(
            default_alignment_for_type(CellDataType::Boolean),
            TextAlignment::Center
        );
        assert_eq!(
            default_alignment_for_type(CellDataType::Text),
            TextAlignment::Left
        );
        assert_eq!(
            default_alignment_for_type(CellDataType::Empty),
            TextAlignment::Left
        );
    }

    // --- TableCell::new (public constructor, exercises the two functions above together) ---

    #[test]
    fn table_cell_new_infers_type_and_alignment_together() {
        let cell = TableCell::new("$1,000".to_string());
        assert_eq!(cell.data_type, CellDataType::Currency);
        assert_eq!(cell.alignment, TextAlignment::Right);
    }

    #[test]
    fn table_cell_display_width_counts_graphemes_not_bytes() {
        // A multi-byte emoji is one grapheme, and should count as 1, not 4.
        let cell = TableCell::new("a\u{1F600}b".to_string());
        assert_eq!(cell.display_width(), 3);
    }

    // --- appears_to_be_header ---

    #[test]
    fn appears_to_be_header_recognizes_short_labeled_columns() {
        let header = vec!["Name".to_string(), "Date".to_string(), "Amount".to_string()];
        assert!(appears_to_be_header(&header));
    }

    #[test]
    fn appears_to_be_header_rejects_long_prose_rows() {
        let data_row = vec![
            "This is a very long description of a line item that goes on and on".to_string(),
            "Another lengthy piece of free-form text content in this cell".to_string(),
        ];
        assert!(!appears_to_be_header(&data_row));
    }

    // --- calculate_column_widths ---

    #[test]
    fn calculate_column_widths_uses_widest_cell_per_column_with_minimum_of_three() {
        let headers = vec![
            TableCell::new("ID".to_string()),
            TableCell::new("Name".to_string()),
        ];
        let rows = vec![
            vec![
                TableCell::new("1".to_string()),
                TableCell::new("Widget".to_string()),
            ],
            vec![
                TableCell::new("2".to_string()),
                TableCell::new("A Much Longer Product Name".to_string()),
            ],
        ];
        let widths = calculate_column_widths(&headers, &rows);
        assert_eq!(widths[0], 3); // "ID" is 2 chars, clamped up to the minimum of 3
        assert_eq!(widths[1], "A Much Longer Product Name".len());
    }

    #[test]
    fn calculate_column_widths_empty_headers_returns_empty() {
        assert_eq!(
            calculate_column_widths(&[], &Vec::new()),
            Vec::<usize>::new()
        );
    }

    // --- determine_column_alignments ---

    #[test]
    fn determine_column_alignments_right_aligns_mostly_numeric_columns() {
        let headers = vec![
            TableCell::new("Item".to_string()),
            TableCell::new("Price".to_string()),
        ];
        let rows = vec![
            vec![
                TableCell::new("Widget".to_string()),
                TableCell::new("$10".to_string()),
            ],
            vec![
                TableCell::new("Gadget".to_string()),
                TableCell::new("$20".to_string()),
            ],
            vec![
                TableCell::new("Gizmo".to_string()),
                TableCell::new("$30".to_string()),
            ],
        ];
        let alignments = determine_column_alignments(&headers, &rows);
        assert_eq!(alignments[0], TextAlignment::Left);
        assert_eq!(alignments[1], TextAlignment::Right);
    }

    #[test]
    fn determine_column_alignments_leaves_mixed_columns_left_aligned() {
        let headers = vec![TableCell::new("Notes".to_string())];
        // Only 1 of 3 rows is numeric (33%) - below the 70% threshold.
        let rows = vec![
            vec![TableCell::new("42".to_string())],
            vec![TableCell::new("see attached".to_string())],
            vec![TableCell::new("n/a".to_string())],
        ];
        let alignments = determine_column_alignments(&headers, &rows);
        assert_eq!(alignments[0], TextAlignment::Left);
    }

    // --- extract_table_data (end-to-end through the real docx-rs types) ---

    #[test]
    fn extract_table_data_detects_header_row_and_parses_body() {
        let table = Table::new(vec![
            docx_row(&["Item", "Price"]),
            docx_row(&["Widget", "$10"]),
            docx_row(&["Gadget", "$20"]),
        ]);

        let prepared = Prepared::default();
        let mut walker = RunWalker::new(&prepared, &[], HashMap::new());
        let element =
            extract_table_data(&table.rows, &mut walker, &None).expect("table should have content");
        let DocumentElement::Table { table: data } = element else {
            panic!("expected a Table element");
        };

        assert_eq!(data.headers.len(), 2);
        assert_eq!(data.headers[0].content, "Item");
        assert_eq!(data.headers[1].content, "Price");
        assert_eq!(data.rows.len(), 2);
        assert_eq!(data.rows[0][0].content, "Widget");
        assert_eq!(data.rows[0][1].content, "$10");
        assert_eq!(data.rows[0][1].data_type, CellDataType::Currency);
        assert!(data.metadata.has_headers);
    }

    #[test]
    fn extract_table_data_falls_back_to_first_row_when_no_header_detected() {
        // Long, prose-like first row - appears_to_be_header should reject it,
        // so it falls back to using the first row as headers anyway.
        let table = Table::new(vec![docx_row(&[
            "This first row is long enough that it will not look like a header",
        ])]);

        let prepared = Prepared::default();
        let mut walker = RunWalker::new(&prepared, &[], HashMap::new());
        let element =
            extract_table_data(&table.rows, &mut walker, &None).expect("table should have content");
        let DocumentElement::Table { table: data } = element else {
            panic!("expected a Table element");
        };
        assert_eq!(data.headers.len(), 1);
        assert!(data.rows.is_empty());
    }

    #[test]
    fn extract_table_data_finds_the_pictures_of_cells() {
        let picture = |id: &str| {
            let mut pic = docx_rs::Pic::new_with_dimensions(Vec::new(), 96, 48);
            pic.id = id.into();
            docx_rs::Paragraph::new().add_run(Run::new().add_image(pic))
        };
        let text = |t: &str| docx_rs::Paragraph::new().add_run(Run::new().add_text(t));
        let cell = docx_rs::TableCell::new()
            .add_paragraph(picture("rId1"))
            .add_paragraph(text("a, before"))
            .add_paragraph(picture("rId2"));
        let table = docx_rs::Table::new(vec![TableRow::new(vec![cell])]);
        let prepared = Prepared::default();
        let mut walker = RunWalker::new(&prepared, &[], HashMap::new());
        let element = extract_table_data(&table.rows, &mut walker, &None).expect("table data");
        let DocumentElement::Table { table } = element else {
            panic!("a table");
        };
        assert!(table.is_of_pictures());
        let found: Vec<_> = table.pictures().map(|p| (p.width, p.below_text)).collect();
        assert_eq!(found, [(Some(96), false), (Some(96), true)]);
        assert_eq!(table.headers[0].content, "a, before");
    }

    #[test]
    fn joined_cells_keep_the_columns_in_line() {
        use docx_rs::VMergeType::{Continue, Restart};
        let table = Table::new(vec![
            TableRow::new(vec![
                docx_cell("Method A").grid_span(2),
                docx_cell("Method B"),
            ]),
            TableRow::new(vec![docx_cell("Site"), docx_cell("X"), docx_cell("X")]),
            TableRow::new(vec![
                docx_cell("1").vertical_merge(Restart),
                docx_cell("2.5"),
                docx_cell("3.5"),
            ]),
            TableRow::new(vec![
                docx_cell("").vertical_merge(Continue),
                docx_cell("4.5"),
                docx_cell("5.5"),
            ]),
        ]);
        let prepared = Prepared::default();
        let mut walker = RunWalker::new(&prepared, &[], HashMap::new());
        let element = extract_table_data(&table.rows, &mut walker, &None).unwrap();
        let DocumentElement::Table { table } = element else {
            panic!("not a table")
        };
        let headers: Vec<_> = table.headers.iter().map(|c| c.content.as_str()).collect();
        assert_eq!(headers, ["Method A", "", "Method B"]);
        assert_eq!(table.headers[0].across, 1);
        assert!(table.has_second_header());
        assert!(table.rows[2][0].joins_above && !table.rows[1][0].joins_above);
        // Numbers under the header are the first of the values.
        let mut values = table.clone();
        values.rows.remove(0);
        assert!(!values.has_second_header());
    }

    #[test]
    fn extract_table_data_returns_none_for_empty_table() {
        let table = Table::new(vec![]);
        let prepared = Prepared::default();
        let mut walker = RunWalker::new(&prepared, &[], HashMap::new());
        assert!(extract_table_data(&table.rows, &mut walker, &None).is_none());
    }

    #[test]
    fn extract_table_data_reads_tracked_changes_and_links_in_cells() {
        use docx_rs::{Delete, Hyperlink, HyperlinkType, Insert};
        let cell = docx_rs::TableCell::new()
            .add_paragraph(
                Paragraph::new()
                    .add_run(Run::new().add_text("Old"))
                    .add_insert(Insert::new(Run::new().add_text("er")))
                    .add_delete(Delete::new().add_run(Run::new().add_delete_text(" gone"))),
            )
            .add_paragraph(Paragraph::new().add_hyperlink(
                Hyperlink::new("x", HyperlinkType::Anchor).add_run(Run::new().add_text("link")),
            ));
        let table = Table::new(vec![
            TableRow::new(vec![docx_cell("Name")]),
            TableRow::new(vec![cell]),
        ]);
        let prepared = Prepared::default();
        let mut walker = RunWalker::new(&prepared, &[], HashMap::new());
        let element =
            extract_table_data(&table.rows, &mut walker, &None).expect("table should have content");
        let DocumentElement::Table { table: data } = element else {
            panic!("expected a Table element");
        };
        assert_eq!(data.rows[0][0].content, "Older link");
    }
}

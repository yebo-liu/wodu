//! Document loading and orchestration
//!
//! This module contains the main `load_document()` function that orchestrates
//! the entire document parsing process, coordinating all the specialized parsing
//! modules to transform a DOCX file into our internal Document representation.

use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::path::Path;

// Import types from the models module
use super::models::*;
// Import I/O functions
use super::io::validate_docx_file;
// Import cleanup functions
use super::cleanup::{clean_word_list_markers, estimate_page_count};
// Import numbering management
use super::parsing::numbering::{
    analyze_heading_structure, HeadingInfo, HeadingNumberTracker, NumberingResolver,
};
// Import list processing
use super::parsing::list::group_list_items;
// Import text extraction
use super::parsing::formatting::extract_paragraph_text;
// Import heading detection
use super::parsing::heading::{
    detect_heading_from_text, detect_heading_with_numbering, HeadingStyles,
};
// Import table extraction
use super::parsing::table::extract_table_data;
// Import the preparation pass and the run walker
use super::parsing::prep;
use super::parsing::runs::{comment_end_id, RunWalker, WalkedParagraph};
use crate::image_extractor::ImageExtractor;

/// Mutable state threaded through the document-tree walk in `load_document`.
struct ParsingState<'a> {
    elements: Vec<DocumentElement>,
    word_count: usize,
    numbering_resolver: NumberingResolver,
    heading_tracker: HeadingNumberTracker,
    /// Heading level of each paragraph style.
    heading_styles: HeadingStyles,
    image_extractor: Option<ImageExtractor>,
    /// Reads every paragraph's runs, following fields, comment ranges and
    /// notes across paragraphs.
    walker: RunWalker<'a>,
    /// A page started in a paragraph with no text (a picture): the next
    /// paragraph with text carries it.
    page_break_pending: bool,
}

/// Main document loading function that orchestrates the entire parsing process
///
/// This function:
/// 1. Validates the DOCX file
/// 2. Extracts metadata (title, file size, etc.)
/// 3. Optionally extracts images
/// 4. Processes document structure (paragraphs, tables, headings, lists)
/// 5. Integrates equations (both inline and display)
/// 6. Post-processes elements (grouping lists, cleaning markers)
/// 7. Returns a fully parsed Document
pub fn load_document(file_path: &Path, image_options: ImageOptions) -> Result<Document> {
    if super::formats::is_markdown(file_path) {
        return super::markdown::load(file_path, image_options);
    }
    if super::formats::is_plain(file_path) {
        return super::plain::load(file_path, image_options);
    }
    // A Word 97-2003 .doc is read through a temporary .docx.
    if super::convert::format(file_path)? == super::convert::Format::Legacy {
        let converted = super::convert::to_docx(file_path)?;
        let mut document = load_docx(&converted.path, image_options)?;
        document.title = extract_title(file_path);
        document.metadata.file_path = file_path.to_string_lossy().to_string();
        document.metadata.file_size = std::fs::metadata(file_path)?.len();
        return Ok(document);
    }
    load_docx(file_path, image_options)
}

fn load_docx(file_path: &Path, image_options: ImageOptions) -> Result<Document> {
    // Validate file type before attempting to parse
    validate_docx_file(file_path)?;

    let file_size = std::fs::metadata(file_path)?.len();

    let file_data = std::fs::read(file_path)?;
    // Rewrite what docx-rs would drop (field payloads, note references,
    // moves) into text it keeps, and read the note bodies. A package the
    // pass cannot read is handed to docx-rs as it is.
    let prepared = prep::prepare(&file_data).unwrap_or_default();
    let docx = docx_rs::read_docx(prepared.package.as_deref().unwrap_or(&file_data))?;

    let title = extract_title(file_path);

    let comments = build_comments(docx.comments.inner(), &docx.comments_extended);
    let mut comment_index = HashMap::new();
    for (index, comment) in comments.iter().enumerate() {
        comment_index.entry(comment.id).or_insert(index);
    }

    let heading_styles = HeadingStyles::new(&docx.styles);
    let mut state = ParsingState {
        elements: Vec::new(),
        word_count: 0,
        numbering_resolver: NumberingResolver::build_from_docx(&docx.numberings),
        heading_tracker: build_heading_tracker(&docx.document, &heading_styles),
        heading_styles,
        image_extractor: build_image_extractor(&image_options, file_path)?,
        walker: RunWalker::new(&prepared, &docx.hyperlinks, comment_index),
        page_break_pending: false,
    };

    // Enhanced content extraction with style information
    for child in &docx.document.children {
        match child {
            docx_rs::DocumentChild::Paragraph(para) => process_paragraph(para, &mut state),
            docx_rs::DocumentChild::Table(table) => process_table(&table.rows, &mut state),
            docx_rs::DocumentChild::CommentStart(start) => state.walker.comment_start(start.id),
            docx_rs::DocumentChild::CommentEnd(end) => {
                if let Some(id) = comment_end_id(end) {
                    state.walker.comment_end(id);
                }
            }
            _ => {
                // Handle other document elements (images, etc.) in future
            }
        }
    }

    let (notes, citations) = state.walker.finish();

    let elements = state.elements;

    // Post-process to group consecutive list items (only for text-based lists)
    // Word numbering-based lists are already properly formatted
    let elements = group_list_items(elements);

    // Clean up Word list markers
    let elements = clean_word_list_markers(elements);

    let metadata = build_metadata(file_path, file_size, state.word_count);

    let mut document = Document {
        title,
        metadata,
        elements,
        image_options,
        comments,
        notes,
        citations,
        extra: Default::default(),
    };
    // Citations typed as text, linked to the reference list.
    super::parsing::text_citations::link(&mut document);
    Ok(document)
}

/// `Document::comments` from docx-rs's comments, in Word's order. A reply's
/// parent comes from `parent_comment_id` (which docx-rs derives from
/// commentsExtended); a comment is done when commentsExtended marks one of
/// its paragraphs (by `w14:paraId`) done.
fn build_comments(
    comments: &[docx_rs::Comment],
    extended: &docx_rs::CommentsExtended,
) -> Vec<Comment> {
    let done_paragraphs: HashSet<&str> = extended
        .children
        .iter()
        .filter(|ex| ex.done)
        .map(|ex| ex.paragraph_id.as_str())
        .collect();
    let mut index_by_id = HashMap::new();
    for (index, comment) in comments.iter().enumerate() {
        index_by_id.entry(comment.id).or_insert(index);
    }

    comments
        .iter()
        .map(|comment| {
            let mut paragraphs = Vec::new();
            let mut done = false;
            for child in &comment.children {
                if let docx_rs::CommentChild::Paragraph(para) = child {
                    paragraphs.push(extract_paragraph_text(para));
                    done |= done_paragraphs.contains(para.id.as_str());
                }
            }
            Comment {
                id: comment.id,
                author: comment.author.clone(),
                date: comment.date.clone(),
                text: paragraphs.join("\n").trim().to_string(),
                parent: comment
                    .parent_comment_id
                    .and_then(|id| index_by_id.get(&id).copied()),
                done,
            }
        })
        .collect()
}

/// Derive the document title from the file's stem (filename without extension).
pub(super) fn extract_title(file_path: &Path) -> String {
    file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled Document")
        .to_string()
}

/// Build a heading number tracker, enabling auto-numbering if the document's
/// heading structure suggests it wasn't explicitly numbered by the author.
fn build_heading_tracker(
    document: &docx_rs::Document,
    styles: &HeadingStyles,
) -> HeadingNumberTracker {
    let mut tracker = HeadingNumberTracker::new();
    if analyze_heading_structure(document, styles) {
        tracker.enable_auto_numbering();
    }
    tracker
}

/// Extract images up front (if enabled) so they're available for lookup
/// while walking the document tree.
fn build_image_extractor(
    image_options: &ImageOptions,
    file_path: &Path,
) -> Result<Option<ImageExtractor>> {
    if !image_options.enabled {
        return Ok(None);
    }
    let mut extractor = ImageExtractor::new()?;
    extractor.extract_by_relationship(file_path)?;
    Ok(Some(extractor))
}

pub(super) fn build_metadata(
    file_path: &Path,
    file_size: u64,
    word_count: usize,
) -> DocumentMetadata {
    DocumentMetadata {
        file_path: file_path.to_string_lossy().to_string(),
        file_size,
        word_count,
        page_count: estimate_page_count(word_count),
        created: None, // Simplified for now
        modified: None,
        author: None,
    }
}

/// Process a table. A row that is one cell holding a table is a frame around
/// it, so what it holds is shown as if it stood in the text, and the rows
/// before and after it as tables; so is every row of a table with no more than
/// one cell in any row.
fn process_table(rows: &[docx_rs::TableChild], state: &mut ParsingState) {
    fn only_cell(row: &docx_rs::TableChild) -> Option<&docx_rs::TableCell> {
        let docx_rs::TableChild::TableRow(row) = row;
        match row.cells.as_slice() {
            [docx_rs::TableRowChild::TableCell(cell)] => Some(cell),
            _ => None,
        }
    }
    let frames_table = |row: &docx_rs::TableChild| {
        only_cell(row).is_some_and(|cell| {
            let mut inside = cell.children.iter();
            inside.any(|c| matches!(c, docx_rs::TableCellContent::Table(_)))
        })
    };
    let all_frames = rows.iter().any(frames_table) && rows.iter().all(|r| only_cell(r).is_some());

    let mut start = 0;
    for (at, row) in rows.iter().enumerate() {
        let Some(cell) = only_cell(row).filter(|_| all_frames || frames_table(row)) else {
            continue;
        };
        push_table(&rows[start..at], state);
        start = at + 1;
        for content in &cell.children {
            match content {
                docx_rs::TableCellContent::Paragraph(para) => process_paragraph(para, state),
                docx_rs::TableCellContent::Table(table) => process_table(&table.rows, state),
                _ => {}
            }
        }
    }
    push_table(&rows[start..], state);
}

fn push_table(rows: &[docx_rs::TableChild], state: &mut ParsingState) {
    if let Some(table) = extract_table_data(rows, &mut state.walker, &state.image_extractor) {
        state.elements.push(table);
    }
}

/// Process a single top-level paragraph, pushing zero or more elements
/// (paragraph/heading/list-item/code-block, any inline images encountered,
/// and any text-box shapes) onto `state.elements`.
fn process_paragraph(para: &docx_rs::Paragraph, state: &mut ParsingState) {
    // Check for list numbering properties (Word's automatic lists)
    let list_info = detect_list_from_paragraph_numbering(para);

    // Check for images in this paragraph first
    extract_inline_images(para, &state.image_extractor, &mut state.elements);

    // Detect paragraph style (used for code blocks, block quotes, etc.)
    let para_style = para
        .property
        .style
        .as_ref()
        .map(|s| s.val.as_str())
        .unwrap_or("");
    let is_code_block = para_style == "SourceCode" || para_style == "VerbatimChar";

    // Extract runs with individual formatting, preserving line breaks.
    // Text box shapes (DrawingData::TextBox) are collected separately so they
    // are always emitted as plain paragraphs regardless of the parent style.
    let WalkedParagraph {
        runs: mut formatted_runs,
        text_boxes: textbox_groups,
        display_math,
    } = state.walker.paragraph(para);
    let page_break = formatted_runs.iter().any(|r| r.meta.page_break);

    // The final text (tracked deletions left out) drives word count, heading
    // detection and the element's kind
    let total_text = FormattedRun::final_text(&formatted_runs);
    let has_text = !total_text.trim().is_empty();
    if has_text && std::mem::take(&mut state.page_break_pending) && !page_break {
        formatted_runs.insert(
            0,
            FormattedRun {
                meta: crate::document::RunMeta {
                    page_break: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        );
    } else if !has_text && page_break {
        state.page_break_pending = true;
    }

    if has_text {
        state.word_count += total_text.split_whitespace().count();

        // Check for heading with potential numbering
        let heading_info = detect_heading_with_numbering(para, &total_text, &state.heading_styles);

        // Priority: code block > list numbering > heading style > text heuristics
        push_paragraph_element(
            &total_text,
            formatted_runs,
            is_code_block,
            list_info,
            heading_info,
            &mut state.numbering_resolver,
            &mut state.heading_tracker,
            &mut state.elements,
        );
    } else if formatted_runs.iter().any(|run| !run.text.trim().is_empty()) {
        // Only deleted text: a plain paragraph, which the final view drops
        // and the views showing deletions keep
        state.elements.push(DocumentElement::Paragraph {
            runs: FormattedRun::consolidate_runs(formatted_runs),
        });
    }

    // Display equations follow the paragraph's text (most stand alone).
    for math in display_math {
        state.elements.push(DocumentElement::Equation {
            latex: math.latex,
            fallback: math.fallback,
        });
    }

    // Emit each text box as a distinct TextBox element (one per shape)
    for group in textbox_groups {
        state.word_count += group
            .iter()
            .map(|s| s.split_whitespace().count())
            .sum::<usize>();
        state
            .elements
            .push(DocumentElement::TextBox { lines: group });
    }
}

/// Detect Drawing runs in a paragraph and, if an extracted image is available
/// for this position, push an Image element (maintaining document order).
fn extract_inline_images(
    para: &docx_rs::Paragraph,
    image_extractor: &Option<ImageExtractor>,
    elements: &mut Vec<DocumentElement>,
) {
    let Some(extractor) = image_extractor else {
        return;
    };
    for pic in super::parsing::pictures::of(para) {
        // Match the drawing to its own figure through its relationship id
        // (r:embed); figures we could not extract show a text placeholder.
        let number = elements
            .iter()
            .filter(|e| matches!(e, DocumentElement::Image { .. }))
            .count()
            + 1;
        elements.push(DocumentElement::Image {
            description: format!("Image {number}"),
            width: None,
            height: None,
            relationship_id: Some(pic.id.clone()),
            image_path: extractor.get_image_path(&pic.id).cloned(),
        });
    }
}

/// Decide what kind of element this paragraph becomes, in priority order:
/// code block > Word-numbered list item > styled/numbered heading > text-heuristic
/// heading or plain paragraph. Pushes the resulting element(s) onto `elements`.
#[allow(clippy::too_many_arguments)]
fn push_paragraph_element(
    total_text: &str,
    formatted_runs: Vec<FormattedRun>,
    is_code_block: bool,
    list_info: Option<ListInfo>,
    heading_info: Option<HeadingInfo>,
    numbering_resolver: &mut NumberingResolver,
    heading_tracker: &mut HeadingNumberTracker,
    elements: &mut Vec<DocumentElement>,
) {
    if is_code_block {
        elements.push(DocumentElement::CodeBlock {
            text: total_text.to_string(),
            language: None,
            tokens: Vec::new(),
        });
    } else if let Some(list_info) = list_info {
        push_word_list_item(formatted_runs, list_info, numbering_resolver, elements);
    } else if let Some(heading_info) = heading_info {
        let comments = heading_comments(&formatted_runs);
        let page_break = formatted_runs.iter().any(|r| r.meta.page_break);
        push_numbered_heading(
            total_text,
            heading_info,
            (comments, page_break),
            heading_tracker,
            elements,
        );
    } else {
        push_heading_or_paragraph(total_text, formatted_runs, elements);
    }
}

/// Push a Word automatic-numbering list item, formatted with the appropriate
/// indentation and bullet/number prefix (via `__WORD_LIST__`, cleaned up later
/// by `clean_word_list_markers`).
fn push_word_list_item(
    formatted_runs: Vec<FormattedRun>,
    list_info: ListInfo,
    numbering_resolver: &mut NumberingResolver,
    elements: &mut Vec<DocumentElement>,
) {
    let indent = "  ".repeat(list_info.level as usize);
    let prefix = if let Some(num_id) = list_info.num_id {
        if numbering_resolver.is_ordered(num_id, list_info.level) {
            numbering_resolver.generate_number(num_id, list_info.level)
        } else {
            "* ".to_string()
        }
    } else {
        "* ".to_string()
    };

    // For list items, preserve individual run formatting by creating separate prefix run
    // This maintains formatting fidelity while keeping bullets/numbers unformatted
    if !formatted_runs.is_empty() {
        // Create a prefix run with default formatting (no color, bold, etc.)
        let prefix_text = format!("__WORD_LIST__{indent}{prefix}");
        let prefix_run = FormattedRun {
            text: prefix_text,
            formatting: TextFormatting::default(),
            ..Default::default()
        };

        // Insert prefix run at the beginning, preserving text formatting
        let mut updated_runs = vec![prefix_run];
        updated_runs.extend(formatted_runs);

        elements.push(DocumentElement::Paragraph { runs: updated_runs });
    } else {
        // Fallback for empty runs
        let list_text = format!("__WORD_LIST__{indent}{prefix}");
        elements.push(DocumentElement::Paragraph {
            runs: vec![FormattedRun {
                text: list_text,
                formatting: TextFormatting::default(),
                ..Default::default()
            }],
        });
    }
}

/// Push a heading that was detected via explicit Word numbering/style
/// metadata (`detect_heading_with_numbering`), falling back to auto-numbering
/// if the document doesn't have its own explicit number for this heading.
fn push_numbered_heading(
    total_text: &str,
    heading_info: HeadingInfo,
    (comments, page_break): (Vec<usize>, bool),
    heading_tracker: &mut HeadingNumberTracker,
    elements: &mut Vec<DocumentElement>,
) {
    let heading_text = heading_info
        .clean_text
        .unwrap_or_else(|| total_text.trim().to_string());

    let number = if heading_info.number.is_some() {
        heading_info.number
    } else {
        // Generate automatic numbering if enabled for this document
        let auto_number = heading_tracker.get_number(heading_info.level);
        if auto_number.is_empty() {
            None
        } else {
            Some(auto_number)
        }
    };

    elements.push(DocumentElement::Heading {
        level: heading_info.level,
        text: heading_text,
        number,
        comments,
        page_break,
    });
}

/// The comments on any shown run of a heading, once each.
fn heading_comments(runs: &[FormattedRun]) -> Vec<usize> {
    let mut comments: Vec<usize> = runs
        .iter()
        .filter(|r| !r.is_deleted())
        .flat_map(|r| r.meta.comments.iter().copied())
        .collect();
    comments.sort_unstable();
    comments.dedup();
    comments
}

/// Fall back to text-heuristic heading detection (font weight, short length,
/// etc. - see `detect_heading_from_text`), otherwise emit a regular
/// paragraph with consolidated, formatting-preserving runs.
fn push_heading_or_paragraph(
    total_text: &str,
    formatted_runs: Vec<FormattedRun>,
    elements: &mut Vec<DocumentElement>,
) {
    // The heuristics read the first shown run's formatting, bold when most
    // of the shown text is bold (a bold label followed by a longer plain
    // link is not a heading)
    let shown: Vec<&FormattedRun> = formatted_runs
        .iter()
        .filter(|r| !r.is_deleted() && !r.text.trim().is_empty())
        .collect();
    let mut formatting = shown
        .first()
        .map(|r| r.formatting.clone())
        .unwrap_or_default();
    let visible_chars = |r: &&FormattedRun| r.text.chars().filter(|c| !c.is_whitespace()).count();
    let bold_chars: usize = shown
        .iter()
        .filter(|r| r.formatting.bold)
        .map(visible_chars)
        .sum();
    let all_chars: usize = shown.iter().map(visible_chars).sum();
    formatting.bold = bold_chars * 2 > all_chars;

    let level = detect_heading_from_text(total_text, &formatting);
    if let Some(level) = level {
        elements.push(DocumentElement::Heading {
            level,
            text: total_text.trim().to_string(),
            number: None,
            comments: heading_comments(&formatted_runs),
            page_break: formatted_runs.iter().any(|r| r.meta.page_break),
        });
    } else {
        // This is a regular paragraph - consolidate runs and preserve formatting
        let consolidated_runs = FormattedRun::consolidate_runs(formatted_runs);
        elements.push(DocumentElement::Paragraph {
            runs: consolidated_runs,
        });
    }
}

/// Internal structure for tracking Word list information
#[derive(Debug, Clone)]
struct ListInfo {
    level: u8,
    num_id: Option<i32>, // Word's numbering definition ID
}

/// Detect list properties from paragraph numbering metadata
fn detect_list_from_paragraph_numbering(para: &docx_rs::Paragraph) -> Option<ListInfo> {
    if let Some(num_pr) = &para.property.numbering_property {
        let level = num_pr.level.as_ref().map(|l| l.val as u8).unwrap_or(0);
        let num_id = num_pr.id.as_ref().map(|id| id.id as i32);
        return Some(ListInfo { level, num_id });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use docx_rs::{CommentExtended, CommentsExtended, Paragraph, Run};

    fn comment(id: usize, para_id: &str, text: &str) -> docx_rs::Comment {
        docx_rs::Comment::new(id)
            .author("Ann")
            .date("2024-01-01T00:00:00Z")
            .add_paragraph(
                Paragraph::new()
                    .id(para_id)
                    .add_run(Run::new().add_text(text)),
            )
    }

    #[test]
    fn build_comments_reads_parents_and_done_marks() {
        let comments = vec![
            comment(10, "AAAA0001", "Question"),
            comment(11, "AAAA0002", "Answer").parent_comment_id(10),
            comment(12, "AAAA0003", "Other"),
        ];
        let mut extended = CommentsExtended::new();
        extended.add_comments_extended(vec![
            CommentExtended::new("AAAA0001").done(),
            CommentExtended::new("AAAA0002").parent_paragraph_id("AAAA0001"),
            CommentExtended::new("AAAA0003"),
        ]);
        let built = build_comments(&comments, &extended);
        assert_eq!(built.len(), 3);
        assert_eq!(built[0].id, 10);
        assert_eq!(built[0].text, "Question");
        assert!(built[0].done);
        assert_eq!(built[0].parent, None);
        assert_eq!(built[1].parent, Some(0));
        assert!(!built[1].done);
        assert!(!built[2].done);
    }

    #[test]
    fn build_comments_joins_paragraphs_with_newlines() {
        let multi = docx_rs::Comment::new(1)
            .add_paragraph(Paragraph::new().add_run(Run::new().add_text("First")))
            .add_paragraph(Paragraph::new().add_run(Run::new().add_text("Second")));
        let built = build_comments(&[multi], &CommentsExtended::new());
        assert_eq!(built[0].text, "First\nSecond");
        assert_eq!(built[0].parent, None);
    }
}

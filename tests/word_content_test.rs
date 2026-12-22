//! Tracked changes, hyperlinks, comments, notes and fields, read from
//! documents built with docx-rs's writer and checked through the model, the
//! views and the exports.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use docx_rs::{
    Comment, Delete, Docx, FieldCharType, Footnote, Hyperlink, HyperlinkType, Insert, InstrText,
    Paragraph, Run, Table, TableCell, TableRow,
};
use wodu::document::view::{view, with_notes, ViewMode};
use wodu::document::{
    load_document, CitationSource, Document, DocumentElement, DocumentMetadata, FormattedRun,
    ImageOptions, Note, NoteKind, RevisionKind, RunMeta, TextFormatting,
};
use wodu::export::{format_as_markdown, format_as_text};

/// A .docx written to the temp directory, removed when dropped.
struct TempDocx(PathBuf);

impl TempDocx {
    fn new(name: &str, docx: Docx) -> Self {
        // Tests run in parallel and may build the same document: each file
        // gets its own name.
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "wodu-word-content-{}-{}-{name}.docx",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let file = std::fs::File::create(&path).expect("create temp docx");
        docx.build().pack(file).expect("write docx");
        TempDocx(path)
    }

    fn load(&self) -> Document {
        load_document(&self.0, ImageOptions::default()).expect("load docx")
    }
}

impl Drop for TempDocx {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn paragraphs(doc: &Document) -> Vec<&Vec<FormattedRun>> {
    doc.elements
        .iter()
        .filter_map(|e| match e {
            DocumentElement::Paragraph { runs } => Some(runs),
            _ => None,
        })
        .collect()
}

fn paragraph_texts(doc: &Document) -> Vec<String> {
    paragraphs(doc)
        .into_iter()
        .map(|runs| runs.iter().map(|r| r.text.as_str()).collect())
        .collect()
}

fn find_run<'a>(doc: &'a Document, text: &str) -> &'a FormattedRun {
    paragraphs(doc)
        .into_iter()
        .flatten()
        .find(|r| r.text == text)
        .unwrap_or_else(|| panic!("no run {text:?}"))
}

fn tracked_changes_docx() -> TempDocx {
    let docx = Docx::new()
        .add_paragraph(
            Paragraph::new()
                .add_run(Run::new().add_text("Kept "))
                .add_insert(
                    Insert::new(Run::new().add_text("added "))
                        .author("Ann")
                        .date("2024-05-01T10:00:00Z"),
                )
                .add_delete(
                    Delete::new()
                        .add_run(Run::new().add_delete_text("removed"))
                        .author("Bob")
                        .date("2024-05-02T11:00:00Z"),
                ),
        )
        .add_paragraph(
            Paragraph::new().add_delete(
                Delete::new()
                    .add_run(Run::new().add_delete_text("This paragraph was deleted."))
                    .author("Bob")
                    .date("2024-05-02T11:00:00Z"),
            ),
        )
        .add_paragraph(
            Paragraph::new().add_insert(
                Insert::new(Run::new().add_text("This paragraph was inserted."))
                    .author("Ann")
                    .date("2024-05-01T10:00:00Z"),
            ),
        );
    TempDocx::new("tracked", docx)
}

#[test]
fn insertions_are_read_and_deletions_kept_with_their_revision() {
    let file = tracked_changes_docx();
    let doc = file.load();

    let inserted = find_run(&doc, "added ");
    let change = inserted.meta.change.as_ref().expect("insertion");
    assert_eq!(change.kind, RevisionKind::Insert);
    assert_eq!(change.author, "Ann");
    assert_eq!(change.date, "2024-05-01T10:00:00Z");

    let deleted = find_run(&doc, "removed");
    assert!(deleted.is_deleted());
    let change = deleted.meta.change.as_ref().unwrap();
    assert_eq!(change.author, "Bob");
    assert_eq!(change.date, "2024-05-02T11:00:00Z");

    // Only the final text counts: "Kept added" + "This paragraph was inserted."
    assert_eq!(doc.metadata.word_count, 6);
}

#[test]
fn final_view_has_insertions_without_deletions() {
    let doc = view(&tracked_changes_docx().load(), ViewMode::Final);
    assert_eq!(
        paragraph_texts(&doc),
        vec!["Kept added ", "This paragraph was inserted."]
    );
}

#[test]
fn original_and_markup_views_keep_deletions() {
    let doc = tracked_changes_docx().load();

    let original = view(&doc, ViewMode::Original);
    assert_eq!(
        paragraph_texts(&original),
        vec!["Kept removed", "This paragraph was deleted."]
    );
    let removed = find_run(&original, "removed");
    assert_eq!(removed.meta.change.as_ref().unwrap().author, "Bob");

    let markup = view(&doc, ViewMode::Markup);
    assert_eq!(
        paragraph_texts(&markup),
        vec![
            "Kept added removed",
            "This paragraph was deleted.",
            "This paragraph was inserted."
        ]
    );
}

#[test]
fn text_export_of_the_final_view_leaves_deletions_out() {
    let text = format_as_text(&with_notes(view(
        &tracked_changes_docx().load(),
        ViewMode::Final,
    )));
    assert!(text.contains("Kept added"));
    assert!(text.contains("This paragraph was inserted."));
    assert!(!text.contains("removed"));
    assert!(!text.contains("was deleted"));
}

fn hyperlink_docx() -> TempDocx {
    let docx = Docx::new().add_paragraph(
        Paragraph::new()
            .add_run(Run::new().add_text("Visit "))
            .add_hyperlink(
                Hyperlink::new("https://example.com/page", HyperlinkType::External)
                    .add_run(Run::new().add_text("our "))
                    .add_run(Run::new().add_text("site").bold()),
            )
            .add_run(Run::new().add_text(" or "))
            .add_hyperlink(
                Hyperlink::new("methods", HyperlinkType::Anchor)
                    .add_run(Run::new().add_text("Methods")),
            )
            .add_run(Run::new().add_text(".")),
    );
    TempDocx::new("hyperlink", docx)
}

#[test]
fn hyperlink_text_is_read_with_its_target() {
    let doc = hyperlink_docx().load();
    assert_eq!(paragraph_texts(&doc), vec!["Visit our site or Methods."]);
    assert_eq!(
        find_run(&doc, "our ").meta.link.as_deref(),
        Some("https://example.com/page")
    );
    assert_eq!(
        find_run(&doc, "site").meta.link.as_deref(),
        Some("https://example.com/page")
    );
    assert_eq!(
        find_run(&doc, "Methods").meta.link.as_deref(),
        Some("#methods")
    );
    assert_eq!(find_run(&doc, "Visit ").meta.link, None);
}

#[test]
fn markdown_writes_links() {
    let markdown = format_as_markdown(&view(&hyperlink_docx().load(), ViewMode::Final));
    assert!(
        markdown.contains("Visit [our **site**](https://example.com/page) or [Methods](#methods)."),
        "{markdown}"
    );
}

#[test]
fn comments_and_replies_are_read_with_their_ranges() {
    let comment = Comment::new(1)
        .author("Ann")
        .date("2024-06-01T09:00:00Z")
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text("Please check")));
    let reply = Comment::new(2)
        .author("Bob")
        .date("2024-06-02T09:00:00Z")
        .parent_comment_id(1)
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text("Checked")));
    let docx = Docx::new().add_paragraph(
        Paragraph::new()
            .add_run(Run::new().add_text("before "))
            .add_comment_start(comment)
            .add_run(Run::new().add_text("one "))
            .add_comment_start(reply)
            .add_run(Run::new().add_text("both"))
            .add_comment_end(2)
            .add_comment_end(1)
            .add_run(Run::new().add_text(" after")),
    );
    let doc = TempDocx::new("comments", docx).load();

    assert_eq!(doc.comments.len(), 2);
    assert_eq!(doc.comments[0].id, 1);
    assert_eq!(doc.comments[0].author, "Ann");
    assert_eq!(doc.comments[0].date, "2024-06-01T09:00:00Z");
    assert_eq!(doc.comments[0].text, "Please check");
    assert_eq!(doc.comments[0].parent, None);
    assert_eq!(doc.comments[1].author, "Bob");
    assert_eq!(doc.comments[1].text, "Checked");
    assert_eq!(doc.comments[1].parent, Some(0));
    assert!(!doc.comments[0].done);

    assert!(find_run(&doc, "before ").meta.comments.is_empty());
    assert_eq!(find_run(&doc, "one ").meta.comments, vec![0]);
    assert_eq!(find_run(&doc, "both").meta.comments, vec![0, 1]);
    assert!(find_run(&doc, " after").meta.comments.is_empty());
}

#[test]
fn heading_text_includes_insertions_and_links_but_not_deletions() {
    let docx = Docx::new()
        .add_paragraph(
            Paragraph::new()
                .style("Heading1")
                .add_run(Run::new().add_text("Intro"))
                .add_insert(Insert::new(Run::new().add_text("duction")).author("Ann"))
                .add_delete(
                    Delete::new()
                        .add_run(Run::new().add_delete_text(" (draft)"))
                        .author("Bob"),
                ),
        )
        .add_paragraph(
            Paragraph::new().style("Heading2").add_hyperlink(
                Hyperlink::new("https://example.com", HyperlinkType::External)
                    .add_run(Run::new().add_text("Linked heading")),
            ),
        )
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text("Body text.")));
    let doc = TempDocx::new("heading", docx).load();

    let headings: Vec<(u8, &str)> = doc
        .elements
        .iter()
        .filter_map(|e| match e {
            DocumentElement::Heading { level, text, .. } => Some((*level, text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(headings, vec![(1, "Introduction"), (2, "Linked heading")]);
}

#[test]
fn heading_heuristics_read_the_text_now_shown() {
    let docx = Docx::new()
        // A bold label followed by a longer plain link is a paragraph
        .add_paragraph(
            Paragraph::new()
                .add_run(Run::new().add_text("E-mail: ").bold())
                .add_hyperlink(
                    Hyperlink::new("mailto:someone@example.com", HyperlinkType::External)
                        .add_run(Run::new().add_text("someone@example.com")),
                ),
        )
        // An inserted page break does not end up in the heading text
        .add_paragraph(
            Paragraph::new()
                .add_insert(
                    Insert::new(Run::new().add_break(docx_rs::BreakType::Page)).author("Ann"),
                )
                .add_run(Run::new().add_text("Introduction").bold()),
        )
        // A bold tab is not emphasised in markdown
        .add_paragraph(
            Paragraph::new()
                .add_run(Run::new().add_tab().bold())
                .add_run(Run::new().add_text("Indented sentence.")),
        );
    let doc = TempDocx::new("heuristics", docx).load();

    assert!(matches!(
        &doc.elements[0],
        DocumentElement::Paragraph { runs }
            if FormattedRun::final_text(runs) == "E-mail: someone@example.com"
    ));
    assert!(matches!(
        &doc.elements[1],
        DocumentElement::Heading { text, .. } if text == "Introduction"
    ));
    let markdown = format_as_markdown(&view(&doc, ViewMode::Final));
    assert!(markdown.contains("\n Indented sentence.\n"), "{markdown}");
}

#[test]
fn table_cells_hold_final_text() {
    let cell = TableCell::new().add_paragraph(
        Paragraph::new()
            .add_run(Run::new().add_text("1"))
            .add_insert(Insert::new(Run::new().add_text("0")).author("Ann"))
            .add_delete(
                Delete::new()
                    .add_run(Run::new().add_delete_text("5"))
                    .author("Bob"),
            ),
    );
    let docx = Docx::new().add_table(Table::new(vec![
        TableRow::new(vec![
            TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text("Name"))),
            TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text("Value"))),
        ]),
        TableRow::new(vec![
            TableCell::new().add_paragraph(
                Paragraph::new().add_insert(Insert::new(Run::new().add_text("Alpha"))),
            ),
            cell,
        ]),
    ]));
    let doc = TempDocx::new("table", docx).load();

    let table = doc
        .elements
        .iter()
        .find_map(|e| match e {
            DocumentElement::Table { table } => Some(table),
            _ => None,
        })
        .expect("table");
    assert_eq!(table.rows[0][0].content, "Alpha");
    assert_eq!(table.rows[0][1].content, "10");
    let marks = &table.rows[0][1].marks;
    assert_eq!(marks.len(), 1);
    assert_eq!((marks[0].start, marks[0].len), (1, 1));
    let change = marks[0].meta.change.as_ref().expect("insertion");
    assert_eq!(change.kind, RevisionKind::Insert);
    assert_eq!(change.author, "Ann");
}

#[test]
fn table_cells_keep_note_references_for_the_layout() {
    use wodu::layout::{AnchorKind, DocLayout, LayoutOptions};
    let noted = Paragraph::new()
        .add_run(Run::new().add_text("Kwagunt Formation"))
        .add_run(
            Run::new().add_footnote_reference(
                Footnote::new()
                    .add_content(Paragraph::new().add_run(Run::new().add_text("Corrected."))),
            ),
        );
    let docx = Docx::new().add_table(Table::new(vec![
        TableRow::new(vec![
            TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text("Unit"))),
            TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text("Age"))),
        ]),
        TableRow::new(vec![
            TableCell::new().add_paragraph(noted),
            TableCell::new().add_paragraph(Paragraph::new().add_run(Run::new().add_text("742"))),
        ]),
    ]));
    let doc = TempDocx::new("table-note", docx).load();
    let table = doc
        .elements
        .iter()
        .find_map(|e| match e {
            DocumentElement::Table { table } => Some(table),
            _ => None,
        })
        .expect("table");
    let cell = &table.rows[0][0];
    assert_eq!(cell.content, "Kwagunt Formation¹");
    assert_eq!(cell.marks.len(), 1);
    assert_eq!((cell.marks[0].start, cell.marks[0].len), (17, 1));
    assert_eq!(cell.marks[0].meta.note, Some(0));

    let layout = DocLayout::build(&doc, 80, &LayoutOptions::default());
    let note = layout
        .anchors
        .iter()
        .find(|a| a.kind == AnchorKind::Note)
        .expect("a note anchor in the table");
    assert_eq!(note.id, 0);
    assert_eq!(note.start, note.end);
    let row = &layout.blocks[note.start.block];
    assert_eq!(row.text.chars().nth(note.start.ch), Some('¹'));
}

fn plain(text: &str) -> FormattedRun {
    FormattedRun {
        text: text.to_string(),
        formatting: TextFormatting::default(),
        ..Default::default()
    }
}

fn note_ref(text: &str, note: usize) -> FormattedRun {
    FormattedRun {
        meta: RunMeta {
            note: Some(note),
            ..Default::default()
        },
        ..plain(text)
    }
}

/// A document with two footnotes and an endnote, referenced from one
/// paragraph, built by hand.
fn noted_document() -> Document {
    Document {
        title: "Notes".to_string(),
        metadata: DocumentMetadata {
            file_path: "notes.docx".to_string(),
            file_size: 0,
            word_count: 0,
            page_count: 0,
            created: None,
            modified: None,
            author: None,
        },
        elements: vec![DocumentElement::Paragraph {
            runs: vec![
                plain("Claim"),
                note_ref("¹", 0),
                plain(" and another"),
                note_ref("²", 1),
                plain(", see"),
                note_ref("¹", 2),
                plain("."),
            ],
        }],
        image_options: ImageOptions::default(),
        comments: Vec::new(),
        notes: vec![
            Note {
                runs: Vec::new(),
                kind: NoteKind::Footnote,
                id: 2,
                number: 1,
                text: "First footnote.".to_string(),
            },
            Note {
                runs: Vec::new(),
                kind: NoteKind::Footnote,
                id: 3,
                number: 2,
                text: "Second footnote.\nIts second paragraph.".to_string(),
            },
            Note {
                runs: Vec::new(),
                kind: NoteKind::Endnote,
                id: 1,
                number: 1,
                text: "An endnote.".to_string(),
            },
        ],
        citations: Vec::new(),
        extra: Default::default(),
    }
}

#[test]
fn with_notes_appends_note_sections() {
    let doc = with_notes(noted_document());
    let tail: Vec<String> = doc.elements[1..]
        .iter()
        .map(|e| match e {
            DocumentElement::Heading { level, text, .. } => format!("h{level} {text}"),
            DocumentElement::Paragraph { runs } => runs.iter().map(|r| r.text.as_str()).collect(),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        tail,
        vec![
            "h1 Footnotes",
            "¹ First footnote.",
            "² Second footnote.",
            "Its second paragraph.",
            "h1 Endnotes",
            "¹ An endnote.",
        ]
    );

    let text = format_as_text(&doc);
    assert!(text.contains("Claim¹ and another², see¹."));
    assert!(text.contains("Footnotes\n========="));
    assert!(text.contains("² Second footnote."));
}

#[test]
fn markdown_writes_note_references_and_definitions() {
    let markdown = format_as_markdown(&noted_document());
    assert!(
        markdown.contains("Claim[^1] and another[^2], see[^e1]."),
        "{markdown}"
    );
    assert!(
        markdown.ends_with(
            "[^1]: First footnote.\n\
             [^2]: Second footnote.\n\
             \n    Its second paragraph.\n\
             [^e1]: An endnote.\n"
        ),
        "{markdown}"
    );
}

#[test]
fn json_keeps_meta_comments_and_notes() {
    let doc = tracked_changes_docx().load();
    let json = serde_json::to_string(&doc).unwrap();
    assert!(json.contains("\"Delete\""));
    assert!(json.contains("\"author\":\"Bob\""));
    let json = serde_json::to_string(&noted_document()).unwrap();
    assert!(json.contains("\"notes\""));
    assert!(json.contains("\"Endnote\""));
}

#[test]
fn footnote_references_become_numbered_notes() {
    let docx = Docx::new()
        .add_paragraph(
            Paragraph::new()
                .add_run(Run::new().add_text("This claim needs a source"))
                .add_run(
                    Run::new().add_footnote_reference(
                        Footnote::new()
                            .add_content(Paragraph::new().add_run(Run::new().add_text("Source."))),
                    ),
                )
                .add_run(Run::new().add_text(" and more.")),
        )
        .add_paragraph(
            Paragraph::new()
                .add_run(Run::new().add_text("Again"))
                .add_run(
                    Run::new().add_footnote_reference(
                        Footnote::new()
                            .add_content(Paragraph::new().add_run(Run::new().add_text("Other."))),
                    ),
                ),
        );
    let doc = TempDocx::new("footnotes", docx).load();

    assert_eq!(doc.notes.len(), 2);
    assert_eq!(doc.notes[0].kind, NoteKind::Footnote);
    assert_eq!(doc.notes[0].number, 1);
    assert_eq!(doc.notes[0].text, "Source.");
    assert_eq!(doc.notes[1].number, 2);
    assert_eq!(find_run(&doc, "¹").meta.note, Some(0));
    assert_eq!(find_run(&doc, "²").meta.note, Some(1));

    let text = format_as_text(&with_notes(view(&doc, ViewMode::Final)));
    assert!(text.contains("source¹ and more."));
    assert!(text.contains("¹ Source."));
    assert!(text.contains("² Other."));
}

#[test]
fn zotero_citation_field_becomes_a_citation() {
    let instr = r#" ADDIN ZOTERO_ITEM CSL_CITATION {"citationID":"a1","properties":{"formattedCitation":"(Smith, 2020)","plainCitation":"(Smith, 2020)"},"citationItems":[{"id":1,"uris":["http://zotero.org/users/1/items/ABCD"],"itemData":{"id":1,"type":"article-journal","title":"A title","container-title":"A Journal","author":[{"family":"Smith","given":"Jane"}],"issued":{"date-parts":[[2020]]}}}],"schema":"x"} "#;
    let docx = Docx::new().add_paragraph(
        Paragraph::new()
            .add_run(Run::new().add_text("As shown "))
            .add_run(Run::new().add_field_char(FieldCharType::Begin, false))
            .add_run(Run::new().add_instr_text(InstrText::Unsupported(instr.to_string())))
            .add_run(Run::new().add_field_char(FieldCharType::Separate, false))
            .add_run(Run::new().add_text("(Smith, 2020)"))
            .add_run(Run::new().add_field_char(FieldCharType::End, false))
            .add_run(Run::new().add_text(".")),
    );
    let doc = TempDocx::new("zotero", docx).load();

    assert_eq!(paragraph_texts(&doc), vec!["As shown (Smith, 2020)."]);
    assert_eq!(doc.citations.len(), 1);
    let citation = &doc.citations[0];
    assert_eq!(citation.source, CitationSource::Zotero);
    assert!(!citation.bibliography);
    assert_eq!(citation.text, "(Smith, 2020)");
    assert_eq!(citation.items[0].authors, vec!["Smith, Jane".to_string()]);
    assert_eq!(citation.items[0].year.as_deref(), Some("2020"));
    assert_eq!(
        citation.items[0].zotero_uri.as_deref(),
        Some("http://zotero.org/users/1/items/ABCD")
    );
    assert_eq!(find_run(&doc, "(Smith, 2020)").meta.citation, Some(0));
    assert_eq!(find_run(&doc, "As shown ").meta.citation, None);
}

#[test]
fn hyperlink_field_links_its_result() {
    let docx = Docx::new().add_paragraph(
        Paragraph::new()
            .add_run(Run::new().add_text("Go "))
            .add_run(Run::new().add_field_char(FieldCharType::Begin, false))
            .add_run(Run::new().add_instr_text(InstrText::Unsupported(
                r#" HYPERLINK "https://example.org/x" "#.to_string(),
            )))
            .add_run(Run::new().add_field_char(FieldCharType::Separate, false))
            .add_run(Run::new().add_text("there"))
            .add_run(Run::new().add_field_char(FieldCharType::End, false)),
    );
    let doc = TempDocx::new("hyperlink-field", docx).load();
    assert_eq!(paragraph_texts(&doc), vec!["Go there"]);
    assert_eq!(
        find_run(&doc, "there").meta.link.as_deref(),
        Some("https://example.org/x")
    );
    let markdown = format_as_markdown(&view(&doc, ViewMode::Final));
    assert!(markdown.contains("Go [there](https://example.org/x)"));
}

#[test]
fn words_own_lists_are_lists() {
    use docx_rs::{
        AbstractNumbering, IndentLevel, Level, LevelJc, LevelText, NumberFormat, Numbering,
        NumberingId, Start,
    };
    let level = |at, format: &str, text: &str| {
        let (format, text) = (NumberFormat::new(format), LevelText::new(text));
        Level::new(at, Start::new(1), format, text, LevelJc::new("left"))
    };
    let item = |text: &str, list, level| {
        Paragraph::new()
            .add_run(Run::new().add_text(text))
            .numbering(NumberingId::new(list), IndentLevel::new(level))
    };
    let docx = Docx::new()
        .add_abstract_numbering(
            AbstractNumbering::new(1)
                .add_level(level(0, "bullet", "•"))
                .add_level(level(1, "bullet", "◦")),
        )
        .add_abstract_numbering(AbstractNumbering::new(2).add_level(level(0, "decimal", "%1.")))
        .add_numbering(Numbering::new(1, 1))
        .add_numbering(Numbering::new(2, 2))
        .add_paragraph(item("Seeds", 1, 0))
        .add_paragraph(item("Peas", 1, 1))
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text("Then, in order:")))
        .add_paragraph(item("Dig", 2, 0))
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text("and later")))
        .add_paragraph(item("Sow", 2, 0));
    let doc = TempDocx::new("lists", docx).load();

    let shown = |item: &wodu::document::ListItem| {
        let marker = item.marker.as_deref().unwrap_or("-");
        let text = FormattedRun::final_text(&item.runs);
        format!("{}{marker} {text}", "  ".repeat(item.level as usize))
    };
    let lists = doc.elements.iter().filter_map(|e| match e {
        DocumentElement::List { items, .. } => Some(items.iter().map(shown).collect()),
        _ => None,
    });
    let lists: Vec<Vec<String>> = lists.collect();
    assert_eq!(
        lists,
        [
            vec!["- Seeds", "  - Peas"],
            vec!["1. Dig"],
            // The count goes on after other text.
            vec!["2. Sow"],
        ]
    );
    assert!(format_as_markdown(&doc).contains("- Seeds\n  - Peas\n"));
}

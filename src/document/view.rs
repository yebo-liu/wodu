//! Views of a document's tracked changes, and its notes as sections.

use super::models::{
    Document, DocumentElement, FormattedRun, ListItem, Note, NoteKind, Revision, RevisionKind,
    TextFormatting,
};
use super::parsing::runs::superscript;

/// Which side of the tracked changes to read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ViewMode {
    /// Insertions and deletions, both kept.
    Markup,
    /// Insertions kept, deletions dropped.
    #[default]
    Final,
    /// Deletions kept, insertions dropped.
    Original,
}

/// The document as `mode` reads it. Paragraphs that hold text only on the
/// dropped side disappear.
///
/// `Final` drops deleted runs, `Original` drops inserted runs (deleted runs
/// stay as they are, meta included), `Markup` keeps both. A paragraph or list
/// item that had text but has none left is dropped, and so is a list left
/// without items. Headings, tables and the other elements hold final text
/// only and are left alone.
pub fn view(doc: &Document, mode: ViewMode) -> Document {
    let dropped = match mode {
        ViewMode::Markup => return doc.clone(),
        ViewMode::Final => RevisionKind::Delete,
        ViewMode::Original => RevisionKind::Insert,
    };

    let elements = doc
        .elements
        .iter()
        .filter_map(|element| match element {
            DocumentElement::Paragraph { runs } => {
                keep_runs(runs, dropped).map(|runs| DocumentElement::Paragraph { runs })
            }
            DocumentElement::List { items, ordered } => {
                let kept: Vec<ListItem> = items
                    .iter()
                    .filter_map(|item| {
                        keep_runs(&item.runs, dropped).map(|runs| ListItem {
                            runs,
                            level: item.level,
                            marker: item.marker.clone(),
                        })
                    })
                    .collect();
                if kept.is_empty() && !items.is_empty() {
                    None
                } else {
                    Some(DocumentElement::List {
                        items: kept,
                        ordered: *ordered,
                    })
                }
            }
            other => Some(other.clone()),
        })
        .collect();

    Document {
        title: doc.title.clone(),
        metadata: doc.metadata.clone(),
        elements,
        image_options: doc.image_options.clone(),
        comments: doc.comments.clone(),
        notes: doc.notes.clone(),
        citations: doc.citations.clone(),
        extra: Default::default(),
    }
}

/// Like [`view`], but every element and list item stays, emptied when it
/// has nothing left, so element and block indices are the same in every
/// mode (the viewer keeps its cursor, marks and folds across a switch). The
/// layout draws nothing for an empty paragraph or list item.
pub fn view_in_place(doc: &Document, mode: ViewMode) -> Document {
    let dropped = match mode {
        ViewMode::Markup => return doc.clone(),
        ViewMode::Final => RevisionKind::Delete,
        ViewMode::Original => RevisionKind::Insert,
    };
    let mut out = doc.clone();
    for element in &mut out.elements {
        match element {
            DocumentElement::Paragraph { runs } => {
                *runs = keep_runs(runs, dropped).unwrap_or_default();
            }
            DocumentElement::List { items, .. } => {
                for item in items {
                    item.runs = keep_runs(&item.runs, dropped).unwrap_or_default();
                }
            }
            _ => {}
        }
    }
    out
}

/// The runs not changed by a `dropped` revision; `None` when the runs had
/// text and none is left.
fn keep_runs(runs: &[FormattedRun], dropped: RevisionKind) -> Option<Vec<FormattedRun>> {
    let kept: Vec<FormattedRun> = runs
        .iter()
        .filter(|run| !matches!(&run.meta.change, Some(Revision { kind, .. }) if *kind == dropped))
        .cloned()
        .collect();
    let had_text = runs.iter().any(|run| !run.text.trim().is_empty());
    let has_text = kept.iter().any(|run| !run.text.trim().is_empty());
    if had_text && !has_text {
        None
    } else {
        Some(kept)
    }
}

/// Append "Footnotes" and "Endnotes" sections holding the notes.
///
/// Each section is a level-1 heading followed by one paragraph per note
/// paragraph, in number order; a note's first paragraph starts with its
/// number in superscript digits. Footnotes come first. A document without
/// notes is returned unchanged.
pub fn with_notes(doc: Document) -> Document {
    let mut doc = doc;
    let mut sections = Vec::new();
    for (kind, title) in [
        (NoteKind::Footnote, "Footnotes"),
        (NoteKind::Endnote, "Endnotes"),
    ] {
        let mut notes: Vec<&Note> = doc.notes.iter().filter(|n| n.kind == kind).collect();
        if notes.is_empty() {
            continue;
        }
        notes.sort_by_key(|n| n.number);
        sections.push(DocumentElement::Heading {
            level: 1,
            text: title.to_string(),
            number: None,
            comments: Vec::new(),
            page_break: false,
        });
        for note in notes {
            sections.extend(note_paragraphs(note));
        }
    }
    doc.elements.extend(sections);
    doc
}

/// A note's paragraphs: the first starts with the note's number.
fn note_paragraphs(note: &Note) -> Vec<DocumentElement> {
    let mut lines = note.text.split('\n');
    let first = lines.next().unwrap_or("").trim();
    let number = superscript(note.number);
    let mut first_runs = vec![plain_run(if first.is_empty() {
        number
    } else {
        format!("{number} ")
    })];
    if !first.is_empty() {
        first_runs.push(plain_run(first.to_string()));
    }

    if let Some((first, rest)) = note.runs.split_first() {
        first_runs.truncate(1);
        first_runs[0].text = format!("{} ", superscript(note.number));
        first_runs.extend(first.iter().cloned());
        let rest = rest.iter().cloned();
        return std::iter::once(first_runs)
            .chain(rest)
            .map(|runs| DocumentElement::Paragraph { runs })
            .collect();
    }
    let mut paragraphs = vec![DocumentElement::Paragraph { runs: first_runs }];
    paragraphs.extend(
        lines
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| DocumentElement::Paragraph {
                runs: vec![plain_run(line.to_string())],
            }),
    );
    paragraphs
}

fn plain_run(text: String) -> FormattedRun {
    FormattedRun {
        text,
        formatting: TextFormatting::default(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::models::{DocumentMetadata, ImageOptions, RunMeta};

    fn doc(elements: Vec<DocumentElement>, notes: Vec<Note>) -> Document {
        Document {
            title: "t".to_string(),
            metadata: DocumentMetadata {
                file_path: "t.docx".to_string(),
                file_size: 0,
                word_count: 0,
                page_count: 0,
                created: None,
                modified: None,
                author: None,
            },
            elements,
            image_options: ImageOptions::default(),
            comments: Vec::new(),
            notes,
            citations: Vec::new(),
            extra: Default::default(),
        }
    }

    fn run(text: &str) -> FormattedRun {
        plain_run(text.to_string())
    }

    fn changed(text: &str, kind: RevisionKind) -> FormattedRun {
        FormattedRun {
            meta: RunMeta {
                change: Some(Revision {
                    kind,
                    author: "Ann".to_string(),
                    date: "2024-01-01T00:00:00Z".to_string(),
                }),
                ..Default::default()
            },
            ..run(text)
        }
    }

    fn texts(doc: &Document) -> Vec<String> {
        doc.elements
            .iter()
            .map(|e| match e {
                DocumentElement::Paragraph { runs } => {
                    runs.iter().map(|r| r.text.as_str()).collect()
                }
                DocumentElement::Heading { text, .. } => format!("# {text}"),
                DocumentElement::List { items, .. } => items
                    .iter()
                    .map(|i| i.runs.iter().map(|r| r.text.as_str()).collect::<String>())
                    .collect::<Vec<_>>()
                    .join("|"),
                _ => String::new(),
            })
            .collect()
    }

    fn tracked() -> Document {
        doc(
            vec![
                DocumentElement::Heading {
                    level: 1,
                    text: "Title".to_string(),
                    number: None,
                    comments: Vec::new(),
                    page_break: false,
                },
                DocumentElement::Paragraph {
                    runs: vec![
                        run("Kept "),
                        changed("added ", RevisionKind::Insert),
                        changed("removed", RevisionKind::Delete),
                    ],
                },
                DocumentElement::Paragraph {
                    runs: vec![changed("All gone", RevisionKind::Delete)],
                },
                DocumentElement::Paragraph {
                    runs: vec![changed("All new", RevisionKind::Insert)],
                },
                DocumentElement::List {
                    items: vec![
                        ListItem {
                            runs: vec![changed("deleted item", RevisionKind::Delete)],
                            level: 0,
                            ..Default::default()
                        },
                        ListItem {
                            runs: vec![run("item")],
                            level: 0,
                            marker: Some("4.".to_string()),
                        },
                    ],
                    ordered: false,
                },
                DocumentElement::List {
                    items: vec![ListItem {
                        runs: vec![changed("only deleted", RevisionKind::Delete)],
                        level: 0,
                        ..Default::default()
                    }],
                    ordered: true,
                },
            ],
            Vec::new(),
        )
    }

    #[test]
    fn final_view_drops_deletions_and_emptied_paragraphs() {
        let final_view = view(&tracked(), ViewMode::Final);
        assert_eq!(
            texts(&final_view),
            vec!["# Title", "Kept added ", "All new", "item"]
        );
        let Some(DocumentElement::List { items, .. }) = final_view.elements.last() else {
            panic!("list expected");
        };
        assert_eq!(items[0].marker.as_deref(), Some("4."));
    }

    #[test]
    fn original_view_drops_insertions_and_keeps_deleted_runs_with_meta() {
        let original = view(&tracked(), ViewMode::Original);
        assert_eq!(
            texts(&original),
            vec![
                "# Title",
                "Kept removed",
                "All gone",
                "deleted item|item",
                "only deleted"
            ]
        );
        let DocumentElement::Paragraph { runs } = &original.elements[1] else {
            panic!("paragraph expected");
        };
        assert!(runs[1].is_deleted());
        assert_eq!(runs[1].meta.change.as_ref().unwrap().author, "Ann");
    }

    #[test]
    fn in_place_views_keep_every_element() {
        let d = tracked();
        for mode in [ViewMode::Final, ViewMode::Original, ViewMode::Markup] {
            let v = view_in_place(&d, mode);
            assert_eq!(v.elements.len(), d.elements.len(), "{mode:?}");
        }
        let f = view_in_place(&d, ViewMode::Final);
        let dropped = view(&d, ViewMode::Final);
        // An emptied list item leaves an empty piece in the joined item texts.
        let nonempty: Vec<String> = texts(&f)
            .into_iter()
            .map(|t| t.trim_start_matches('|').to_string())
            .filter(|t| !t.is_empty())
            .collect();
        assert_eq!(nonempty, texts(&dropped));
    }

    #[test]
    fn markup_view_keeps_everything() {
        let markup = view(&tracked(), ViewMode::Markup);
        assert_eq!(texts(&markup), texts(&tracked()));
    }

    #[test]
    fn views_keep_blank_paragraphs_that_were_blank() {
        let d = doc(
            vec![DocumentElement::Paragraph {
                runs: vec![run(" ")],
            }],
            Vec::new(),
        );
        assert_eq!(view(&d, ViewMode::Final).elements.len(), 1);
    }

    #[test]
    fn with_notes_appends_footnotes_then_endnotes_in_number_order() {
        let notes = vec![
            Note {
                runs: Vec::new(),
                kind: NoteKind::Endnote,
                id: 4,
                number: 1,
                text: "An endnote.".to_string(),
            },
            Note {
                runs: Vec::new(),
                kind: NoteKind::Footnote,
                id: 9,
                number: 2,
                text: "Second footnote,\nwith a second paragraph.".to_string(),
            },
            Note {
                runs: Vec::new(),
                kind: NoteKind::Footnote,
                id: 3,
                number: 1,
                text: "First footnote.".to_string(),
            },
            Note {
                runs: Vec::new(),
                kind: NoteKind::Endnote,
                id: 5,
                number: 12,
                text: String::new(),
            },
        ];
        let d = with_notes(doc(vec![DocumentElement::PageBreak], notes));
        assert_eq!(
            texts(&d),
            vec![
                "",
                "# Footnotes",
                "¹ First footnote.",
                "² Second footnote,",
                "with a second paragraph.",
                "# Endnotes",
                "¹ An endnote.",
                "¹²",
            ]
        );
        assert!(matches!(
            d.elements[1],
            DocumentElement::Heading {
                level: 1,
                number: None,
                ..
            }
        ));
        let DocumentElement::Paragraph { runs } = &d.elements[2] else {
            panic!("paragraph expected");
        };
        assert_eq!(runs[0].text, "¹ ");
        assert_eq!(runs[1].text, "First footnote.");
    }

    #[test]
    fn with_notes_leaves_a_document_without_notes_alone() {
        let d = with_notes(doc(vec![DocumentElement::PageBreak], Vec::new()));
        assert_eq!(d.elements.len(), 1);
    }
}

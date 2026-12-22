//! Walking a paragraph's runs: insertions, deletions, hyperlinks, comments,
//! content controls, fields and note references.
//!
//! One [`RunWalker`] reads every paragraph of a document in order. What it
//! follows across paragraphs (open fields, open comment ranges, the
//! citations and notes found so far) lives in the walker, so a field or a
//! comment that spans paragraphs comes out right.

use std::collections::{BTreeSet, HashMap};

use super::super::models::{
    Citation, FormattedRun, Note, NoteKind, Revision, RevisionKind, RunMeta, TextFormatting,
};
use super::fields::FieldStack;
use super::formatting::{extract_paragraph_text, extract_run_formatting, symbol_font};
use super::prep::{split_markers, Marker, Prepared, Segment};
use super::symbols;

/// A paragraph as the walker reads it.
#[derive(Debug, Default)]
pub(crate) struct WalkedParagraph {
    /// The paragraph's runs, deleted ones included (marked
    /// `RevisionKind::Delete`). Pieces of one Word run with equal meta are
    /// merged; separate Word runs stay separate.
    pub runs: Vec<FormattedRun>,
    /// Text boxes anchored in the paragraph, one group of lines per shape.
    pub text_boxes: Vec<Vec<String>>,
    /// Display equations in the paragraph (`m:oMathPara`), in order; inline
    /// ones are in `runs` as `$latex$`.
    pub display_math: Vec<super::prep::Math>,
}

/// Tracked change and link that apply to the runs being visited.
#[derive(Debug, Clone, Default)]
struct Context {
    change: Option<Revision>,
    link: Option<String>,
}

impl Context {
    fn with_change(&self, kind: RevisionKind, author: &str, date: &str) -> Context {
        Context {
            change: Some(Revision {
                kind,
                author: author.to_string(),
                date: date.to_string(),
            }),
            link: self.link.clone(),
        }
    }

    fn is_deleted(&self) -> bool {
        matches!(
            &self.change,
            Some(Revision {
                kind: RevisionKind::Delete,
                ..
            })
        )
    }
}

/// Reads paragraphs into runs carrying [`RunMeta`].
pub(crate) struct RunWalker<'a> {
    prepared: &'a Prepared,
    /// Relationship id → hyperlink target.
    links: HashMap<String, String>,
    /// Word comment id → index in `Document::comments`.
    comment_index: HashMap<usize, usize>,
    fields: FieldStack,
    open_comments: BTreeSet<usize>,
    citations: Vec<Citation>,
    notes: Vec<Note>,
    /// Word note id → index in `notes`, per kind.
    footnote_index: HashMap<i64, usize>,
    endnote_index: HashMap<i64, usize>,
    /// Display equations met in the paragraph being walked.
    display_math: Vec<super::prep::Math>,
}

impl<'a> RunWalker<'a> {
    /// `hyperlinks` is `docx_rs::Docx::hyperlinks` (relationship id, target,
    /// mode); `comment_index` maps Word comment ids to indices in
    /// `Document::comments`.
    pub(crate) fn new(
        prepared: &'a Prepared,
        hyperlinks: &[(String, String, String)],
        comment_index: HashMap<usize, usize>,
    ) -> Self {
        let links = hyperlinks
            .iter()
            .map(|(rid, target, _mode)| (rid.clone(), target.clone()))
            .collect();
        Self {
            prepared,
            links,
            comment_index,
            fields: FieldStack::new(),
            open_comments: BTreeSet::new(),
            citations: Vec::new(),
            notes: Vec::new(),
            footnote_index: HashMap::new(),
            endnote_index: HashMap::new(),
            display_math: Vec::new(),
        }
    }

    /// Walk one paragraph.
    pub(crate) fn paragraph(&mut self, para: &docx_rs::Paragraph) -> WalkedParagraph {
        let mut out = WalkedParagraph::default();
        self.children(&para.children, &Context::default(), &mut out);
        self.end_paragraph();
        out.display_math = std::mem::take(&mut self.display_math);
        out
    }

    /// A comment range starting outside any paragraph (in the body).
    pub(crate) fn comment_start(&mut self, word_id: usize) {
        if let Some(&index) = self.comment_index.get(&word_id) {
            self.open_comments.insert(index);
        }
    }

    /// A comment range ending outside any paragraph.
    pub(crate) fn comment_end(&mut self, word_id: usize) {
        if let Some(&index) = self.comment_index.get(&word_id) {
            self.open_comments.remove(&index);
        }
    }

    /// The notes and citations found, for `Document::notes` and
    /// `Document::citations`.
    pub(crate) fn finish(self) -> (Vec<Note>, Vec<Citation>) {
        (self.notes, self.citations)
    }

    /// A paragraph ending inside a citation's result (a bibliography spans
    /// many) separates the result's text with a newline. Nothing is added to
    /// a result with no text yet, so an empty result still takes the field's
    /// display text when it ends.
    fn end_paragraph(&mut self) {
        if self.fields.in_instruction() {
            return;
        }
        let Some(index) = self.fields.citation() else {
            return;
        };
        let separates = self
            .citations
            .get(index)
            .is_some_and(|c| !c.text.is_empty() && !c.text.ends_with('\n'));
        if separates {
            self.fields.result_text("\n", false, &mut self.citations);
        }
    }

    fn children(
        &mut self,
        children: &[docx_rs::ParagraphChild],
        ctx: &Context,
        out: &mut WalkedParagraph,
    ) {
        use docx_rs::ParagraphChild;
        for child in children {
            match child {
                ParagraphChild::Run(run) => self.run(run, ctx, out),
                ParagraphChild::Insert(insert) => self.insert(insert, ctx, out),
                ParagraphChild::Delete(delete) => self.delete(delete, ctx, out),
                ParagraphChild::Hyperlink(link) => self.hyperlink(link, ctx, out),
                ParagraphChild::CommentStart(start) => self.comment_start(start.id),
                ParagraphChild::CommentEnd(end) => self.close_comment(end),
                ParagraphChild::StructuredDataTag(sdt) => self.content_control(sdt, ctx, out),
                ParagraphChild::BookmarkStart(_)
                | ParagraphChild::BookmarkEnd(_)
                // Insertions and deletions by now (see `prep`).
                | ParagraphChild::MoveFrom(_)
                | ParagraphChild::MoveTo(_)
                | ParagraphChild::PageNum(_)
                | ParagraphChild::NumPages(_) => {}
            }
        }
    }

    fn insert(&mut self, insert: &docx_rs::Insert, ctx: &Context, out: &mut WalkedParagraph) {
        let ctx = ctx.with_change(RevisionKind::Insert, &insert.author, &insert.date);
        for child in &insert.children {
            match child {
                docx_rs::InsertChild::Run(run) => self.run(run, &ctx, out),
                // Text inserted and then deleted again is a deletion.
                docx_rs::InsertChild::Delete(delete) => self.delete(delete, &ctx, out),
                docx_rs::InsertChild::CommentStart(start) => self.comment_start(start.id),
                docx_rs::InsertChild::CommentEnd(end) => self.close_comment(end),
            }
        }
    }

    fn delete(&mut self, delete: &docx_rs::Delete, ctx: &Context, out: &mut WalkedParagraph) {
        let ctx = ctx.with_change(RevisionKind::Delete, &delete.author, &delete.date);
        for child in &delete.children {
            match child {
                docx_rs::DeleteChild::Run(run) => self.run(run, &ctx, out),
                docx_rs::DeleteChild::CommentStart(start) => self.comment_start(start.id),
                docx_rs::DeleteChild::CommentEnd(end) => self.close_comment(end),
            }
        }
    }

    fn hyperlink(&mut self, link: &docx_rs::Hyperlink, ctx: &Context, out: &mut WalkedParagraph) {
        let target = match &link.link {
            docx_rs::HyperlinkData::External { rid, .. } => self.links.get(rid).cloned(),
            docx_rs::HyperlinkData::Anchor { anchor } if !anchor.is_empty() => {
                Some(format!("#{anchor}"))
            }
            docx_rs::HyperlinkData::Anchor { .. } => None,
        };
        let ctx = Context {
            change: ctx.change.clone(),
            link: target.or_else(|| ctx.link.clone()),
        };
        self.children(&link.children, &ctx, out);
    }

    fn content_control(
        &mut self,
        sdt: &docx_rs::StructuredDataTag,
        ctx: &Context,
        out: &mut WalkedParagraph,
    ) {
        use docx_rs::StructuredDataTagChild;
        for child in &sdt.children {
            match child {
                StructuredDataTagChild::Run(run) => self.run(run, ctx, out),
                StructuredDataTagChild::Paragraph(para) => self.children(&para.children, ctx, out),
                StructuredDataTagChild::StructuredDataTag(inner) => {
                    self.content_control(inner, ctx, out)
                }
                StructuredDataTagChild::CommentStart(start) => self.comment_start(start.id),
                StructuredDataTagChild::CommentEnd(end) => self.close_comment(end),
                StructuredDataTagChild::Table(_)
                | StructuredDataTagChild::BookmarkStart(_)
                | StructuredDataTagChild::BookmarkEnd(_) => {}
            }
        }
    }

    fn close_comment(&mut self, end: &docx_rs::CommentRangeEnd) {
        if let Some(id) = comment_end_id(end) {
            self.comment_end(id);
        }
    }

    fn run(&mut self, run: &docx_rs::Run, ctx: &Context, out: &mut WalkedParagraph) {
        use docx_rs::RunChild;
        let formatting = extract_run_formatting(run);
        let font = symbol_font(run).unwrap_or_default();
        let mut pieces = Vec::new();
        for child in &run.children {
            match child {
                RunChild::Text(text) => {
                    let text = symbols::text_in(&font, &text.text);
                    self.text(&text, &formatting, ctx, &mut pieces)
                }
                RunChild::Sym(sym) => {
                    let symbol = symbols::symbol(&sym.font, &sym.char).to_string();
                    self.text(&symbol, &formatting, ctx, &mut pieces)
                }
                RunChild::DeleteText(text) => {
                    if let Some(text) = delete_text(text) {
                        let text = symbols::text_in(&font, &text);
                        self.text(&text, &formatting, ctx, &mut pieces);
                    }
                }
                RunChild::Tab(_) | RunChild::PTab(_) => {
                    self.text(" ", &formatting, ctx, &mut pieces)
                }
                RunChild::Break(_) => self.text("\n", &formatting, ctx, &mut pieces),
                // Text boxes hold final text only: a deleted one is left out
                RunChild::Drawing(drawing) if !ctx.is_deleted() => {
                    push_text_box(drawing, &mut out.text_boxes);
                }
                RunChild::FieldChar(field_char) => match field_char.field_char_type {
                    docx_rs::FieldCharType::Begin => self.fields.begin(),
                    docx_rs::FieldCharType::Separate => self
                        .fields
                        .separate(&self.prepared.field_data, &mut self.citations),
                    docx_rs::FieldCharType::End => self
                        .fields
                        .end(&self.prepared.field_data, &mut self.citations),
                    docx_rs::FieldCharType::Unsupported => {}
                },
                RunChild::InstrTextString(instr) => self.fields.instr(instr),
                RunChild::InstrText(instr) => {
                    // Only documents built in memory carry these; the reader
                    // gives `InstrTextString`.
                    if let docx_rs::InstrText::Unsupported(instr) = instr.as_ref() {
                        self.fields.instr(instr);
                    }
                }
                RunChild::CommentStart(start) => self.comment_start(start.id),
                RunChild::CommentEnd(end) => self.close_comment(end),
                _ => {}
            }
        }
        out.runs.extend(FormattedRun::consolidate_runs(pieces));
    }

    /// Run text: plain pieces become runs (unless they are a field's
    /// instruction), note markers become note references.
    fn text(
        &mut self,
        text: &str,
        formatting: &TextFormatting,
        ctx: &Context,
        pieces: &mut Vec<FormattedRun>,
    ) {
        for segment in split_markers(text) {
            if self.fields.in_instruction() {
                continue;
            }
            match segment {
                Segment::Text(text) => {
                    self.fields
                        .result_text(text, ctx.is_deleted(), &mut self.citations);
                    pieces.push(FormattedRun {
                        text: text.to_string(),
                        formatting: formatting.clone(),
                        meta: self.meta(ctx),
                    });
                }
                Segment::Marker(Marker::Footnote(id)) => {
                    pieces.push(self.note_reference(NoteKind::Footnote, id, formatting, ctx));
                }
                Segment::Marker(Marker::Endnote(id)) => {
                    pieces.push(self.note_reference(NoteKind::Endnote, id, formatting, ctx));
                }
                Segment::Marker(Marker::Page) => {
                    if !ctx.is_deleted() {
                        let meta = RunMeta {
                            page_break: true,
                            ..self.meta(ctx)
                        };
                        pieces.push(FormattedRun {
                            text: String::new(),
                            formatting: formatting.clone(),
                            meta,
                        });
                    }
                }
                Segment::Marker(Marker::Math(n)) => {
                    let Some(math) = self.prepared.math.get(n) else {
                        continue;
                    };
                    // A display equation stands apart, unless it was deleted:
                    // then it is struck text that the final view drops.
                    if math.display && !ctx.is_deleted() {
                        self.display_math.push(math.clone());
                        continue;
                    }
                    pieces.push(FormattedRun {
                        text: format!("${}$", math.latex),
                        formatting: TextFormatting {
                            math: true,
                            ..formatting.clone()
                        },
                        meta: self.meta(ctx),
                    });
                }
                // Payload markers belong in instruction text, not in run text.
                Segment::Marker(Marker::FieldData(_)) => {}
            }
        }
    }

    fn meta(&self, ctx: &Context) -> RunMeta {
        RunMeta {
            change: ctx.change.clone(),
            comments: self.open_comments.iter().copied().collect(),
            link: ctx.link.clone().or_else(|| self.fields.link()),
            citation: self.fields.citation(),
            note: None,
            page_break: false,
        }
    }

    /// The run showing a note's number; the note is numbered (per kind, in
    /// order of first reference) when first met.
    fn note_reference(
        &mut self,
        kind: NoteKind,
        id: i64,
        formatting: &TextFormatting,
        ctx: &Context,
    ) -> FormattedRun {
        let (index_map, bodies) = match kind {
            NoteKind::Footnote => (&mut self.footnote_index, &self.prepared.footnotes),
            NoteKind::Endnote => (&mut self.endnote_index, &self.prepared.endnotes),
        };
        let index = match index_map.get(&id) {
            Some(&index) => index,
            None => {
                let index = self.notes.len();
                self.notes.push(Note {
                    runs: Vec::new(),
                    kind,
                    id,
                    number: index_map.len() + 1,
                    text: bodies.get(&id).cloned().unwrap_or_default(),
                });
                index_map.insert(id, index);
                index
            }
        };
        let mut meta = self.meta(ctx);
        meta.note = Some(index);
        FormattedRun {
            text: superscript(self.notes[index].number),
            formatting: formatting.clone(),
            meta,
        }
    }
}

/// `n` in superscript digits, e.g. 12 → "¹²".
pub(crate) fn superscript(n: usize) -> String {
    const DIGITS: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    n.to_string()
        .chars()
        .map(|c| DIGITS[c.to_digit(10).unwrap_or(0) as usize])
        .collect()
}

/// A text box shape's paragraphs, as one group of lines.
fn push_text_box(drawing: &docx_rs::Drawing, text_boxes: &mut Vec<Vec<String>>) {
    if let Some(docx_rs::DrawingData::TextBox(text_box)) = &drawing.data {
        let mut group = Vec::new();
        for child in &text_box.children {
            match child {
                docx_rs::TextBoxContentChild::Paragraph(para) => {
                    group.push(extract_paragraph_text(para))
                }
                docx_rs::TextBoxContentChild::Table(table) => push_table_text(table, &mut group),
            }
        }
        group.retain(|text| !text.is_empty());
        if !group.is_empty() {
            text_boxes.push(group);
        }
    }
}

/// A table's text, a line for each row.
fn push_table_text(table: &docx_rs::Table, lines: &mut Vec<String>) {
    for docx_rs::TableChild::TableRow(row) in &table.rows {
        let mut cells = Vec::new();
        for docx_rs::TableRowChild::TableCell(cell) in &row.cells {
            let mut inside = Vec::new();
            for content in &cell.children {
                match content {
                    docx_rs::TableCellContent::Paragraph(para) => {
                        inside.push(extract_paragraph_text(para))
                    }
                    docx_rs::TableCellContent::Table(table) => push_table_text(table, &mut inside),
                    _ => {}
                }
            }
            inside.retain(|text| !text.is_empty());
            cells.push(inside.join(" "));
        }
        cells.retain(|text| !text.is_empty());
        lines.push(cells.join(" | "));
    }
}

/// docx-rs keeps `DeleteText`'s text private; its serde form exposes it.
fn delete_text(text: &docx_rs::DeleteText) -> Option<String> {
    let value = serde_json::to_value(text).ok()?;
    value.get("text")?.as_str().map(str::to_string)
}

/// docx-rs keeps `CommentRangeEnd`'s id private; its serde form exposes it.
pub(crate) fn comment_end_id(end: &docx_rs::CommentRangeEnd) -> Option<usize> {
    let value = serde_json::to_value(end).ok()?;
    value.get("id")?.as_u64().map(|id| id as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use docx_rs::{
        Comment, Delete, DeleteText, Hyperlink, HyperlinkType, Insert, Paragraph, Run,
        StructuredDataTag,
    };

    fn walk(para: &Paragraph) -> WalkedParagraph {
        let prepared = Prepared::default();
        let mut walker = RunWalker::new(&prepared, &[], HashMap::new());
        walker.paragraph(para)
    }

    #[test]
    fn superscript_maps_every_digit() {
        assert_eq!(superscript(1), "¹");
        assert_eq!(superscript(1234567890), "¹²³⁴⁵⁶⁷⁸⁹⁰");
    }

    #[test]
    fn delete_text_reads_the_private_text() {
        assert_eq!(
            delete_text(&DeleteText::new("gone")).as_deref(),
            Some("gone")
        );
    }

    #[test]
    fn comment_end_id_reads_the_private_id() {
        assert_eq!(comment_end_id(&docx_rs::CommentRangeEnd::new(7)), Some(7));
    }

    #[test]
    fn plain_run_keeps_text_tab_and_break_in_one_run() {
        let para = Paragraph::new().add_run(
            Run::new()
                .add_text("a")
                .add_tab()
                .add_text("b")
                .add_break(docx_rs::BreakType::TextWrapping)
                .add_text("c")
                .bold(),
        );
        let walked = walk(&para);
        assert_eq!(walked.runs.len(), 1);
        assert_eq!(walked.runs[0].text, "a b\nc");
        assert!(walked.runs[0].formatting.bold);
        assert!(walked.runs[0].meta.is_empty());
    }

    #[test]
    fn separate_word_runs_stay_separate() {
        let para = Paragraph::new()
            .add_run(Run::new().add_text("one "))
            .add_run(Run::new().add_text("two"));
        assert_eq!(walk(&para).runs.len(), 2);
    }

    #[test]
    fn insertions_and_deletions_carry_their_revision() {
        let para = Paragraph::new()
            .add_run(Run::new().add_text("kept "))
            .add_insert(
                Insert::new(Run::new().add_text("added "))
                    .author("Ann")
                    .date("2024-01-02T03:04:05Z"),
            )
            .add_delete(
                Delete::new()
                    .add_run(Run::new().add_delete_text("removed"))
                    .author("Bob")
                    .date("2024-02-03T04:05:06Z"),
            );
        let runs = walk(&para).runs;
        assert_eq!(runs.len(), 3);
        let inserted = runs[1].meta.change.as_ref().unwrap();
        assert_eq!(inserted.kind, RevisionKind::Insert);
        assert_eq!(inserted.author, "Ann");
        assert_eq!(inserted.date, "2024-01-02T03:04:05Z");
        assert_eq!(runs[2].text, "removed");
        assert!(runs[2].is_deleted());
        assert_eq!(runs[2].meta.change.as_ref().unwrap().author, "Bob");
        assert_eq!(FormattedRun::final_text(&runs), "kept added ");
    }

    #[test]
    fn deletion_inside_an_insertion_is_a_deletion() {
        let para = Paragraph::new().add_insert(
            Insert::new(Run::new().add_text("new "))
                .add_delete(Delete::new().add_run(Run::new().add_delete_text("gone")))
                .author("Ann"),
        );
        let runs = walk(&para).runs;
        assert_eq!(runs.len(), 2);
        assert!(!runs[0].is_deleted());
        assert!(runs[1].is_deleted());
        assert_eq!(FormattedRun::final_text(&runs), "new ");
    }

    #[test]
    fn anchor_hyperlink_links_to_the_bookmark() {
        let para = Paragraph::new()
            .add_run(Run::new().add_text("see "))
            .add_hyperlink(
                Hyperlink::new("intro", HyperlinkType::Anchor).add_run(Run::new().add_text("here")),
            );
        let runs = walk(&para).runs;
        assert_eq!(runs[0].meta.link, None);
        assert_eq!(runs[1].text, "here");
        assert_eq!(runs[1].meta.link.as_deref(), Some("#intro"));
    }

    #[test]
    fn external_hyperlink_resolves_through_the_relationships() {
        let link = Hyperlink::new("https://example.com", HyperlinkType::External)
            .add_run(Run::new().add_text("site"));
        let docx_rs::HyperlinkData::External { rid, .. } = &link.link else {
            panic!("external link expected");
        };
        let hyperlinks = vec![(
            rid.clone(),
            "https://example.com".to_string(),
            "External".to_string(),
        )];
        let prepared = Prepared::default();
        let mut walker = RunWalker::new(&prepared, &hyperlinks, HashMap::new());
        let runs = walker.paragraph(&Paragraph::new().add_hyperlink(link)).runs;
        assert_eq!(runs[0].meta.link.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn content_control_runs_are_read() {
        let para = Paragraph::new().add_structured_data_tag(
            StructuredDataTag::new().add_run(Run::new().add_text("inside")),
        );
        assert_eq!(FormattedRun::final_text(&walk(&para).runs), "inside");
    }

    #[test]
    fn comment_ranges_cover_runs_across_paragraphs() {
        let prepared = Prepared::default();
        let mut walker = RunWalker::new(&prepared, &[], HashMap::from([(5, 0), (6, 1)]));
        let first = Paragraph::new()
            .add_run(Run::new().add_text("before "))
            .add_comment_start(Comment::new(5))
            .add_run(Run::new().add_text("one "))
            .add_comment_start(Comment::new(6))
            .add_run(Run::new().add_text("both"));
        let second = Paragraph::new()
            .add_run(Run::new().add_text("still "))
            .add_comment_end(5)
            .add_run(Run::new().add_text("reply only"))
            .add_comment_end(6)
            .add_run(Run::new().add_text(" after"));
        let first = walker.paragraph(&first).runs;
        let second = walker.paragraph(&second).runs;
        let comments = |runs: &[FormattedRun]| -> Vec<Vec<usize>> {
            runs.iter().map(|r| r.meta.comments.clone()).collect()
        };
        assert_eq!(comments(&first), vec![vec![], vec![0], vec![0, 1]]);
        let second_text: Vec<&str> = second.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(second_text, vec!["still ", "reply only", " after"]);
        assert_eq!(comments(&second), vec![vec![0, 1], vec![1], vec![]]);
    }

    #[test]
    fn unknown_comment_ids_are_ignored() {
        let para = Paragraph::new()
            .add_comment_start(Comment::new(9))
            .add_run(Run::new().add_text("text"));
        assert!(walk(&para).runs[0].meta.comments.is_empty());
    }

    #[test]
    fn note_markers_become_numbered_references() {
        use super::super::prep::marker_text;
        let mut prepared = Prepared::default();
        prepared.endnotes.insert(2, "An endnote.".to_string());
        prepared.footnotes.insert(7, "A footnote.".to_string());
        let text = format!(
            "End{}foot{}again{}",
            marker_text(Marker::Endnote(2)),
            marker_text(Marker::Footnote(7)),
            marker_text(Marker::Endnote(2)),
        );
        let mut walker = RunWalker::new(&prepared, &[], HashMap::new());
        let runs = walker
            .paragraph(&Paragraph::new().add_run(Run::new().add_text(text)))
            .runs;
        let texts: Vec<&str> = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, vec!["End", "¹", "foot", "¹", "again", "¹"]);
        assert_eq!(runs[1].meta.note, Some(0));
        assert_eq!(runs[3].meta.note, Some(1));
        assert_eq!(runs[5].meta.note, Some(0));
        let (notes, _) = walker.finish();
        assert_eq!(
            notes,
            vec![
                Note {
                    runs: Vec::new(),
                    kind: NoteKind::Endnote,
                    id: 2,
                    number: 1,
                    text: "An endnote.".to_string(),
                },
                Note {
                    runs: Vec::new(),
                    kind: NoteKind::Footnote,
                    id: 7,
                    number: 1,
                    text: "A footnote.".to_string(),
                },
            ]
        );
    }

    #[test]
    fn field_instruction_is_hidden_and_hyperlink_field_links_its_result() {
        use docx_rs::FieldCharType;
        let para = Paragraph::new()
            .add_run(Run::new().add_text("Go "))
            .add_run(Run::new().add_field_char(FieldCharType::Begin, false))
            .add_run(Run::new().add_instr_text(docx_rs::InstrText::Unsupported(
                " HYPERLINK \"https://example.org\" ".to_string(),
            )))
            .add_run(Run::new().add_field_char(FieldCharType::Separate, false))
            .add_run(Run::new().add_text("there"))
            .add_run(Run::new().add_field_char(FieldCharType::End, false))
            .add_run(Run::new().add_text("."));
        let runs = walk(&para).runs;
        assert_eq!(FormattedRun::final_text(&runs), "Go there.");
        let there = runs.iter().find(|r| r.text == "there").unwrap();
        assert_eq!(there.meta.link.as_deref(), Some("https://example.org"));
        assert!(runs
            .iter()
            .filter(|r| r.text != "there")
            .all(|r| r.meta.link.is_none()));
    }
}

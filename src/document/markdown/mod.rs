//! Markdown files, Obsidian's notes above all, as the same [`Document`] the
//! Word loader makes. comrak reads the Markdown; this turns its tree into
//! elements in a row, with what they stand in (quotes, callouts, list items)
//! kept beside them as [`Frame`]s.

mod breaks;
mod html;
mod inline;
pub mod links;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use comrak::nodes::{AstNode, CalloutFold, ListType, NodeList, NodeValue, TableAlignment};
use comrak::{parse_document, Arena, Options};

use super::highlight;
use super::loader::{build_metadata, extract_title};
use super::models::*;
use html::{Part, Tag};
use inline::{Inline, Piece};
use links::{Breaks, Vault};

/// Read the Markdown file at `path`.
pub fn load(path: &Path, image_options: ImageOptions) -> Result<Document> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Could not read {}", path.display()))?;
    // Bytes that are no text show as �.
    let text = String::from_utf8_lossy(&bytes);
    // Nesting is limited (see `DEEPEST`), and has room besides.
    let mut document = std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn_scoped(s, || parse(&text, path))?
            .join()
            .map_err(|_| anyhow::anyhow!("wodu could not read this file"))
    })?;
    if matches!(text, std::borrow::Cow::Owned(_)) {
        document.extra.notice = Some("Not all of this file is UTF-8 text".into());
    }
    document.metadata.file_size = bytes.len() as u64;
    document.image_options = image_options;
    Ok(document)
}

/// Quotes in quotes, lists in lists, emphasis in emphasis: deeper than this
/// only the text is kept.
const DEEPEST: usize = 100;

fn options() -> Options<'static> {
    let mut options = Options::default();
    let e = &mut options.extension;
    e.strikethrough = true;
    // One tilde strikes nothing in Obsidian: `5~10 km`. This keeps it apart
    // from two, to be shown as it is written.
    e.subscript = true;
    e.table = true;
    e.autolink = true;
    e.tasklist = true;
    e.footnotes = true;
    e.inline_footnotes = true;
    e.front_matter_delimiter = Some("---".into());
    e.math_dollars = true;
    e.math_dollars_block = true;
    e.ofm_callouts = true;
    e.ofm_comments = true;
    e.ofm_block_ids = true;
    e.wikilinks_title_after_pipe = true;
    e.highlight = true;
    e.cjk_friendly_emphasis = true;
    options.parse.relaxed_tasklist_matching = true;
    options
}

/// `text`, the contents of the file at `path`.
pub fn parse(text: &str, path: &Path) -> Document {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let vault = Vault::of(&path);
    let arena = Arena::new();
    let root = parse_document(&arena, &text, &options());

    let mut reader = Reader::new(&vault);
    if vault.breaks == Breaks::Meant {
        reader.breaks = breaks::meant(&text, root);
    }
    // Notes are numbered by their definitions, which comrak puts in the
    // order they are referred to; references need the numbers first.
    let definitions: Vec<(&AstNode, String)> = root
        .descendants()
        .filter_map(|n| match &n.data.borrow().value {
            NodeValue::FootnoteDefinition(d) => Some((n, d.name.clone())),
            _ => None,
        })
        .collect();
    for (i, (_, name)) in definitions.iter().enumerate() {
        reader.notes.insert(name.clone(), i);
    }
    reader.blocks(root);
    reader.close_details(0);

    let notes = definitions
        .iter()
        .enumerate()
        .map(|(i, (node, _))| {
            let runs = reader.note(node);
            let line = |runs: &Vec<FormattedRun>| -> String {
                runs.iter().map(|r| r.text.as_str()).collect()
            };
            Note {
                kind: NoteKind::Footnote,
                id: i as i64 + 1,
                number: i + 1,
                text: runs.iter().map(line).collect::<Vec<_>>().join("\n"),
                runs,
            }
        })
        .collect();
    let words = text.split_whitespace().count();
    let mut document = Document {
        title: reader.title.take().unwrap_or_else(|| extract_title(&path)),
        metadata: build_metadata(&path, text.len() as u64, words),
        elements: reader.elements,
        image_options: ImageOptions::default(),
        comments: Vec::new(),
        notes,
        citations: reader.citations,
        extra: Extra {
            frames: reader.frames,
            titles: reader.titles,
            places: reader.places,
            notice: None,
        },
    };
    highlight::all(&mut document.elements);
    // "(Smith et al., 2020)", when the file has a reference list.
    super::parsing::text_citations::link(&mut document);
    document
}

/// Names of pictures wodu can draw.
fn is_picture(target: &str) -> bool {
    let name = target.split(['?', '#']).next().unwrap_or(target);
    let extension = name.rsplit('.').next().unwrap_or_default();
    ["png", "jpg", "jpeg", "gif", "bmp", "tif", "tiff", "webp"]
        .iter()
        .any(|e| extension.eq_ignore_ascii_case(e))
}

/// Makes the elements while walking comrak's tree.
struct Reader<'v> {
    vault: &'v Vault,
    title: Option<String>,
    /// The lines whose break is meant.
    breaks: HashSet<usize>,
    elements: Vec<DocumentElement>,
    frames: HashMap<usize, Vec<Frame>>,
    places: HashMap<String, (usize, usize)>,
    titles: HashMap<usize, Vec<FormattedRun>>,
    /// How many blocks are open.
    depth: usize,
    citations: Vec<Citation>,
    /// Each footnote's number, less one, by name.
    notes: HashMap<String, usize>,
    /// What the next element stands in.
    inside: Vec<Frame>,
    /// List items waiting for the end of their list.
    items: Vec<ListItem>,
    /// `<details>` not closed yet.
    details: Vec<usize>,
}

impl<'v> Reader<'v> {
    fn new(vault: &'v Vault) -> Self {
        Reader {
            vault,
            title: None,
            breaks: HashSet::new(),
            elements: Vec::new(),
            frames: HashMap::new(),
            places: HashMap::new(),
            titles: HashMap::new(),
            depth: 0,
            citations: Vec::new(),
            notes: HashMap::new(),
            inside: Vec::new(),
            items: Vec::new(),
            details: Vec::new(),
        }
    }

    /// Add an element; its index.
    fn add(&mut self, element: DocumentElement) -> usize {
        let index = self.elements.len();
        if !self.inside.is_empty() {
            self.frames.insert(index, self.inside.clone());
        }
        self.elements.push(element);
        index
    }

    /// Add the list items read so far.
    fn end_list(&mut self) {
        if !self.items.is_empty() {
            let items = std::mem::take(&mut self.items);
            self.add(DocumentElement::List {
                items,
                ordered: false,
            });
        }
    }

    /// What `read` adds, inside `frame`.
    fn within(&mut self, frame: Frame, read: impl FnOnce(&mut Self)) {
        self.inside.push(frame);
        let open = self.details.len();
        read(self);
        self.close_details(open);
        self.inside.pop();
    }

    fn blocks<'a>(&mut self, node: &'a AstNode<'a>) {
        if self.depth >= DEEPEST {
            let text = inline::text_of(node);
            self.text(&mut vec![plain(text)]);
            return;
        }
        self.depth += 1;
        for child in node.children() {
            self.block(child);
        }
        self.depth -= 1;
    }

    fn block<'a>(&mut self, node: &'a AstNode<'a>) {
        let value = node.data.borrow().value.clone();
        match value {
            NodeValue::FrontMatter(text) => self.properties(&text),
            NodeValue::Heading(h) => self.heading(node, h.level),
            NodeValue::Paragraph => self.paragraph(node),
            NodeValue::List(list) => {
                self.list(node, &list, 0);
                self.end_list();
            }
            NodeValue::BlockQuote | NodeValue::MultilineBlockQuote(_) => {
                self.within(Frame::Quote, |r| r.blocks(node))
            }
            NodeValue::Callout(callout) => {
                let title = node
                    .children()
                    .find(|n| matches!(n.data.borrow().value, NodeValue::CalloutTitle));
                let mut runs = title.map(|n| self.runs(n).0).unwrap_or_default();
                let mut title = one_line(&mut runs);
                if title.is_empty() {
                    title = capitalized(&callout.callout_type);
                }
                let closed = callout.fold == CalloutFold::Collapsed;
                let frame = Frame::Callout(callout.callout_type.clone());
                self.within(frame, |r| {
                    let first = r.add(DocumentElement::Fold {
                        kind: callout.callout_type.clone(),
                        title,
                        len: 0,
                        closed,
                    });
                    r.keep_title(first, runs);
                    if r.depth >= DEEPEST {
                        return r.blocks(node);
                    }
                    r.depth += 1;
                    for child in node.children() {
                        if !matches!(child.data.borrow().value, NodeValue::CalloutTitle) {
                            r.block(child);
                        }
                    }
                    r.depth -= 1;
                    r.close_fold(first);
                });
            }
            NodeValue::CodeBlock(code) => {
                // ```rust title="x", ```{r chunk}
                let info = code.info.trim().trim_start_matches(['{', '.']);
                let language = info
                    .split(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | '}' | ':'))
                    .next()
                    .unwrap_or_default();
                self.code(&code.literal, language);
            }
            NodeValue::MathBlock(math) => self.equation(&math.literal),
            NodeValue::Table(table) => self.table(node, &table.alignments),
            NodeValue::ThematicBreak(_) => {
                self.add(DocumentElement::PageBreak);
            }
            NodeValue::HtmlBlock(html) => self.html(&html.literal),
            NodeValue::FootnoteDefinition(_)
            | NodeValue::MultilineComment(_)
            | NodeValue::LinkReferenceDefinition(_) => {}
            _ => self.blocks(node),
        }
    }

    /// The front matter: a closed fold with its names, and its lines inside.
    fn properties(&mut self, text: &str) {
        let body = text
            .trim()
            .trim_start_matches("---")
            .trim_end_matches("---")
            .trim_matches('\n');
        if body.trim().is_empty() {
            return;
        }
        let mut names = Vec::new();
        for line in body.lines() {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let named = !name.is_empty() && !name.starts_with([' ', '\t', '-', '#', '"', '\'']);
            if !named {
                continue;
            }
            names.push(name.trim());
            let value = value.trim().trim_matches(['"', '\'']);
            if name.trim().eq_ignore_ascii_case("title") && !value.is_empty() {
                self.title = Some(value.to_string());
            }
        }
        self.add(DocumentElement::Fold {
            kind: "properties".into(),
            title: match names.is_empty() {
                true => "Properties".into(),
                false => format!("Properties: {}", names.join(", ")),
            },
            len: 1,
            closed: true,
        });
        // Without a language named: `highlight::all` knows what it is.
        self.add(DocumentElement::CodeBlock {
            text: body.to_string(),
            language: None,
            tokens: Vec::new(),
        });
    }

    fn heading<'a>(&mut self, node: &'a AstNode<'a>, level: u8) {
        let (runs, pictures) = self.runs(node);
        self.add_heading(level, runs);
        self.pictures(pictures);
    }

    /// A heading; inside a quote or a list item, where it heads nothing of
    /// the document, a bold line that links can still name.
    fn add_heading(&mut self, level: u8, mut runs: Vec<FormattedRun>) {
        let text = one_line(&mut runs);
        if self.inside.is_empty() {
            let index = self.add(DocumentElement::Heading {
                level,
                text,
                number: None,
                comments: Vec::new(),
                page_break: false,
            });
            self.keep_title(index, runs);
        } else if !runs.is_empty() {
            for run in &mut runs {
                run.formatting.bold = true;
            }
            let index = self.add(DocumentElement::Paragraph { runs });
            let place = format!("#{}", links::slug(&text));
            self.places.entry(place).or_insert((index, 0));
        }
    }

    /// Keep the runs of a title that are more than its words.
    fn keep_title(&mut self, index: usize, runs: Vec<FormattedRun>) {
        let plain =
            |r: &FormattedRun| r.meta.is_empty() && r.formatting == TextFormatting::default();
        if !runs.iter().all(plain) {
            self.titles.insert(index, runs);
        }
    }

    /// The runs of `node` with its pictures after them, for where a picture
    /// cannot stand in the text.
    fn runs<'a>(&mut self, node: &'a AstNode<'a>) -> (Vec<FormattedRun>, Vec<Piece>) {
        let mut runs = Vec::new();
        let mut pictures = Vec::new();
        for piece in Inline::read(self, node) {
            match piece {
                Piece::Run(run) => runs.push(run),
                Piece::Math(latex) => runs.push(plain(format!("${latex}$"))),
                Piece::Picture { .. } => pictures.push(piece),
                Piece::Place(name) => {
                    let here = (self.elements.len(), self.items.len());
                    self.places.insert(name, here);
                }
            }
        }
        (runs, pictures)
    }

    /// A paragraph; pictures and display equations in it stand by
    /// themselves.
    fn paragraph<'a>(&mut self, node: &'a AstNode<'a>) {
        let mut runs: Vec<FormattedRun> = Vec::new();
        for piece in Inline::read(self, node) {
            match piece {
                Piece::Run(run) => runs.push(run),
                Piece::Math(latex) => {
                    self.text(&mut runs);
                    self.equation(&latex);
                }
                Piece::Picture { .. } => {
                    self.text(&mut runs);
                    self.pictures(vec![piece]);
                }
                Piece::Place(name) => {
                    self.text(&mut runs);
                    let last = self.elements.len().saturating_sub(1);
                    // `^id` on a line of its own names what is before it.
                    self.places.insert(name, (last, 0));
                }
            }
        }
        self.text(&mut runs);
    }

    fn text(&mut self, runs: &mut Vec<FormattedRun>) {
        let mut runs = std::mem::take(runs);
        if let Some(last) = runs.last_mut() {
            last.text.truncate(last.text.trim_end().len());
        }
        if let Some(first) = runs.first_mut() {
            first.text = first.text.trim_start().to_string();
        }
        runs.retain(|r| !r.text.is_empty());
        if !runs.is_empty() {
            self.add(DocumentElement::Paragraph { runs });
        }
    }

    fn equation(&mut self, latex: &str) {
        let latex = latex.trim().to_string();
        self.add(DocumentElement::Equation {
            fallback: latex.clone(),
            latex,
        });
    }

    fn code(&mut self, text: &str, language: &str) {
        let text = text.strip_suffix('\n').unwrap_or(text);
        self.add(DocumentElement::CodeBlock {
            text: text.to_string(),
            language: (!language.is_empty()).then(|| language.to_string()),
            tokens: Vec::new(),
        });
    }

    fn pictures(&mut self, pictures: Vec<Piece>) {
        for picture in pictures {
            let Piece::Picture {
                target,
                wikilink,
                description,
                width,
            } = picture
            else {
                continue;
            };
            let file = match wikilink {
                true => self.vault.find(&target),
                false => self.vault.file(&links::decode(&target)),
            };
            let name = target.rsplit('/').next().unwrap_or(&target);
            let description = match description.is_empty() {
                true => links::decode(name),
                false => description,
            };
            let Some(file) = file else {
                let mut run = plain(format!("{description} (no such file: {target})"));
                run.meta.link = Some(format!("{}{target}", crate::layout::wrap::MISSING));
                self.add(DocumentElement::Paragraph { runs: vec![run] });
                continue;
            };
            // Its own size, or the one asked for: an icon is not a figure.
            let own = image::image_dimensions(&file).ok().map(|(w, _)| w);
            self.add(DocumentElement::Image {
                description,
                width: width.or(own),
                height: None,
                relationship_id: None,
                image_path: Some(file),
            });
        }
    }

    /// The items of a list and of the lists in it, one after another.
    fn list<'a>(&mut self, node: &'a AstNode<'a>, list: &NodeList, level: u8) {
        for (number, item) in (list.start..).zip(node.children()) {
            let marker = match &item.data.borrow().value {
                NodeValue::TaskItem(task) => Some(match task.symbol {
                    None => "☐".to_string(),
                    Some('x' | 'X') => "☑".to_string(),
                    Some(other) => format!("[{other}]"),
                }),
                _ if list.list_type == ListType::Ordered => Some(format!("{number}.")),
                _ => None,
            };
            self.item(item, marker, level);
        }
    }

    fn item<'a>(&mut self, node: &'a AstNode<'a>, marker: Option<String>, level: u8) {
        let width = marker.as_ref().map_or(1, |m| m.chars().count()) + 1;
        let indent = (2 * level as usize + width).min(u8::MAX as usize) as u8;
        let mut children = node.children().peekable();
        // The item's first paragraph is its text.
        let first = children.next_if(|n| matches!(n.data.borrow().value, NodeValue::Paragraph));
        let (mut runs, pictures) = first.map(|n| self.runs(n)).unwrap_or_default();
        if runs.iter().all(|r| r.text.is_empty()) {
            // Something to hang the marker on.
            runs = vec![plain(" ".into())];
        }
        self.items.push(ListItem {
            runs,
            level,
            marker,
        });
        let inside = |r: &mut Self, read: &mut dyn FnMut(&mut Self)| {
            r.end_list();
            r.within(Frame::Indent(indent), |r| read(r));
        };
        if !pictures.is_empty() {
            let mut pictures = Some(pictures);
            inside(self, &mut |r| {
                r.pictures(pictures.take().unwrap_or_default())
            });
        }
        for child in children {
            let list = match &child.data.borrow().value {
                NodeValue::List(list) => Some(list.clone()),
                _ => None,
            };
            match list {
                Some(list) => self.list(child, &list, level.saturating_add(1)),
                None => inside(self, &mut |r| r.block(child)),
            }
        }
    }

    fn table<'a>(&mut self, node: &'a AstNode<'a>, alignments: &[TableAlignment]) {
        let mut rows: Vec<Vec<TableCell>> = Vec::new();
        for row in node.children() {
            let mut cells = Vec::new();
            for (c, cell) in row.children().enumerate() {
                let (mut runs, pictures) = self.runs(cell);
                for picture in pictures {
                    if let Piece::Picture {
                        target,
                        description,
                        ..
                    } = picture
                    {
                        let words = match description.is_empty() {
                            true => target.clone(),
                            false => description,
                        };
                        let mut run = plain(words);
                        run.meta.link = Some(self.vault.link(&target));
                        runs.push(run);
                    }
                }
                let content: String = runs.iter().map(|r| r.text.as_str()).collect();
                let mut cell = TableCell::new(content);
                cell.mark(&runs);
                cell.alignment = match alignments.get(c) {
                    Some(TableAlignment::Center) => TextAlignment::Center,
                    Some(TableAlignment::Right) => TextAlignment::Right,
                    _ => TextAlignment::Left,
                };
                cells.push(cell);
            }
            rows.push(cells);
        }
        if rows.is_empty() {
            return;
        }
        let headers = rows.remove(0);
        let mut table = TableData::new(headers, rows);
        table.metadata.column_alignments = alignments
            .iter()
            .map(|a| match a {
                TableAlignment::Center => TextAlignment::Center,
                TableAlignment::Right => TextAlignment::Right,
                _ => TextAlignment::Left,
            })
            .collect();
        self.add(DocumentElement::Table { table });
    }

    /// Fold `first` holds everything added since.
    fn close_fold(&mut self, first: usize) {
        let inside = self.elements.len() - first - 1;
        if let Some(DocumentElement::Fold { len, .. }) = self.elements.get_mut(first) {
            *len = inside;
        }
    }

    /// Close the `<details>` opened after the first `keep`.
    fn close_details(&mut self, keep: usize) {
        while self.details.len() > keep {
            if let Some(first) = self.details.pop() {
                self.close_fold(first);
            }
        }
    }

    /// An HTML block: its text, with the few tags that shape a document.
    fn html(&mut self, html: &str) {
        let mut runs: Vec<FormattedRun> = Vec::new();
        let mut formatting = TextFormatting::default();
        let mut link: Option<String> = None;
        let mut summary: Option<Vec<FormattedRun>> = None;
        let mut heading: Option<(u8, Vec<FormattedRun>)> = None;
        for part in html::parts(html) {
            let tag = match part {
                Part::Text(text) => {
                    // White space is for the one who writes HTML.
                    let mut words = text.split_whitespace().collect::<Vec<_>>().join(" ");
                    let out = match (&mut summary, &mut heading) {
                        (Some(summary), _) => summary,
                        (None, Some((_, heading))) => heading,
                        (None, None) => &mut runs,
                    };
                    let ended = out.last().is_none_or(|r| r.text.ends_with([' ', '\n']));
                    if words.is_empty() {
                        // Only the space between two tags.
                        if !ended {
                            out.push(plain(" ".into()));
                        }
                        continue;
                    }
                    if text.starts_with(char::is_whitespace) && !ended {
                        words.insert(0, ' ');
                    }
                    if text.ends_with(char::is_whitespace) {
                        words.push(' ');
                    }
                    let mut run = plain(words);
                    run.formatting = formatting.clone();
                    run.meta.link = link.clone();
                    out.push(run);
                    continue;
                }
                Part::Tag(tag) => tag,
            };
            let on = !tag.closes;
            match tag.name.as_str() {
                "details" if on => {
                    self.text(&mut runs);
                    let first = self.add(DocumentElement::Fold {
                        kind: "details".into(),
                        title: "Details".into(),
                        len: 0,
                        closed: tag.get("open").is_none(),
                    });
                    self.details.push(first);
                }
                "details" => {
                    self.text(&mut runs);
                    let keep = self.details.len().saturating_sub(1);
                    self.close_details(keep);
                }
                "summary" if on => summary = Some(Vec::new()),
                "summary" => self.summary(summary.take()),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if on => {
                    self.text(&mut runs);
                    heading = Some((tag.name.as_bytes()[1] - b'0', Vec::new()));
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    if let Some((level, runs)) = heading.take().filter(|h| !h.1.is_empty()) {
                        self.add_heading(level, runs);
                    }
                }
                "p" | "div" | "table" | "ul" | "ol" | "center" | "section" | "blockquote" => {
                    self.text(&mut runs)
                }
                "br" | "tr" if !runs.is_empty() => runs.push(plain("\n".into())),
                "li" if on => runs.push(plain("\n• ".into())),
                "td" | "th" if !on => runs.push(plain("  ".into())),
                "hr" => {
                    self.text(&mut runs);
                    self.add(DocumentElement::PageBreak);
                }
                "b" | "strong" => formatting.bold = on,
                "i" | "em" => formatting.italic = on,
                "code" | "pre" | "kbd" => formatting.code = on,
                "a" => link = tag.get("href").filter(|_| on).map(|u| self.vault.link(u)),
                "img" => self.html_picture(&tag, &mut runs, &link),
                _ => {}
            }
        }
        // What a blank line cut off from its closing tag.
        self.summary(summary);
        if let Some((level, runs)) = heading.filter(|h| !h.1.is_empty()) {
            self.add_heading(level, runs);
        }
        self.text(&mut runs);
    }

    /// Name the innermost `<details>`.
    fn summary(&mut self, runs: Option<Vec<FormattedRun>>) {
        let Some(mut runs) = runs else { return };
        let words = one_line(&mut runs);
        let Some(&index) = self.details.last().filter(|_| !words.is_empty()) else {
            return;
        };
        if let Some(DocumentElement::Fold { title, .. }) = self.elements.get_mut(index) {
            *title = words;
            self.keep_title(index, runs);
        }
    }

    fn html_picture(&mut self, tag: &Tag, runs: &mut Vec<FormattedRun>, link: &Option<String>) {
        let Some(src) = tag.get("src") else { return };
        let description = tag.get("alt").unwrap_or_default().to_string();
        if !html::is_web(src) && is_picture(src) {
            self.text(runs);
            let width = tag.get("width").and_then(|w| w.parse().ok());
            return self.pictures(vec![Piece::Picture {
                target: src.to_string(),
                wikilink: false,
                description,
                width,
            }]);
        }
        let name = match description.is_empty() {
            true => src.rsplit('/').next().unwrap_or(src).to_string(),
            false => description,
        };
        if !runs.is_empty() {
            runs.push(plain(" ".into()));
        }
        let mut run = plain(name);
        run.meta.link = link.clone().or_else(|| Some(self.vault.link(src)));
        runs.push(run);
    }

    /// A footnote's paragraphs; the items of a list and the lines of code in
    /// it are paragraphs too.
    fn note<'a>(&mut self, node: &'a AstNode<'a>) -> Vec<Vec<FormattedRun>> {
        let mut out = Vec::new();
        for n in node.descendants() {
            let literal = match &n.data.borrow().value {
                NodeValue::Paragraph | NodeValue::Heading(_) | NodeValue::TableRow(_) => None,
                NodeValue::CodeBlock(code) => Some(code.literal.clone()),
                NodeValue::MathBlock(math) => Some(format!("${}$", math.literal.trim())),
                _ => continue,
            };
            match literal {
                Some(text) => {
                    for line in text.lines().filter(|l| !l.trim().is_empty()) {
                        let mut run = plain(line.to_string());
                        run.formatting.code = true;
                        out.push(vec![run]);
                    }
                }
                None => {
                    let mut runs = Vec::new();
                    if matches!(n.data.borrow().value, NodeValue::TableRow(_)) {
                        for cell in n.children() {
                            runs.extend(self.runs(cell).0);
                            runs.push(plain("  ".into()));
                        }
                    } else {
                        runs = self.runs(n).0;
                    }
                    if !one_line(&mut runs).is_empty() {
                        out.push(runs);
                    }
                }
            }
        }
        out
    }
}

/// Put `runs` on one line, white space as single spaces and none at the
/// ends; their text.
fn one_line(runs: &mut Vec<FormattedRun>) -> String {
    let mut ended = true;
    for run in runs.iter_mut() {
        let mut text = String::new();
        for c in run.text.chars() {
            if !c.is_whitespace() {
                text.push(c);
            } else if !ended {
                text.push(' ');
            }
            ended = c.is_whitespace();
        }
        run.text = text;
    }
    while let Some(last) = runs.last_mut() {
        last.text.truncate(last.text.trim_end().len());
        if !last.text.is_empty() {
            break;
        }
        runs.pop();
    }
    runs.retain(|r| !r.text.is_empty());
    runs.iter().map(|r| r.text.as_str()).collect()
}

fn plain(text: String) -> FormattedRun {
    FormattedRun {
        text,
        ..FormattedRun::default()
    }
}

/// `note` as a callout without a title shows it: `Note`.
fn capitalized(kind: &str) -> String {
    let mut chars = kind.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => "Note".into(),
    }
}

#[cfg(test)]
mod tests;

//! Element-by-element layout: each document element becomes blocks and lines.

#[path = "table.rs"]
mod table;

use std::borrow::Cow;
use std::ops::Range;

use ratatui::style::{Color, Modifier, Style};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::line::LineBuilder;
use super::wrap::{graphemes, plain_graphemes, wrap, Grapheme};
use super::*;
use crate::document::{
    CellPicture, DocumentElement, FormattedRun, Frame, ListItem, RevisionKind, TableCell,
    TableData, TextAlignment, TextFormatting, Token,
};
use crate::maths::{self, is_equation_line};
use crate::mermaid;

/// Before an equation, which stands in from the text.
const MATHS: &str = "    ";

pub(super) fn build(doc: &Document, width: u16, opts: &LayoutOptions) -> DocLayout {
    let full = width.max(1);
    let mut b = Builder {
        width: full,
        full,
        frames: Vec::new(),
        frames_below: 0,
        color: opts.color,
        opts,
        titles: &doc.extra.titles,
        open: HashMap::new(),
        page_lines: Vec::new(),
        out: DocLayout {
            width,
            sections: sections(doc),
            ..DocLayout::default()
        },
    };
    let mut next_section = 0;
    let mut fold: Option<Hidden> = None;

    for (index, element) in doc.elements.iter().enumerate() {
        if let Some(f) = fold.take_if(|f| index >= f.end) {
            b.hide(f);
        }
        let after = index.checked_sub(1).map(|i| &doc.elements[i]);
        let main = matches!(element, DocumentElement::Heading { level: ..=2, .. });
        let below_heading = matches!(after, Some(DocumentElement::Heading { .. }));
        let closed = b.out.blocks.last().is_some_and(|block| block.hidden);
        if main && after.is_some() && !below_heading && !closed {
            // More air above a main heading than below it.
            b.blank();
        }
        b.out.element_first_line.push(b.out.lines.len());
        let block = b.out.blocks.len();
        b.enter(doc, index);
        b.element(index, element);
        b.leave();
        // A lesser heading stands right on its text.
        let on_text = matches!(element, DocumentElement::Heading { level: 3.., .. })
            && matches!(
                doc.elements.get(index + 1),
                Some(DocumentElement::Paragraph { .. } | DocumentElement::List { .. })
            );
        if matches!(element, DocumentElement::Heading { .. }) && !on_text {
            b.blank();
        }
        let folds = matches!(
            element,
            DocumentElement::Heading { .. } | DocumentElement::Fold { .. }
        );
        if folds {
            let section = &mut b.out.sections[next_section];
            next_section += 1;
            section.block = block;
            if fold.is_none() && opts.folds.contains(&index) {
                fold = Some(Hidden {
                    element: index,
                    end: section.end,
                    heading: block,
                    lines: b.out.lines.len(),
                    blocks: b.out.blocks.len(),
                    headings: b.out.headings.len(),
                    figures: b.out.figures.len(),
                    blank: on_text || matches!(element, DocumentElement::Fold { len: 1.., .. }),
                });
            }
        }
    }
    if let Some(f) = fold {
        b.hide(f);
    }
    b.out.anchors.sort_by_key(|a| (a.start, a.kind));
    // The separator after the last element would make G land on nothing.
    let out = &mut b.out;
    while out.lines.len() > 1 && out.lines.last().is_some_and(|v| v.kind == LineKind::Blank) {
        out.lines.pop();
    }
    let last = out.lines.len().saturating_sub(1);
    for line in &mut out.element_first_line {
        *line = (*line).min(last);
    }
    if !b.page_lines.is_empty() {
        // Page n+2 starts at the n-th mark; pages that start on the same line
        // (inside a closed section) keep the last number.
        let mut starts: Vec<(usize, usize)> = std::iter::once((0, 1))
            .chain(
                b.page_lines
                    .iter()
                    .enumerate()
                    .map(|(n, &l)| (l.min(last), n + 2)),
            )
            .collect();
        starts.sort_unstable();
        let mut lines: Vec<usize> = Vec::new();
        let mut numbers: Vec<usize> = Vec::new();
        for (line, page) in starts {
            if lines.last() == Some(&line) {
                *numbers.last_mut().expect("same length") = page;
            } else {
                lines.push(line);
                numbers.push(page);
            }
        }
        b.out.page_starts = lines;
        b.out.page_numbers = numbers;
    }
    b.out
}

/// The level of callouts and other folds: inside every heading's.
const FOLD_LEVEL: u8 = 7;

/// Every heading's section and every fold's, with `block` left at 0 for the
/// builder to fill.
fn sections(doc: &Document) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    // Sections still open, by index into `out`; their levels increase.
    let mut open: Vec<usize> = Vec::new();
    for (index, element) in doc.elements.iter().enumerate() {
        let level = match element {
            DocumentElement::Heading { level, .. } => level,
            DocumentElement::Fold { len, .. } => {
                out.push(Section {
                    element: index,
                    level: FOLD_LEVEL,
                    end: (index + 1 + len).min(doc.elements.len()),
                    block: 0,
                });
                continue;
            }
            _ => continue,
        };
        while let Some(i) = open.pop_if(|&mut i| out[i].level >= *level) {
            out[i].end = index;
        }
        open.push(out.len());
        out.push(Section {
            element: index,
            level: *level,
            end: doc.elements.len(),
            block: 0,
        });
    }
    out
}

/// A closed heading whose section is being laid out, to be hidden once its
/// last element is done. The counts are the output lengths just after the
/// heading (and its separator) were laid out.
struct Hidden {
    element: usize,
    end: usize,
    heading: usize,
    lines: usize,
    blocks: usize,
    headings: usize,
    figures: usize,
    /// Its first line has no separator of its own: the next element's text
    /// would follow at once.
    blank: bool,
}

struct Builder<'a> {
    /// Columns for the element being laid out, inside its frames.
    width: u16,
    /// Columns of the whole text.
    full: u16,
    /// What stands left of the element's lines: bars and indents. The first
    /// `frames_below` of them go on beside the next element.
    frames: Vec<(String, Style)>,
    frames_below: usize,
    color: bool,
    opts: &'a LayoutOptions,
    titles: &'a HashMap<usize, Vec<FormattedRun>>,
    out: DocLayout,
    /// The anchor of each comment and citation seen so far, to extend it.
    open: HashMap<(AnchorKind, usize), usize>,
    /// Lines where a Word page starts (page 1 aside).
    page_lines: Vec<usize>,
}

impl Builder<'_> {
    /// Drop the lines laid out for a closed section's body. Its blocks stay
    /// (same index and text) with an empty line range at the heading, and the
    /// heading's last line gets `  ⋯ N lines`.
    fn hide(&mut self, f: Hidden) {
        let removed = self.out.lines.len() - f.lines;
        self.out.lines.truncate(f.lines);
        // A page that starts inside the closed section starts at its heading.
        let heading_line = self.out.blocks[f.heading].lines.start;
        for line in &mut self.page_lines {
            if *line >= f.lines {
                *line = heading_line;
            }
        }
        self.out.headings.truncate(f.headings);
        self.out.figures.truncate(f.figures);
        let heading = self.out.blocks[f.heading].lines.clone();
        for block in &mut self.out.blocks[f.blocks..] {
            block.hidden = true;
            block.lines = heading.start..heading.start;
        }
        for line in &mut self.out.element_first_line[f.element + 1..f.end] {
            *line = heading.start;
        }
        if removed == 0 {
            return;
        }
        let unit = if removed == 1 { "line" } else { "lines" };
        let suffix = format!("  ⋯ {removed} {unit}");
        let style = self.muted();
        let width = self.full;
        if let Some(v) = self.out.lines.get_mut(heading.end.saturating_sub(1)) {
            append(v, &suffix, style, width);
        }
        if f.blank {
            self.blank();
        }
    }

    /// Start on element `index`: what it stands in takes columns at its left.
    fn enter(&mut self, doc: &Document, index: usize) {
        let none = Vec::new();
        let of = |i: usize| doc.extra.frames.get(&i).unwrap_or(&none);
        let frames = of(index);
        if frames.is_empty() {
            return;
        }
        // A picture is drawn over its whole width.
        if matches!(doc.elements[index], DocumentElement::Image { .. }) {
            return;
        }
        let shown: Vec<(String, Style)> = frames.iter().map(|f| self.frame(f)).collect();
        let taken: usize = shown.iter().map(|(s, _)| s.width()).sum();
        // Too deep for the window: the text matters more.
        if taken + 10 > self.full as usize {
            return;
        }
        self.frames_below = frames
            .iter()
            .zip(of(index + 1))
            .take_while(|(a, b)| a == b)
            .count();
        self.frames = shown;
        self.width = self.full - taken as u16;
    }

    fn leave(&mut self) {
        self.frames.clear();
        self.frames_below = 0;
        self.width = self.full;
    }

    fn frame(&self, frame: &Frame) -> (String, Style) {
        match frame {
            Frame::Quote => ("▎ ".into(), self.faint()),
            Frame::Callout(kind) => ("▎ ".into(), self.style(self.callout_color(kind))),
            Frame::Indent(n) => (" ".repeat(*n as usize), Style::default()),
        }
    }

    fn style(&self, color: Color) -> Style {
        if self.color {
            Style::default().fg(color)
        } else {
            Style::default()
        }
    }

    fn accent(&self) -> Style {
        self.style(self.opts.background.accent())
    }

    fn muted(&self) -> Style {
        self.style(self.opts.background.muted())
    }

    fn faint(&self) -> Style {
        self.style(self.opts.background.faint())
    }

    fn line(&self) -> LineBuilder {
        LineBuilder::new(self.width)
    }

    /// The separator after an element; frames that go on stand beside it.
    fn blank(&mut self) {
        let mut v = self.line().finish(LineKind::Blank, None);
        frame_line(&mut v, &self.frames[..self.frames_below]);
        self.out.lines.push(v);
    }

    fn push(&mut self, lb: LineBuilder, kind: LineKind, block: Option<usize>) {
        let mut v = lb.finish(kind, block);
        frame_line(&mut v, &self.frames);
        self.out.lines.push(v);
    }

    fn begin_block(
        &mut self,
        element: usize,
        kind: BlockKind,
        text: String,
        para_start: bool,
    ) -> usize {
        let start = self.out.lines.len();
        let chars: Vec<char> = text.chars().collect();
        self.out.blocks.push(Block {
            element,
            kind,
            len: chars.len(),
            chars,
            text,
            lines: start..start,
            para_start,
            equation: matches!(kind, BlockKind::Equation),
            source: None,
            hidden: false,
            number: 0,
        });
        self.out.blocks.len() - 1
    }

    fn end_block(&mut self, id: usize) {
        self.out.blocks[id].lines.end = self.out.lines.len();
    }

    fn element(&mut self, index: usize, element: &DocumentElement) {
        match element {
            DocumentElement::Heading {
                level,
                text,
                number,
                comments,
                page_break,
            } => {
                if *page_break {
                    self.page_lines.push(self.out.lines.len());
                }
                let runs = self.titles.get(&index);
                self.heading(index, *level, text, number.as_deref(), comments, runs)
            }
            DocumentElement::Paragraph { runs } => self.paragraph(index, runs),
            DocumentElement::List { items, ordered } => self.list(index, items, *ordered),
            DocumentElement::Table { table } => self.table(index, table),
            DocumentElement::Image {
                description,
                image_path,
                ..
            } => self.figure(index, description, image_path.is_some()),
            DocumentElement::Equation { latex, .. } => self.equation(index, latex),
            DocumentElement::CodeBlock {
                text,
                language,
                tokens,
            } => self.code(index, text, language.as_deref(), tokens),
            DocumentElement::Fold {
                kind, title, len, ..
            } => self.fold(index, kind, title, *len),
            DocumentElement::TextBox { lines } => self.text_box(index, lines),
            DocumentElement::PageBreak => {
                let mut lb = self.line();
                let style = self.faint();
                lb.push(&"─".repeat(self.width as usize), style, None);
                self.push(lb, LineKind::Rule, None);
                self.blank();
            }
        }
    }

    /// Lines for wrapped graphemes, each starting with `first` (first line) or
    /// `rest` (continuation lines) as decoration.
    fn wrapped(&mut self, gs: &[Grapheme], block: usize, first: (&str, Style), rest: &str) {
        let indent = first.0.width().max(rest.width()) as u16;
        let avail = self.width.saturating_sub(indent).max(1) as usize;
        for (n, line) in wrap(gs, avail).into_iter().enumerate() {
            let mut lb = self.line();
            if n == 0 {
                lb.push(first.0, first.1, None);
            } else {
                lb.push(rest, Style::default(), None);
            }
            for i in line {
                let g = &gs[i];
                lb.push_grapheme(g.s, g.style, Some(g.ch));
            }
            self.push(lb, LineKind::Text, Some(block));
        }
    }

    fn heading(
        &mut self,
        index: usize,
        level: u8,
        text: &str,
        number: Option<&str>,
        comments: &[usize],
        runs: Option<&Vec<FormattedRun>>,
    ) {
        let style = match level {
            1 | 2 => self.accent(),
            3 => Style::default(),
            _ => Style::default().add_modifier(Modifier::ITALIC),
        };
        let style = style.add_modifier(Modifier::BOLD);
        let runs = runs.map(|runs| self.read(runs));
        let title = match (number, &runs) {
            (Some(n), _) => format!("{n} {text}"),
            (None, Some(runs)) => text_of(runs),
            (None, None) => text.to_string(),
        };
        let line = self.out.lines.len();
        let block = self.begin_block(index, BlockKind::Heading(level), title.clone(), true);
        self.out.blocks[block].number = number.map_or(0, |n| n.chars().count() + 1);
        // A comment on the heading covers the whole title.
        let mut style = style;
        if !comments.is_empty() {
            let run = FormattedRun {
                text: title.clone(),
                meta: crate::document::RunMeta {
                    comments: comments.to_vec(),
                    ..crate::document::RunMeta::default()
                },
                ..FormattedRun::default()
            };
            self.anchors(block, std::slice::from_ref(&run));
            if self.color {
                style = style.bg(self.opts.background.comment());
            }
        }
        let gs = self.title_graphemes(block, &title, runs.as_deref(), style);
        self.wrapped(&gs, block, ("", style), "");
        self.end_block(block);
        if level == 1 && !self.opts.folds.contains(&index) {
            let mut lb = self.line();
            lb.push(&"─".repeat(self.width as usize), self.faint(), None);
            self.push(lb, LineKind::Rule, None);
        }
        self.out.headings.push(HeadingRef {
            line,
            level,
            title,
            element: index,
            block,
        });
    }

    /// A heading's or a fold's first line in `style`: its runs, where it has
    /// any, keep the looks of their links and citations.
    fn title_graphemes<'t>(
        &mut self,
        block: usize,
        title: &'t str,
        runs: Option<&'t [FormattedRun]>,
        style: Style,
    ) -> Vec<Grapheme<'t>> {
        let Some(runs) = runs else {
            return plain_graphemes(title, style);
        };
        self.anchors(block, runs);
        let mut gs = graphemes(runs, self.color, self.opts.background);
        for g in &mut gs {
            g.style = style.patch(g.style);
        }
        gs
    }

    /// Record the anchors of `runs`, the text of `block`.
    fn anchors(&mut self, block: usize, runs: &[FormattedRun]) {
        self.anchors_from(block, 0, runs);
    }

    /// Anchors for `runs` whose text starts at character `ch` of the block.
    fn anchors_from(&mut self, block: usize, mut ch: usize, runs: &[FormattedRun]) {
        for run in runs {
            let len = run.text.chars().count();
            if len == 0 {
                continue;
            }
            let start = TextPos { block, ch };
            let end = TextPos {
                block,
                ch: ch + len - 1,
            };
            ch += len;
            let m = &run.meta;
            if let Some(rev) = &m.change {
                let kind = match rev.kind {
                    RevisionKind::Insert => AnchorKind::Insert,
                    RevisionKind::Delete => AnchorKind::Delete,
                };
                let out = &mut self.out;
                let last = out
                    .anchors
                    .iter_mut()
                    .rev()
                    .find(|a| matches!(a.kind, AnchorKind::Insert | AnchorKind::Delete));
                match last {
                    Some(a)
                        if a.kind == kind
                            && a.end.block == block
                            && a.end.ch + 1 == start.ch
                            && out.changes[a.id] == *rev =>
                    {
                        a.end = end
                    }
                    _ => {
                        out.changes.push(rev.clone());
                        let id = out.changes.len() - 1;
                        out.anchors.push(Anchor {
                            kind,
                            id,
                            start,
                            end,
                        });
                    }
                }
            }
            let spans = m
                .comments
                .iter()
                .map(|&i| (AnchorKind::Comment, i))
                .chain(m.citation.map(|i| (AnchorKind::Citation, i)));
            for key in spans {
                match self.open.get(&key) {
                    Some(&a) => self.out.anchors[a].end = end,
                    None => {
                        self.open.insert(key, self.out.anchors.len());
                        self.out.anchors.push(Anchor {
                            kind: key.0,
                            id: key.1,
                            start,
                            end,
                        });
                    }
                }
            }
            if let Some(i) = m.note {
                self.out.anchors.push(Anchor {
                    kind: AnchorKind::Note,
                    id: i,
                    start,
                    end,
                });
            }
            if let Some(url) = &m.link {
                let out = &mut self.out;
                let last = out
                    .anchors
                    .iter_mut()
                    .rev()
                    .find(|a| a.kind == AnchorKind::Link);
                match last {
                    Some(a)
                        if a.end.block == block
                            && a.end.ch + 1 == start.ch
                            && out.links[a.id] == *url =>
                    {
                        a.end = end
                    }
                    _ => {
                        out.links.push(url.clone());
                        out.anchors.push(Anchor {
                            kind: AnchorKind::Link,
                            id: out.links.len() - 1,
                            start,
                            end,
                        });
                    }
                }
            }
        }
    }

    /// Note that a Word page starts at the next line, when `runs` say so.
    fn page_mark(&mut self, runs: &[FormattedRun]) {
        if runs.iter().any(|r| r.meta.page_break) {
            self.page_lines.push(self.out.lines.len());
        }
    }

    fn paragraph(&mut self, index: usize, runs: &[FormattedRun]) {
        self.page_mark(runs);
        let written = text_of(runs);
        let equation = written.contains('$') && is_equation_line(&written);
        if equation && self.numbered_equation(index, runs, &written) {
            return;
        }
        let runs = &*self.read(runs);
        let text = text_of(runs);
        let source = (equation && text != written).then_some(written);
        let block = self.begin_block(index, BlockKind::Paragraph, text, true);
        self.out.blocks[block].equation = equation;
        self.out.blocks[block].source = source;
        if runs.is_empty() {
            // Emptied by the review mode: kept as a block so indices stay put.
            self.end_block(block);
            return;
        }
        self.anchors(block, runs);
        let gs = graphemes(runs, self.color, self.opts.background);
        self.wrapped(&gs, block, ("", Style::default()), "");
        self.end_block(block);
        self.blank();
    }

    fn list(&mut self, index: usize, items: &[ListItem], ordered: bool) {
        let bullet_style = self.muted();
        // Long items read as paragraphs, so they get the air of paragraphs.
        let widths = items.iter().map(|item| text_of(&item.runs).width());
        let lines: usize = widths.map(|w| w.div_ceil(self.width as usize)).sum();
        let apart = items.len() > 1 && lines * 2 >= items.len() * 5;
        let mut shown = 0;
        for item in items {
            self.page_mark(&item.runs);
            let runs = &*self.read(&item.runs);
            let block = self.begin_block(index, BlockKind::ListItem, text_of(runs), true);
            if item.runs.is_empty() {
                // Emptied by the review mode: kept as a block so indices stay put.
                self.end_block(block);
                continue;
            }
            if apart && shown > 0 {
                self.push(self.line(), LineKind::Blank, None);
            }
            shown += 1;
            let nest = "  ".repeat(item.level as usize);
            let plain = ["• ", "◦ ", "▪ "][item.level as usize % 3];
            let bullet = format!("{nest}{}", item.bullet(shown, ordered, plain));
            self.anchors(block, runs);
            let gs = graphemes(runs, self.color, self.opts.background);
            let rest = " ".repeat(bullet.width());
            self.wrapped(&gs, block, (&bullet, bullet_style), &rest);
            self.end_block(block);
        }
        if shown > 0 {
            self.blank();
        }
    }

    /// The rows that the picture of element `index` is drawn on.
    fn picture(&mut self, index: usize, rows: u16, block: usize) {
        let figure = self.out.figures.len();
        self.out.figures.push(FigureRef {
            first_line: self.out.lines.len(),
            rows,
            x: 0,
            cols: self.width,
            element: index,
            nth: 0,
        });
        for row in 0..rows {
            let lb = self.line();
            self.push(lb, LineKind::Figure { figure, row }, Some(block));
        }
    }

    fn figure(&mut self, index: usize, description: &str, extracted: bool) {
        let caption_style = self.muted().add_modifier(Modifier::ITALIC);
        let block = self.begin_block(index, BlockKind::Figure, description.to_string(), true);
        let rows = self.opts.figure_rows.get(&index).copied();
        let rows = rows.filter(|&rows| extracted && rows > 0);
        if let Some(rows) = rows {
            self.picture(index, rows, block);
        }
        if let Some(runs) = self.titles.get(&index) {
            // The name of a drawing opens it.
            let gs = self.title_graphemes(block, description, Some(runs), caption_style);
            self.wrapped(&gs, block, ("", caption_style), "");
        } else {
            let mut lb = self.line();
            lb.push(description, caption_style, Some(0));
            let status = match extracted {
                true => " [Image available - use --images flag]",
                false => " [Image not extracted]",
            };
            if rows.is_none() {
                lb.push(status, self.muted(), None);
            }
            self.push(lb, LineKind::Text, Some(block));
        }
        self.end_block(block);
        self.blank();
    }

    /// `runs` as they are read: their maths in symbols, where it can be.
    pub(super) fn read<'r>(&self, runs: &'r [FormattedRun]) -> Cow<'r, [FormattedRun]> {
        if self.opts.latex || !runs.iter().any(|r| r.formatting.math) {
            return Cow::Borrowed(runs);
        }
        let mut out = Vec::new();
        for run in runs {
            // Two beside each other may have become one run.
            let latex = run.text.replace("$$", " ");
            let pieces = match run.formatting.math {
                true => maths::inside(&latex).and_then(maths::line),
                false => None,
            };
            let Some(pieces) = pieces else {
                out.push(run.clone());
                continue;
            };
            out.extend(pieces.into_iter().map(|(text, look)| {
                let mut formatting = run.formatting.clone();
                formatting.bold |= look.bold;
                formatting.italic |= look.italic;
                FormattedRun {
                    text,
                    formatting,
                    meta: run.meta.clone(),
                }
            }));
        }
        Cow::Owned(out)
    }

    /// A paragraph that is one equation and its number, when it takes more
    /// than one line to draw. False when it does not.
    fn numbered_equation(&mut self, index: usize, runs: &[FormattedRun], written: &str) -> bool {
        let mut maths = runs.iter().filter(|r| r.formatting.math);
        let (Some(run), None) = (maths.next(), maths.next()) else {
            return false;
        };
        if self.opts.latex || runs.iter().any(|r| !r.meta.is_empty()) {
            return false;
        }
        let Some(latex) = maths::inside(&run.text) else {
            return false;
        };
        let number = written.rsplit('$').next().unwrap_or("").trim();
        let Some(drawing) = self.drawn(latex, number).filter(|d| d.rows.len() > 1) else {
            return false;
        };
        self.drawing(index, BlockKind::Paragraph, &drawing, written);
        true
    }

    /// `latex` drawn, with `number` after it, where there is room for it.
    fn drawn(&self, latex: &str, number: &str) -> Option<maths::Drawing> {
        const APART: &str = "    ";
        let after = match number {
            "" => 0,
            number => APART.width() + number.width(),
        };
        let room = (self.width as usize).checked_sub(MATHS.width() + after)?;
        let mut drawing = maths::draw(latex, room)?;
        if !number.is_empty() {
            let row = |r: &Vec<maths::Piece>| r.iter().map(|p| p.0.width()).sum::<usize>();
            let widest = drawing.rows.iter().map(row).max().unwrap_or(0);
            let base = &mut drawing.rows[drawing.base];
            let gap = " ".repeat(widest - row(base));
            let text = format!("{gap}{APART}{number}");
            base.push((text, maths::Look::default()));
        }
        Some(drawing)
    }

    /// The lines of an equation, which `source` is the LaTeX of.
    fn drawing(&mut self, index: usize, kind: BlockKind, drawing: &maths::Drawing, source: &str) {
        let rows: Vec<String> = drawing
            .rows
            .iter()
            .map(|row| row.iter().map(|p| p.0.as_str()).collect())
            .collect();
        let block = self.begin_block(index, kind, rows.join("\n"), true);
        self.out.blocks[block].equation = true;
        self.out.blocks[block].source = Some(source.to_string());
        let icon = Style::default();
        let style = self.style(self.opts.background.equation());
        let mut ch = 0;
        for (i, row) in drawing.rows.iter().enumerate() {
            let mut lb = self.line();
            match i == drawing.base {
                true => lb.push(MATHS, icon, None),
                false => lb.push(&" ".repeat(MATHS.width()), icon, None),
            }
            for (text, look) in row {
                lb.push(text, looked(style, *look), Some(ch));
                ch += text.chars().count();
            }
            ch += 1;
            self.push(lb, LineKind::Text, Some(block));
        }
        self.end_block(block);
        self.blank();
    }

    fn equation(&mut self, index: usize, latex: &str) {
        if !self.opts.latex {
            if let Some(drawing) = self.drawn(latex, "") {
                return self.drawing(index, BlockKind::Equation, &drawing, latex);
            }
        }
        // Too wide to draw: on as many lines as it takes.
        let run = FormattedRun {
            text: format!("${latex}$"),
            formatting: TextFormatting {
                math: true,
                ..TextFormatting::default()
            },
            ..FormattedRun::default()
        };
        let runs = self.read(std::slice::from_ref(&run));
        let known = text_of(&runs) != run.text;
        let mut style = self.style(self.opts.background.equation());
        let mut text = text_of(&runs);
        if !known {
            style = style.add_modifier(Modifier::BOLD);
            text = latex.to_string();
        }
        let block = self.begin_block(index, BlockKind::Equation, text.clone(), true);
        self.out.blocks[block].source = known.then(|| latex.to_string());
        let gs = self.title_graphemes(block, &text, known.then_some(&*runs), style);
        let icon = Style::default();
        self.wrapped(&gs, block, (MATHS, icon), &" ".repeat(MATHS.width()));
        self.end_block(block);
        self.blank();
    }

    /// The picture of a diagram, which `source` is the code of.
    fn diagram_picture(&mut self, index: usize, rows: u16, source: &str) {
        const CAPTION: &str = "Diagram";
        let block = self.begin_block(index, BlockKind::Figure, CAPTION.to_string(), true);
        self.out.blocks[block].source = Some(source.to_string());
        self.picture(index, rows, block);
        let dim = self.muted();
        let mut lb = self.line();
        lb.push(CAPTION, dim, Some(0));
        self.push(lb, LineKind::Text, Some(block));
        self.end_block(block);
        self.blank();
    }

    /// A diagram drawn in `rows`, which `source` is the code of.
    fn diagram(&mut self, index: usize, rows: &[String], source: &str) {
        let block = self.begin_block(index, BlockKind::Code, rows.join("\n"), true);
        self.out.blocks[block].source = Some(source.to_string());
        let dim = self.muted();
        let bar = self.accent();
        let mut ch = 0;
        for row in rows {
            let mut lb = self.line();
            for g in row.graphemes(true) {
                let style = match mermaid::part(g) {
                    mermaid::Part::Line => dim,
                    mermaid::Part::Bar => bar,
                    mermaid::Part::Word => Style::default(),
                };
                lb.push_grapheme(g, style, Some(ch));
                ch += g.chars().count();
            }
            ch += 1;
            self.push(lb, LineKind::Text, Some(block));
        }
        self.end_block(block);
        self.blank();
    }

    /// Source code: each line as it is, cut into more when it is too long.
    fn code(
        &mut self,
        index: usize,
        text: &str,
        language: Option<&str>,
        tokens: &[(usize, Token)],
    ) {
        let dim = self.muted();
        let mut note = "";
        if self.opts.diagrams && mermaid::is_mermaid(language) {
            if let Some(&rows) = self.opts.figure_rows.get(&index) {
                return self.diagram_picture(index, rows, text);
            }
            match &*mermaid::draw(text, self.width as usize) {
                Ok(rows) => return self.diagram(index, rows, text),
                Err(mermaid::Why::Wide) => note = " · wider than the window",
                Err(mermaid::Why::Loses) => note = " · as text it would lose words",
                Err(mermaid::Why::Unknown) => {}
            }
        }
        let block = self.begin_block(index, BlockKind::Code, text.to_string(), true);
        // With colour, code stands on a fill as wide as the text.
        let width = self.width as usize;
        let (fill, air) = match self.color && width > 12 {
            true => (Style::default().bg(self.opts.background.fill()), " "),
            false => (Style::default(), ""),
        };
        let dim = dim.patch(fill);
        if let Some(language) = language {
            let mut lb = self.line();
            lb.push(air, fill, None);
            lb.push(language, dim, None);
            lb.push(note, dim, None);
            self.fill(&mut lb, fill);
            self.push(lb, LineKind::Text, Some(block));
        }
        // The tags in a note's properties are links, though not for `]u`
        // while those are closed: it would open them in every note.
        let mut linked: Vec<Range<usize>> = Vec::new();
        if let Some(runs) = self.titles.get(&index) {
            if !self.opts.folds.contains(&index.saturating_sub(1)) {
                self.anchors(block, runs);
            }
            let mut at = 0;
            for run in runs {
                let start = at;
                at += run.text.chars().count();
                if run.meta.link.is_some() {
                    linked.push(start..at);
                }
            }
        }
        // The style of each character, from the stretches.
        let mut styles = tokens
            .iter()
            .flat_map(|&(n, token)| std::iter::repeat_n(token, n));
        const MORE: &str = "↪ ";
        let width = width - 2 * air.len();
        let room = width.saturating_sub(MORE.width()).max(1);
        let mut offset = 0;
        for line in text.split('\n') {
            let mut lb = self.line();
            lb.push(air, fill, None);
            let mut used = 0;
            let mut limit = width;
            for g in line.graphemes(true) {
                let n = g.chars().count();
                let token = styles.next().unwrap_or_default();
                styles.by_ref().take(n - 1).for_each(|_| ());
                // A tab goes to the next of the stops four columns apart.
                let (g, wide) = match g {
                    "\t" => (&"    "[used % 4..], 4 - used % 4),
                    g => (g, g.width()),
                };
                if used + wide > limit && used > 0 {
                    let mut full = std::mem::replace(&mut lb, self.line());
                    self.fill(&mut full, fill);
                    lb.push(air, fill, None);
                    self.push(full, LineKind::Text, Some(block));
                    if width > MORE.width() {
                        lb.push(MORE, dim, None);
                        limit = room;
                    }
                    used = 0;
                }
                let style = match linked.iter().any(|l| l.contains(&offset)) {
                    true => fill.patch(self.accent()),
                    false => fill.patch(self.token_style(token)),
                };
                for part in g.split_inclusive(' ') {
                    lb.push_grapheme(part, style, Some(offset));
                }
                used += wide;
                offset += n;
            }
            self.fill(&mut lb, fill);
            self.push(lb, LineKind::Text, Some(block));
            styles.next();
            offset += 1;
        }
        self.end_block(block);
        self.blank();
    }

    /// The rest of a line of code in `fill`, when that is a colour.
    fn fill(&self, lb: &mut LineBuilder, fill: Style) {
        if fill.bg.is_some() {
            lb.pad_to(self.width, fill);
        }
    }

    /// Code in the terminal's own colours, which suit its background.
    fn token_style(&self, token: Token) -> Style {
        match token {
            Token::Plain => Style::default(),
            Token::Comment => self.muted().add_modifier(Modifier::ITALIC),
            Token::String => self.style(Color::Green),
            Token::Number => self.style(Color::Cyan),
            Token::Keyword => self.style(Color::Magenta),
            Token::Function => self.style(Color::Blue),
            Token::Type => self.style(Color::Yellow),
            Token::Name => self.style(Color::Red),
        }
    }

    /// The colour of a callout's bar and title, as Obsidian groups its kinds.
    fn callout_color(&self, kind: &str) -> Color {
        match kind.to_lowercase().as_str() {
            "tip" | "hint" | "important" | "abstract" | "summary" | "tldr" => Color::Cyan,
            "success" | "check" | "done" => Color::Green,
            "question" | "help" | "faq" | "warning" | "caution" | "attention" => Color::Yellow,
            "failure" | "fail" | "missing" | "danger" | "error" | "bug" => Color::Red,
            "example" => Color::Magenta,
            "quote" | "cite" | "properties" | "embed" => self.opts.background.muted(),
            _ => self.opts.background.accent(),
        }
    }

    /// The first line of a callout, `<details>` or the properties.
    fn fold(&mut self, index: usize, kind: &str, title: &str, len: usize) {
        let closed = self.opts.folds.contains(&index);
        let marker = match (len, closed) {
            (0, _) => "",
            (_, true) => "▸ ",
            (_, false) => "▾ ",
        };
        let style = self
            .style(self.callout_color(kind))
            .add_modifier(Modifier::BOLD);
        let runs = self.titles.get(&index).map(|runs| self.read(runs));
        let title = match &runs {
            Some(runs) => text_of(runs),
            None => title.to_string(),
        };
        let block = self.begin_block(index, BlockKind::Fold, title.clone(), true);
        let gs = self.title_graphemes(block, &title, runs.as_deref(), style);
        self.wrapped(&gs, block, (marker, style), "  ");
        self.end_block(block);
        if len == 0 {
            self.blank();
        }
    }

    fn text_box(&mut self, index: usize, lines: &[String]) {
        let border = self.faint();
        let block = self.begin_block(index, BlockKind::TextBox, lines.join("\n"), true);
        let inner = (self.width as usize).saturating_sub(4);
        let bar = "─".repeat((self.width as usize).saturating_sub(2));

        let mut lb = self.line();
        lb.push(&format!("┌{bar}┐"), border, None);
        self.push(lb, LineKind::Text, Some(block));

        let mut offset = 0;
        for line in lines {
            let (shown, _) = truncate_to_width(line, inner);
            let mut lb = self.line();
            lb.push("│ ", border, None);
            lb.push(shown, Style::default(), Some(offset));
            lb.pad_to((inner + 2) as u16, border);
            lb.push(" │", border, None);
            self.push(lb, LineKind::Text, Some(block));
            offset += line.chars().count() + 1;
        }

        let mut lb = self.line();
        lb.push(&format!("└{bar}┘"), border, None);
        self.push(lb, LineKind::Text, Some(block));
        self.end_block(block);
        self.blank();
    }
}

/// `style` with the look of a letter in maths.
fn looked(mut style: Style, look: maths::Look) -> Style {
    if look.bold {
        style = style.add_modifier(Modifier::BOLD);
    }
    if look.italic {
        style = style.add_modifier(Modifier::ITALIC);
    }
    style
}

pub(super) fn text_of(runs: &[FormattedRun]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

/// Put `frames` left of a finished line.
fn frame_line(v: &mut VLine, frames: &[(String, Style)]) {
    let width: usize = frames.iter().map(|(s, _)| s.width()).sum();
    if width == 0 || matches!(v.kind, LineKind::Figure { .. }) {
        return;
    }
    let spans = frames
        .iter()
        .map(|(s, style)| Span::styled(s.clone(), *style));
    v.spans.splice(0..0, spans);
    for cell in &mut v.cells {
        cell.col += width as u16;
    }
}

/// Append decoration (cells without source) to a finished line, with the
/// [`LineBuilder`] rules: graphemes past `limit` columns are dropped and
/// trailing spaces get no cells.
fn append(v: &mut VLine, text: &str, style: Style, limit: u16) {
    let mut col: u16 = v
        .spans
        .iter()
        .flat_map(|s| s.content.graphemes(true))
        .map(|g| g.width().min(u8::MAX as usize) as u16)
        .sum();
    for g in text.graphemes(true) {
        let width = g.width().min(u8::MAX as usize) as u16;
        if col + width > limit {
            continue;
        }
        v.cells.push(Cell {
            col,
            width: width as u8,
            ch: None,
            c: g.chars().next().unwrap_or(' '),
        });
        col += width;
        match v.spans.last_mut() {
            Some(last) if last.style == style => last.content.to_mut().push_str(g),
            _ => v.spans.push(Span::styled(g.to_string(), style)),
        }
    }
    while matches!(v.cells.last(), Some(c) if c.ch.is_none() && c.c == ' ') {
        v.cells.pop();
    }
}

/// The longest prefix of `s` that fits in `width` columns. When `s` is wider,
/// the prefix leaves one column for an ellipsis and the flag is true.
fn truncate_to_width(s: &str, width: usize) -> (&str, bool) {
    if s.width() <= width {
        return (s, false);
    }
    let limit = width.saturating_sub(1);
    let mut used = 0;
    let mut end = 0;
    for (i, g) in s.grapheme_indices(true) {
        let w = g.width();
        if used + w > limit {
            break;
        }
        used += w;
        end = i + g.len();
    }
    (&s[..end], width > 0)
}

#[cfg(test)]
mod tests {
    use super::truncate_to_width;

    #[test]
    fn truncation_respects_display_width() {
        assert_eq!(truncate_to_width("abc", 5), ("abc", false));
        assert_eq!(truncate_to_width("abcdef", 4), ("abc", true));
        assert_eq!(truncate_to_width("古地磁学", 5), ("古地", true));
        assert_eq!(truncate_to_width("abc", 0), ("", false));
    }
}

#[cfg(test)]
mod anchor_tests {
    use super::*;
    use crate::document::{Revision, RunMeta};
    use crate::layout::test_util::*;

    fn meta_run(text: &str, meta: RunMeta) -> FormattedRun {
        FormattedRun { meta, ..run(text) }
    }

    fn ins(author: &str) -> RunMeta {
        RunMeta {
            change: Some(Revision {
                kind: RevisionKind::Insert,
                author: author.into(),
                date: String::new(),
            }),
            ..RunMeta::default()
        }
    }

    fn tp(block: usize, ch: usize) -> TextPos {
        TextPos { block, ch }
    }

    fn math(latex: &str) -> FormattedRun {
        let mut run = run(&format!("${latex}$"));
        run.formatting.math = true;
        run
    }

    fn shown(l: &DocLayout) -> Vec<String> {
        let text = |v: &VLine| line_text(v).trim_end().to_string();
        l.lines.iter().map(text).collect()
    }

    #[test]
    fn maths_in_text_is_read_as_symbols() {
        let runs = vec![run("where "), math(r"\omega^2"), run(" costs $5 and $6")];
        let d = doc(vec![DocumentElement::Paragraph { runs }]);
        let l = DocLayout::build(&d, 60, &opts());
        assert_eq!(shown(&l)[0], "where ω² costs $5 and $6");
        assert_eq!(l.blocks[0].text, "where ω² costs $5 and $6");
        // What is not known, or everything when asked, stays as it is.
        let unknown = vec![math(r"\unheard x")];
        let l = DocLayout::build(
            &doc(vec![DocumentElement::Paragraph { runs: unknown }]),
            60,
            &opts(),
        );
        assert_eq!(shown(&l)[0], r"$\unheard x$");
        let latex = LayoutOptions {
            latex: true,
            ..opts()
        };
        let l = DocLayout::build(&d, 60, &latex);
        assert_eq!(shown(&l)[0], r"where $\omega^2$ costs $5 and $6");
    }

    #[test]
    fn equations_are_drawn_and_copied_as_latex() {
        let latex = r"x = \frac{a}{b}";
        let numbered = vec![run("\t"), math(latex), run("\t(1)")];
        let d = doc(vec![
            DocumentElement::Equation {
                latex: latex.into(),
                fallback: String::new(),
            },
            DocumentElement::Paragraph { runs: numbered },
        ]);
        let l = DocLayout::build(&d, 40, &opts());
        let lines = shown(&l);
        assert_eq!(lines[..3], ["         a", "    x = ───", "         b"]);
        assert_eq!(lines[5], "    x = ───    (1)");
        for (block, source) in [(0, latex.to_string()), (1, format!("\t${latex}$\t(1)"))] {
            let b = &l.blocks[block];
            assert!(b.equation);
            let at = |ch| TextPos { block, ch };
            assert_eq!(
                crate::reader::select::text(&l, at(0), at(b.len - 1)),
                source
            );
            // Every character on screen is where the text says.
            for line in &l.lines[b.lines.clone()] {
                for cell in line.cells.iter().filter(|c| c.ch.is_some()) {
                    assert_eq!(b.chars[cell.ch.unwrap()], cell.c);
                }
            }
        }
        // Too narrow to draw: in symbols, then on more lines.
        let l = DocLayout::build(&d, 9, &opts());
        assert_eq!(shown(&l)[..2], ["    x =", "    a/b"]);
    }

    #[test]
    fn anchors_follow_runs_and_merge_changes() {
        let comment = RunMeta {
            comments: vec![0],
            ..RunMeta::default()
        };
        let d = doc(vec![
            DocumentElement::Paragraph {
                runs: vec![
                    run("ab"),
                    meta_run("cd", ins("A")),
                    meta_run("ef", ins("A")),
                    meta_run("gh", ins("B")),
                    meta_run("ij", comment.clone()),
                ],
            },
            DocumentElement::Paragraph {
                runs: vec![meta_run("kl", comment), run("mn")],
            },
        ]);
        let l = DocLayout::build(&d, 40, &LayoutOptions::default());
        let got: Vec<_> = l.anchors.iter().map(|a| (a.kind, a.start, a.end)).collect();
        assert_eq!(
            got,
            vec![
                // Adjacent runs of one revision are one change.
                (AnchorKind::Insert, tp(0, 2), tp(0, 5)),
                (AnchorKind::Insert, tp(0, 6), tp(0, 7)),
                // A comment spans paragraphs.
                (AnchorKind::Comment, tp(0, 8), tp(1, 1)),
            ]
        );
        assert_eq!(l.changes.len(), 2);
        assert_eq!(l.changes[1].author, "B");
    }

    #[test]
    fn notes_links_and_citations_are_anchors() {
        let d = doc(vec![DocumentElement::Paragraph {
            runs: vec![
                meta_run(
                    "site",
                    RunMeta {
                        link: Some("https://x.org".into()),
                        ..crate::document::RunMeta::default()
                    },
                ),
                meta_run(
                    "¹",
                    RunMeta {
                        note: Some(0),
                        ..crate::document::RunMeta::default()
                    },
                ),
                meta_run(
                    "(Doe, 2020)",
                    RunMeta {
                        citation: Some(3),
                        ..crate::document::RunMeta::default()
                    },
                ),
            ],
        }]);
        let l = DocLayout::build(&d, 40, &LayoutOptions::default());
        let kinds: Vec<_> = l.anchors.iter().map(|a| (a.kind, a.id)).collect();
        assert_eq!(
            kinds,
            vec![
                (AnchorKind::Link, 0),
                (AnchorKind::Note, 0),
                (AnchorKind::Citation, 3)
            ]
        );
        assert_eq!(l.links, vec!["https://x.org".to_string()]);
        assert_eq!(l.anchors[2].end, tp(0, 15));
    }

    #[test]
    fn emptied_blocks_draw_nothing_but_keep_their_index() {
        use crate::layout::test_util::para;
        let d = doc(vec![
            para("one"),
            DocumentElement::Paragraph { runs: vec![] },
            DocumentElement::List {
                items: vec![
                    crate::document::ListItem {
                        runs: vec![],
                        level: 0,
                        ..Default::default()
                    },
                    crate::document::ListItem {
                        runs: vec![run("kept")],
                        level: 0,
                        ..Default::default()
                    },
                ],
                ordered: true,
            },
            para("two"),
        ]);
        let l = DocLayout::build(&d, 40, &LayoutOptions::default());
        assert_eq!(l.blocks.len(), 5);
        assert!(l.blocks[1].lines.is_empty());
        assert!(l.blocks[2].lines.is_empty());
        let text: Vec<String> = l
            .lines
            .iter()
            .map(|v| {
                v.cells
                    .iter()
                    .map(|c| c.c)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect();
        assert_eq!(text, vec!["one", "", "1. kept", "", "two"]);
    }
}

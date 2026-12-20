//! Figures, tables and equations as places to jump to (`]f` `]t` `]e`) and
//! to list (the leader menu's pickers).
//!
//! A caption starts "Figure 2", "Fig. S1a", "Table A.1", "Figure 5.11",
//! "Supplementary Table 3" or "Extended Data Fig. 1", then punctuation or a
//! word that is not lower case ("Fig. 2 Location map", as Springer writes
//! it), so that "Figure 2 shows" and "Figures 2–4" are not captions. Any
//! paragraph, heading or text box can be one: some templates style captions
//! as headings.
//!
//! A figure is a picture (adjacent pictures being one figure); a table of a
//! few rows, one of them a figure caption, as some journals lay out a
//! picture and its caption; or a caption no picture takes, as in a
//! manuscript with its figures at the end. A table is a table with text in
//! it, or a caption no table takes. An entry in a list of figures or tables
//! (a caption ending in a page number, the figure captioned again further
//! on) is not one.
//!
//! Pictures and tables take the captions next to them or a block away on
//! the side where more of them have one (pictures below, tables above, when
//! even), else next to them on the other side; nearer ones first, each
//! caption going to one of them. A table may hold its caption in its first
//! row instead. A table whose caption says "continued" is the rest of the
//! one before, and is not listed.
//!
//! An equation is a display equation, or a paragraph holding nothing but
//! equations and a number: Word numbers an equation that way, which makes it
//! an inline one.

use std::cmp::Ordering;
use std::ops::Range;

use once_cell::sync::Lazy;
use regex::Regex;

use crate::layout::{BlockKind, DocLayout, TextPos};
use crate::maths;

/// One place in the document, with what to call it in a list.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub pos: TextPos,
    pub label: String,
}

static FIGURE: Lazy<Regex> = Lazy::new(|| caption_start(r"fig(?:ure|\.)?"));

static TABLE: Lazy<Regex> = Lazy::new(|| caption_start("table"));

/// "Figure 2", "Fig. S1a", "Table A.1", "Supplementary Table 3", ..., also
/// after the number of a caption styled as a heading ("1 Figure 2").
fn caption_start(word: &str) -> Regex {
    Regex::new(&format!(
        r"(?i)^\s*(?:\d+(?:\.\d+)*\s+)?(?:supp\w*\.?\s+|extended\s+data\s+)?{word}\s*(?:[a-z]\.?)?\d+(?:\.\d+)*[a-z]?"
    ))
    .unwrap()
}

/// What follows the number in a table carried over a page: "Table 1 –
/// Continued", "Table 2 (cont.)".
static CONTINUED: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^\W*(?:continued|cont\.|cont'd)").unwrap());

/// What follows the number in an entry of a list of figures: a title, then
/// a page number.
static PAGE_NUMBER: Lazy<Regex> = Lazy::new(|| Regex::new(r"\p{L}.*\s\d+\s*$").unwrap());

/// What follows the number, if `text` is a caption of `start`'s kind.
fn caption<'t>(text: &'t str, start: &Regex) -> Option<&'t str> {
    let rest = &text[start.find(text)?.end()..];
    let mut after = rest.trim_start();
    // A panel, as in "Figure 1 (A) Map": what comes after it decides.
    if let Some((_, r)) = after.strip_prefix('(').and_then(|r| r.split_once(')')) {
        after = r.trim_start();
    }
    let mut chars = after.chars();
    let is_caption = match chars.next() {
        None | Some('.' | ':' | '|') => true,
        // "Figure 1 – Map", not a range: "Figures 1–3", "Fig. S1-S5", "Fig. 1a-c".
        Some('–' | '—' | '-') => {
            let next = chars.as_str().trim_start();
            !next.starts_with(|c: char| c.is_ascii_lowercase())
                && !next
                    .trim_start_matches(|c: char| c.is_ascii_uppercase())
                    .starts_with(|c: char| c.is_ascii_digit())
        }
        // "Fig. 1 Map", not "Figure 1 shows" or "Figure 1, 2".
        Some(c) => !c.is_ascii_lowercase() && !",;)&'’".contains(c),
    };
    is_caption.then_some(rest)
}

fn caption_at(l: &DocLayout, block: usize, start: &Regex) -> bool {
    l.blocks.get(block).is_some_and(|b| {
        matches!(
            b.kind,
            BlockKind::Paragraph
                | BlockKind::Heading(_)
                | BlockKind::Caption
                | BlockKind::ListItem
                | BlockKind::TextBox
        ) && caption(&b.text, start).is_some()
    })
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Caption `b` on one line, with the line after it when the caption is only
/// a number ("Table 2", then its title).
fn label(l: &DocLayout, b: usize, start: &Regex) -> String {
    let text = &l.blocks[b].text;
    let bare = caption(text, start).is_some_and(|rest| !rest.chars().any(char::is_alphanumeric));
    match l.blocks.get(b + 1) {
        Some(next) if bare && matches!(next.kind, BlockKind::Paragraph | BlockKind::Heading(_)) => {
            one_line(&format!("{text} {}", next.text))
        }
        _ => one_line(text),
    }
}

fn at(block: usize) -> TextPos {
    TextPos { block, ch: 0 }
}

/// Runs of adjacent blocks of `kind`, of one element if `one_element`: a
/// table's rows, a figure's pictures.
fn runs(l: &DocLayout, kind: BlockKind, one_element: bool) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (b, block) in l.blocks.iter().enumerate() {
        if block.kind != kind {
            continue;
        }
        match out.last_mut() {
            Some(run)
                if run.end == b
                    && (!one_element || l.blocks[run.start].element == block.element) =>
            {
                run.end = b + 1
            }
            _ => out.push(b..b + 1),
        }
    }
    out
}

/// Fills in the captions that objects lack, `below` them when as many of
/// those have one below as above (see the module doc).
fn assign(
    l: &DocLayout,
    objects: &[Range<usize>],
    captions: &mut [Option<usize>],
    start: &Regex,
    below: bool,
) {
    // The block `d` blocks beyond `o`, below or above it.
    let beside = |o: &Range<usize>, below: bool, d: usize| match below {
        true => o.end + d,
        false => o.start.wrapping_sub(d + 1),
    };
    let captioned = |below: bool| {
        let lacking = objects
            .iter()
            .zip(captions.iter())
            .filter(|(_, c)| c.is_none());
        lacking
            .filter(|(o, _)| (0..2).any(|d| caption_at(l, beside(o, below, d), start)))
            .count()
    };
    let below = match captioned(true).cmp(&captioned(false)) {
        Ordering::Equal => below,
        more => more == Ordering::Greater,
    };
    for (side, d) in [(below, 0), (below, 1), (!below, 0)] {
        for (o, object) in objects.iter().enumerate() {
            let c = beside(object, side, d);
            if captions[o].is_none() && caption_at(l, c, start) && !captions.contains(&Some(c)) {
                captions[o] = Some(c);
            }
        }
    }
}

fn continued(rest: &str) -> bool {
    CONTINUED.is_match(rest)
}

/// Captions no object took, as targets of their own (see the module doc).
fn lone(l: &DocLayout, start: &Regex, taken: &[Option<usize>]) -> Vec<Target> {
    let captions: Vec<(usize, &str)> = (0..l.blocks.len())
        .filter_map(|b| Some((b, caption(&l.blocks[b].text, start)?)))
        .collect();
    let number = |&(b, rest): &(usize, &str)| {
        let text = &l.blocks[b].text;
        one_line(&text[..text.len() - rest.len()]).to_lowercase()
    };
    let listed = |i: usize| {
        PAGE_NUMBER.is_match(captions[i].1)
            && captions[i + 1..]
                .iter()
                .any(|c| number(c) == number(&captions[i]))
    };
    (0..captions.len())
        .filter(|&i| {
            let (b, rest) = captions[i];
            caption_at(l, b, start) && !taken.contains(&Some(b)) && !continued(rest) && !listed(i)
        })
        .map(|i| Target {
            pos: at(captions[i].0),
            label: label(l, captions[i].0, start),
        })
        .collect()
}

/// The caption row of a table that holds a picture and its caption.
fn figure_row(l: &DocLayout, rows: &Range<usize>) -> Option<usize> {
    if rows.len() > 3 {
        return None;
    }
    rows.clone()
        .find(|&r| caption(&l.blocks[r].text, &FIGURE).is_some())
}

/// Figures, in document order.
pub fn figures(l: &DocLayout) -> Vec<Target> {
    let pictures = runs(l, BlockKind::Figure, false);
    let mut captions = vec![None; pictures.len()];
    assign(l, &pictures, &mut captions, &FIGURE, true);
    let mut out: Vec<Target> = pictures
        .iter()
        .zip(&captions)
        .map(|(p, c)| Target {
            pos: at(p.start),
            label: match c {
                Some(c) => label(l, *c, &FIGURE),
                None if l.blocks[p.start].text.trim().is_empty() => "Figure".into(),
                None => one_line(&l.blocks[p.start].text),
            },
        })
        .collect();
    for rows in runs(l, BlockKind::TableRow, true) {
        if let Some(r) = figure_row(l, &rows) {
            out.push(Target {
                pos: at(rows.start),
                label: label(l, r, &FIGURE),
            });
        }
    }
    out.extend(lone(l, &FIGURE, &captions));
    out.sort_by_key(|t| t.pos);
    out
}

/// Tables, in document order: each table's first row, or its caption when
/// that is above it.
pub fn tables(l: &DocLayout) -> Vec<Target> {
    // Tables of nothing but equations, or of pictures the reader does not
    // show, are there for layout.
    let tables: Vec<Range<usize>> = runs(l, BlockKind::TableRow, true)
        .into_iter()
        .filter(|rows| figure_row(l, rows).is_none())
        .filter(|rows| !rows.clone().all(|r| l.blocks[r].equation))
        .collect();
    let mut captions: Vec<Option<usize>> = tables
        .iter()
        .map(|t| caption(&l.blocks[t.start].text, &TABLE).map(|_| t.start))
        .collect();
    assign(l, &tables, &mut captions, &TABLE, false);
    let mut out: Vec<Target> = tables
        .iter()
        .zip(&captions)
        .filter_map(|(t, &c)| match c {
            Some(c) if caption(&l.blocks[c].text, &TABLE).is_some_and(continued) => None,
            Some(c) => Some(Target {
                pos: at(c.min(t.start)),
                label: label(l, c, &TABLE),
            }),
            None => {
                let row = t
                    .clone()
                    .map(|r| cells(&l.blocks[r].text))
                    .find(|r| !r.is_empty());
                Some(Target {
                    pos: at(t.start),
                    label: format!("Table: {}", row.unwrap_or_default()),
                })
            }
        })
        .collect();
    out.extend(lone(l, &TABLE, &captions));
    out.sort_by_key(|t| t.pos);
    out
}

/// A table row's cells, the empty ones left out: "Sample | Age".
fn cells(row: &str) -> String {
    let cells: Vec<String> = row
        .split('\t')
        .map(one_line)
        .filter(|c| !c.is_empty())
        .collect();
    cells.join(" | ")
}

/// Display equations, in document order.
pub fn equations(l: &DocLayout) -> Vec<Target> {
    l.blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.equation && b.kind != BlockKind::TableRow)
        .map(|(b, block)| Target {
            pos: at(b),
            label: match &block.source {
                Some(latex) => maths::on_one_line(latex),
                None => one_line(&block.text),
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::DocumentElement;
    use crate::layout::test_util::{doc, heading, para, table, text_box};
    use crate::layout::LayoutOptions;

    fn figure(description: &str) -> DocumentElement {
        DocumentElement::Image {
            description: description.into(),
            width: None,
            height: None,
            relationship_id: None,
            image_path: None,
        }
    }

    fn layout(elements: Vec<DocumentElement>) -> DocLayout {
        DocLayout::build(&doc(elements), 80, &LayoutOptions::default())
    }

    fn labels(targets: &[Target]) -> Vec<&str> {
        targets.iter().map(|t| t.label.as_str()).collect()
    }

    #[test]
    fn captions_and_sentences() {
        let figures = [
            "Figure 1. Map",
            "Fig. 2: Ages",
            "FIGURE 3 | Map",
            "Fig. 1 Location map",
            "Figure 1 (A) Location map",
            "Fig.\u{a0}4 Isotopes",
            "Figure S1. Phase maps",
            "Fig. 1a: A panel",
            "Extended Data Fig. 2 | Ages",
            "Supplementary Fig. 3 Major elements",
            "Figure 5.11: Poles",
            "Figure 2 – Map",
            "Figure 3",
            "Fig. 4 δ18O values",
            "1 Figure S4. A caption styled as a numbered heading",
        ];
        for text in figures {
            assert!(caption(text, &FIGURE).is_some(), "{text}");
        }
        let sentences = [
            "Figure 1 shows the map",
            "Figure 1b shows the map",
            "Figure 6.2 shows the map",
            "Figure 1 (a) shows the map",
            "Figures 1–3 show the map",
            "Figure 1–3 show the map",
            "Figure S1–S5",
            "Fig. 1a-c) as above",
            "Figure 1, 2 and 3",
            "Figure Captions",
            "(Figure 2), which",
            "Figueiredo, F. T., 2009",
        ];
        for text in sentences {
            assert!(caption(text, &FIGURE).is_none(), "{text}");
        }
        for text in [
            "Table 2 Sample ages",
            "Supplementary Table S2. Data",
            "Table A.1: Poles",
        ] {
            assert!(caption(text, &TABLE).is_some(), "{text}");
        }
        assert!(caption("Table 1 lists the ages", &TABLE).is_none());
    }

    #[test]
    fn figures_are_pictures_and_lone_captions() {
        let l = layout(vec![
            para("Figure 1 shows the map, but this is a sentence."),
            figure("map.png"),
            para("Figure 1. A map of the craton."),
            para("Text."),
            heading(1, "Figure Captions", None),
            para("Fig. 2 Ages of the basalts"),
            text_box(&["Supplementary Figure S3 | Isotopes."]),
        ]);
        let f = figures(&l);
        assert_eq!(
            labels(&f),
            vec![
                "Figure 1. A map of the craton.",
                "Fig. 2 Ages of the basalts",
                "Supplementary Figure S3 | Isotopes."
            ]
        );
        assert_eq!(l.blocks[f[0].pos.block].kind, BlockKind::Figure);
    }

    #[test]
    fn pictures_take_the_captions_below_them() {
        let l = layout(vec![
            // Two pictures, one figure; its caption styled as a heading.
            figure("a"),
            figure("b"),
            heading(1, "Figure 1. Two panels.", None),
            figure("c"),
            para("Figure 2 One panel"),
            // The caption above is the picture above's.
            figure("d"),
            para("Text."),
            figure("e"),
            para("( )"),
            para("Figure 3. Past a label drawn on the picture."),
        ]);
        let f = figures(&l);
        assert_eq!(
            labels(&f),
            vec![
                "Figure 1. Two panels.",
                "Figure 2 One panel",
                "d",
                "Figure 3. Past a label drawn on the picture."
            ]
        );
        assert_eq!(f[0].pos.block, 0);
    }

    #[test]
    fn captions_are_on_the_side_the_document_puts_them() {
        let l = layout(vec![
            para("Figure 1. Above."),
            figure("a"),
            para("Figure 2. Above."),
            figure("b"),
        ]);
        assert_eq!(
            labels(&figures(&l)),
            vec!["Figure 1. Above.", "Figure 2. Above."]
        );

        let l = layout(vec![
            table(&[&["Sample", "Age"], &["A", "742"]]),
            para("Table 1. Below."),
            table(&[&["Unit", "Ti"], &["B", "1.2"]]),
            para("Table 2. Below."),
        ]);
        let t = tables(&l);
        assert_eq!(labels(&t), vec!["Table 1. Below.", "Table 2. Below."]);
        assert!(t
            .iter()
            .all(|t| l.blocks[t.pos.block].kind == BlockKind::TableRow));
    }

    #[test]
    fn tables_take_their_captions() {
        let l = layout(vec![
            para("Table 1. Sample ages."),
            para("Note: ages in Ma."),
            table(&[&["Sample", "Age"], &["A", "742"]]),
            para("Table 1 – Continued from previous page"),
            table(&[&["B", "750"], &["C", "760"]]),
            table(&[&["Table S2. In the first row.", ""], &["Unit", "Ti"]]),
            table(&[&["Table S2. Continued.", ""], &["Unit", "Ti"]]),
            table(&[&["", "Mean"], &["1", "2"]]),
            heading(1, "Tables", None),
            para("Table 3: Not in this file."),
            para("Table 4"),
            para("Its title"),
            table(&[&["Rock", "Age"], &["D", "800"]]),
        ]);
        let t = tables(&l);
        assert_eq!(
            labels(&t),
            vec![
                "Table 1. Sample ages.",
                "Table S2. In the first row.",
                "Table: Mean",
                "Table 3: Not in this file.",
                "Table 4 Its title"
            ]
        );
        // A table is reached at its caption above it.
        assert_eq!(t[0].pos.block, 0);
    }

    #[test]
    fn layout_tables_are_figures_or_nothing() {
        let l = layout(vec![
            // A picture (which the reader does not show) and its caption.
            table(&[&[""], &["Figure 1 A schematic of the model."]]),
            // An equation (likewise) and its number.
            table(&[&["", "(2)"]]),
            table(&[&["Unit", "Ti"]]),
        ]);
        assert_eq!(
            labels(&figures(&l)),
            vec!["Figure 1 A schematic of the model."]
        );
        assert_eq!(labels(&tables(&l)), vec!["Table: Unit | Ti"]);
    }

    #[test]
    fn a_list_of_figures_is_not_figures() {
        let l = layout(vec![
            heading(1, "List of Figures", None),
            para("Figure 1: Map of the sites 4"),
            para("Figure 2: Ages 7"),
            para("Text."),
            para("Figure 1: Map of the sites"),
            para("Figure 2: Ages"),
            para("Figure 3: Samples from site 12"),
        ]);
        assert_eq!(
            labels(&figures(&l)),
            vec![
                "Figure 1: Map of the sites",
                "Figure 2: Ages",
                "Figure 3: Samples from site 12"
            ]
        );
    }

    #[test]
    fn equations_are_display_equations_and_numbered_ones() {
        let l = layout(vec![
            DocumentElement::Equation {
                latex: "E=mc^{2}".into(),
                fallback: String::new(),
            },
            para("$a^{2}+b^{2}=c^{2}$ (2)"),
            para("where $E$ is the energy."),
            para("$5 and $10 (3)"),
        ]);
        assert_eq!(
            labels(&equations(&l)),
            vec!["E = mc²", "$a^{2}+b^{2}=c^{2}$ (2)"]
        );
    }
}

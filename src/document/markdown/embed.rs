//! `![[note]]`: the text of another note, or of a part of one, shown where it
//! is named.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use comrak::nodes::{AstNode, NodeValue};
use comrak::{parse_document, Arena};

use super::links::{slug, Breaks, Vault};
use super::{breaks, inline, options, plain, Reader};
use crate::document::models::{DocumentElement, Frame};
use crate::finder::text::is_elsewhere;

/// The kind of the callout an embedded note stands in.
pub const KIND: &str = "embed";
/// Notes in notes in notes: deeper ones are links.
const DEEPEST: usize = 4;
/// So are those after this many, or after this much text.
const MOST: usize = 100;
const LONGEST: u64 = 4 << 20;

/// What was embedded so far.
#[derive(Default)]
pub struct Embedded {
    /// The notes, and parts of notes, that are being read.
    open: Vec<(PathBuf, String)>,
    count: usize,
    bytes: u64,
}

impl Embedded {
    pub fn new(file: &Path) -> Self {
        Embedded {
            open: vec![(file.to_path_buf(), String::new())],
            ..Embedded::default()
        }
    }
}

impl Reader {
    /// Show `place` of the note at `path` (all of it when that is empty), or
    /// a link to it when it cannot be shown.
    pub(super) fn embed(&mut self, path: &Path, place: &str, name: String) {
        let mut title = plain(name.clone());
        title.meta.link = Some(format!("{}{place}", path.display()));
        let frame = Frame::Callout(KIND.into());
        let first = self.elements.len();
        let shown = self.text_to_embed(path, place).is_some_and(|text| {
            let arena = Arena::new();
            let root = parse_document(&arena, &text, &options());
            let Some(nodes) = part(root, place) else {
                return false;
            };
            self.embedded
                .open
                .push((path.to_path_buf(), place.to_string()));
            self.within(frame, |r| {
                r.add(DocumentElement::Fold {
                    kind: KIND.into(),
                    title: name,
                    len: 0,
                    closed: false,
                });
                r.titles.insert(first, vec![title.clone()]);
                r.other_file(path, &text, root, &nodes);
                r.close_fold(first);
            });
            self.embedded.open.pop();
            true
        });
        if !shown {
            self.add(DocumentElement::Paragraph { runs: vec![title] });
        }
    }

    /// The text of the note at `path`, unless it is being shown already, or
    /// there is too much of it all.
    fn text_to_embed(&mut self, path: &Path, place: &str) -> Option<String> {
        let e = &mut self.embedded;
        let open = e.open.iter().any(|(p, at)| p == path && at == place);
        if open || e.open.len() > DEEPEST || e.count >= MOST || is_elsewhere(path) {
            return None;
        }
        let bytes = path.metadata().ok()?.len();
        if e.bytes + bytes > LONGEST {
            return None;
        }
        e.count += 1;
        e.bytes += bytes;
        let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
        Some(text.trim_start_matches('\u{feff}').replace("\r\n", "\n"))
    }

    /// Read `nodes` of another file as that file means them: its own links,
    /// line breaks and footnotes.
    fn other_file<'a>(
        &mut self,
        path: &Path,
        text: &str,
        root: &'a AstNode<'a>,
        nodes: &[&'a AstNode<'a>],
    ) {
        let mut vault = Vault::of(path);
        vault.inside = true;
        let meant = match vault.breaks {
            Breaks::Meant => breaks::meant(text, root),
            _ => Default::default(),
        };
        // The footnotes that this part refers to go on from those before.
        let cited: Vec<String> = nodes
            .iter()
            .flat_map(|n| n.descendants())
            .filter_map(|n| match &n.data.borrow().value {
                NodeValue::FootnoteReference(r) => Some(r.name.clone()),
                _ => None,
            })
            .collect();
        let mut definitions = Vec::new();
        let mut numbers = HashMap::new();
        for node in root.descendants() {
            if let NodeValue::FootnoteDefinition(d) = &node.data.borrow().value {
                if cited.contains(&d.name) {
                    numbers.insert(d.name.clone(), self.numbered);
                    definitions.push((self.numbered, node));
                    self.numbered += 1;
                }
            }
        }
        let vault = std::mem::replace(&mut self.vault, vault);
        let breaks = std::mem::replace(&mut self.breaks, meant);
        let notes = std::mem::replace(&mut self.notes, numbers);
        // Links to a place in this document do not lead into the other.
        let places = std::mem::take(&mut self.places);
        for node in nodes {
            self.block(node);
        }
        for (number, node) in definitions {
            self.footnote(number, node);
        }
        self.vault = vault;
        self.breaks = breaks;
        self.notes = notes;
        self.places = places;
    }
}

/// The blocks that `place` names: all of them, those under `#heading`, or
/// `#^block` alone. The properties are left out.
fn part<'a>(root: &'a AstNode<'a>, place: &str) -> Option<Vec<&'a AstNode<'a>>> {
    let blocks = || {
        root.children()
            .filter(|n| !matches!(n.data.borrow().value, NodeValue::FrontMatter(_)))
    };
    if place.len() < 2 {
        return Some(blocks().collect());
    }
    let place = place.trim_start_matches('#');
    if let Some(id) = place.strip_prefix('^') {
        return block(root, id);
    }
    // `#Methods#Samples`: the last one is the one.
    let wanted = slug(place.rsplit('#').next().unwrap_or(place));
    let level = |n: &AstNode| match &n.data.borrow().value {
        NodeValue::Heading(h) => Some(h.level),
        _ => None,
    };
    let mut from =
        blocks().skip_while(|n| level(n).is_none() || slug(&inline::text_of(n)) != wanted);
    let top = level(from.next()?)?;
    Some(
        from.take_while(|n| level(n).is_none_or(|l| l > top))
            .collect(),
    )
}

/// The block with `^id` at its end, or on a line of its own after it.
fn block<'a>(root: &'a AstNode<'a>, id: &str) -> Option<Vec<&'a AstNode<'a>>> {
    let named = |n: &&'a AstNode<'a>| matches!(&n.data.borrow().value, NodeValue::BlockId(b) if b.name == id);
    let mark = root.descendants().find(named)?;
    let paragraph = mark.parent()?;
    if paragraph.children().count() == 1 {
        return Some(vec![paragraph.previous_sibling()?]);
    }
    // A list item with what is below it.
    match paragraph.parent() {
        Some(item)
            if matches!(
                item.data.borrow().value,
                NodeValue::Item(_) | NodeValue::TaskItem(_)
            ) =>
        {
            Some(item.children().collect())
        }
        _ => Some(vec![paragraph]),
    }
}

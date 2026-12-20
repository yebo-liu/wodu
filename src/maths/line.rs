//! Maths on one line: a/b, x², √2, ∑ₖ₌₀ⁿ.

use unicode_segmentation::UnicodeSegmentation;

use super::parse::{Accent, Grid, Node};
use super::symbols::{lowered, raised, Class};
use super::{Look, Piece};

/// Add `text` to `out`, to what has the same look where it can.
pub fn push(out: &mut Vec<Piece>, text: &str, look: Look) {
    match out.last_mut() {
        _ if text.is_empty() => {}
        Some(last) if last.1 == look => last.0.push_str(text),
        _ => out.push((text.to_string(), look)),
    }
}

pub fn text(pieces: &[Piece]) -> String {
    pieces.iter().map(|(text, _)| text.as_str()).collect()
}

/// The things of a row, each with the columns before it. In a script
/// (`tight`) only words stand apart.
pub fn spaced(nodes: &[Node], tight: bool) -> Vec<(usize, &Node)> {
    use Class::*;
    let mut out: Vec<(usize, &Node)> = Vec::new();
    let mut asked = 0;
    for node in nodes {
        match node {
            Node::Space(n) => asked += n,
            node => out.push((std::mem::take(&mut asked), node)),
        }
    }
    let things: Vec<Class> = out.iter().map(|n| ended(n.1)).collect();
    // A sign with nothing to add to is part of the number: −1.
    let classes: Vec<Class> = (0..out.len())
        .map(|i| {
            let before = i.checked_sub(1).map(|i| ended(out[i].1));
            let after = out.get(i + 1).map(|n| n.1.class());
            let alone = matches!(before, None | Some(Bin | Rel | Open | Punct | Op | Func))
                || matches!(after, None | Some(Rel | Close | Punct));
            match out[i].1.class() {
                Bin if alone => Open,
                class => class,
            }
        })
        .collect();
    for (i, (space, node)) in out.iter_mut().enumerate() {
        // 90\,^\circ is one thing.
        let script = matches!(node, Node::Script { base, .. } if base.is_empty());
        if script || (tight && *space < 2) {
            *space = 0;
        }
        let before = match i.checked_sub(1) {
            None => continue,
            Some(i) if classes[i] == Open && things[i] == Close => Close,
            Some(i) => classes[i],
        };
        let apart = match (before, classes[i]) {
            (Func, Ord | Func | Op | Inner) | (Ord | Close | Inner | Op, Func) => true,
            _ if tight => false,
            (Open | Func, _) | (_, Close | Punct) | (Rel, Rel) | (Op, Op) => false,
            (Ord | Close, Open) | (Ord | Close, Ord) => false,
            _ => true,
        };
        *space = (*space).max(usize::from(apart));
    }
    out
}

/// What `node` is to the thing after it: brackets are closed there.
fn ended(node: &Node) -> Class {
    match node {
        Node::Fence(..) => Class::Close,
        Node::Script { base, .. } => ended(base),
        node => node.class(),
    }
}

/// `node` on one line; `tight` in a script.
pub fn pieces(node: &Node, tight: bool) -> Option<Vec<Piece>> {
    let plain = Look::default();
    let mut out = Vec::new();
    match node {
        Node::Symbol { text, look, .. } => push(&mut out, text, *look),
        Node::Row(nodes) => {
            let mut written_out = false;
            for (space, node) in spaced(nodes, tight) {
                push(&mut out, &" ".repeat(space), plain);
                let next = pieces(node, tight)?;
                // A script written out would run into a word after it.
                let runs_on = std::mem::take(&mut written_out)
                    && text(&out).ends_with(char::is_alphanumeric)
                    && text(&next).starts_with(char::is_alphanumeric);
                if runs_on {
                    push(&mut out, " ", plain);
                }
                written_out =
                    matches!(node, Node::Script { .. }) && text(&next).contains(['_', '^']);
                for (text, look) in next {
                    push(&mut out, &text, look);
                }
            }
        }
        Node::Space(_) => {}
        Node::Fraction(a, b) => {
            let (a, b) = (grouped(a, false)?, grouped(b, true)?);
            out = a;
            push(&mut out, "/", plain);
            out.extend(b);
        }
        Node::Choose(a, b) => {
            push(&mut out, "(", plain);
            out.extend(pieces(a, false)?);
            push(&mut out, " choose ", plain);
            out.extend(pieces(b, false)?);
            push(&mut out, ")", plain);
        }
        Node::Root { degree, of } => {
            push(&mut out, &root_sign(degree)?, plain);
            out.extend(under_root(of)?);
        }
        Node::Script { base, sub, sup, .. } => {
            out = match &**base {
                base @ (Node::Symbol { .. } | Node::Row(_)) => pieces(base, tight)?,
                base => grouped(base, false)?,
            };
            let mut small = Vec::new();
            let mut written_out = Vec::new();
            for (script, letters, sign) in
                [(sub, lowered as fn(&str) -> _, "_"), (sup, raised, "^")]
            {
                let Some(script) = script else { continue };
                let words = pieces(script, true)?;
                match letters(&text(&words)) {
                    Some(letters) => push(&mut small, &letters, plain),
                    None => written_out.push((sign, words)),
                }
            }
            // ω²_AB: the 2 is not of B.
            out.extend(small);
            for (sign, words) in written_out {
                let word = text(&words).chars().all(char::is_alphabetic);
                let (open, close) = if word { ("", "") } else { ("(", ")") };
                push(&mut out, sign, plain);
                push(&mut out, open, plain);
                for (text, look) in words {
                    push(&mut out, &text, look);
                }
                push(&mut out, close, plain);
            }
        }
        Node::Fence(open, of, close) => {
            push(&mut out, open, plain);
            out.extend(pieces(of, tight)?);
            push(&mut out, close, plain);
        }
        Node::Grid {
            rows,
            kind: Grid::Matrix,
        } => {
            for (r, row) in rows.iter().enumerate() {
                for (c, cell) in row.iter().enumerate() {
                    let sign = match (r, c) {
                        (0, 0) => "",
                        (_, 0) => "; ",
                        _ => ", ",
                    };
                    push(&mut out, sign, plain);
                    out.extend(pieces(cell, tight)?);
                }
            }
        }
        Node::Grid { .. } | Node::Brace { .. } => return None,
        Node::Accent(accent, of) => out = accented(*accent, pieces(of, tight)?)?,
        Node::Boxed(of) => out = pieces(of, tight)?,
    }
    Some(out)
}

/// Letters with a mark on each; None for a mark over more than one, which
/// means something else.
pub fn accented(accent: Accent, of: Vec<Piece>) -> Option<Vec<Piece>> {
    let mark = match accent {
        Accent::Mark(mark) => {
            if text(&of).graphemes(true).count() != 1 {
                return None;
            }
            mark
        }
        // One made for a single letter, where it is.
        Accent::Over if text(&of).graphemes(true).count() == 1 => '\u{304}',
        Accent::Over => '\u{305}',
        Accent::Under => '\u{332}',
    };
    let marked = |text: String| {
        text.graphemes(true)
            .flat_map(|g| g.chars().chain([mark]))
            .collect()
    };
    Some(
        of.into_iter()
            .map(|(text, look)| (marked(text), look))
            .collect(),
    )
}

/// Whether `node` is one letter, number or name.
fn one(node: &Node) -> bool {
    match node {
        Node::Symbol { .. } | Node::Fence(..) | Node::Choose(..) => true,
        Node::Accent(_, of) => one(of),
        Node::Row(nodes) => nodes.len() == 1 && one(&nodes[0]),
        _ => false,
    }
}

/// "√", or "∛" and the like.
pub fn root_sign(degree: &Option<Box<Node>>) -> Option<String> {
    let degree = match degree {
        Some(degree) => text(&pieces(degree, true)?),
        None => String::new(),
    };
    Some(match degree.as_str() {
        "" | "2" => "√".to_string(),
        "3" => "∛".to_string(),
        "4" => "∜".to_string(),
        other => format!("{}√", raised(other)?),
    })
}

/// What follows "√": √(x²) is not √x².
pub fn under_root(of: &Node) -> Option<Vec<Piece>> {
    match of {
        Node::Script { .. } => {
            let mut out = vec![("(".to_string(), Look::default())];
            out.extend(pieces(of, false)?);
            push(&mut out, ")", Look::default());
            Some(out)
        }
        of => grouped(of, true),
    }
}

/// `node` in brackets where it would be read wrong without: (a + b)/2. What
/// is `after` a sign needs them for more than one thing: 1/(2a), √(ab).
pub fn grouped(node: &Node, after: bool) -> Option<Vec<Piece>> {
    let inner = pieces(node, false)?;
    let written = text(&inner);
    let bare = match node {
        Node::Script { base, .. } => one(base) && !written.contains(['^', '_']),
        Node::Row(nodes) => {
            let things = nodes.iter().filter(|n| !matches!(n, Node::Space(_)));
            let open = matches!(
                nodes.first(),
                Some(Node::Symbol {
                    class: Class::Open,
                    ..
                })
            );
            // |k| has its own.
            let bars =
                |n: Option<&Node>| matches!(n, Some(Node::Symbol { text, .. }) if text == "|");
            if nodes.len() == 3 && bars(nodes.first()) && bars(nodes.last()) {
                return Some(inner);
            }
            !after && !open && things.clone().all(simple) && !written.contains([' ', '/'])
        }
        node => one(node),
    };
    if bare {
        return Some(inner);
    }
    let mut out = vec![("(".to_string(), Look::default())];
    out.extend(inner);
    push(&mut out, ")", Look::default());
    Some(out)
}

fn simple(node: &Node) -> bool {
    match node {
        Node::Symbol { class, .. } => matches!(class, Class::Ord | Class::Open | Class::Close),
        Node::Row(nodes) => nodes.iter().all(simple),
        Node::Script { base, .. } => simple(base),
        node => one(node),
    }
}

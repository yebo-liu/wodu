//! Maths on lines of its own: fractions with a line between their parts,
//! limits above and below a sum, brackets as tall as what they hold.

use unicode_width::UnicodeWidthStr;

use super::line::{accented, pieces, push, root_sign, spaced, text, under_root};
use super::parse::{Accent, Grid, Node};
use super::symbols::{lowered, raised, Class};
use super::{Drawing, Look, Piece};

/// A rectangle of text.
#[derive(Debug, Clone, Default)]
struct Area {
    rows: Vec<Vec<Piece>>,
    width: usize,
    /// The row in line with what is beside it.
    base: usize,
}

fn width(row: &[Piece]) -> usize {
    row.iter().map(|(text, _)| text.width()).sum()
}

fn signs(text: &str) -> Vec<Piece> {
    match text {
        "" => Vec::new(),
        text => vec![(text.to_string(), Look::default())],
    }
}

/// `row` with `before` columns before it and up to `full` in all.
fn padded(row: Vec<Piece>, before: usize, full: usize) -> Vec<Piece> {
    let after = full.saturating_sub(before + width(&row));
    let mut out = signs(&" ".repeat(before));
    out.extend(row);
    push(&mut out, &" ".repeat(after), Look::default());
    out
}

impl Area {
    fn new(row: Vec<Piece>) -> Self {
        Area {
            width: width(&row),
            rows: vec![row],
            base: 0,
        }
    }

    fn height(&self) -> usize {
        self.rows.len()
    }

    /// In the middle of `width` columns.
    fn centred(self, width: usize) -> Self {
        let before = width.saturating_sub(self.width) / 2;
        self.at(before, width)
    }

    fn at(self, before: usize, width: usize) -> Self {
        let width = width.max(before + self.width);
        Area {
            rows: self
                .rows
                .into_iter()
                .map(|row| padded(row, before, width))
                .collect(),
            width,
            base: self.base,
        }
    }

    /// Those of `areas` over each other, in the middle, in line at the base
    /// of number `main`.
    fn stacked(areas: Vec<Area>, main: usize) -> Self {
        let width = areas.iter().map(|a| a.width).max().unwrap_or(0);
        let above: usize = areas[..main].iter().map(Area::height).sum();
        let base = above + areas[main].base;
        let rows = areas.into_iter().flat_map(|a| a.centred(width).rows);
        Area {
            rows: rows.collect(),
            width,
            base,
        }
    }

    /// `next` to the right of it, `apart` columns away.
    fn join(&mut self, next: Area, apart: usize) {
        if self.rows.is_empty() {
            *self = next.at(apart, 0);
            return;
        }
        let up = next.base.saturating_sub(self.base);
        let down = (next.height() - next.base).saturating_sub(self.height() - self.base);
        let empty = || signs(&" ".repeat(self.width));
        let mut rows: Vec<Vec<Piece>> = (0..up).map(|_| empty()).collect();
        rows.append(&mut self.rows);
        rows.extend((0..down).map(|_| signs(&" ".repeat(self.width))));
        self.rows = rows;
        self.base += up;
        let top = self.base - next.base;
        let full = apart + next.width;
        let height = next.height();
        let mut next = next.rows.into_iter();
        for (i, row) in self.rows.iter_mut().enumerate() {
            let part = match (top..top + height).contains(&i) {
                true => next.next().unwrap_or_default(),
                false => Vec::new(),
            };
            for (text, look) in padded(part, apart, full) {
                push(row, &text, look);
            }
        }
        self.width += full;
    }
}

pub fn drawing(node: &Node, width: usize) -> Option<Drawing> {
    let whole = area(node, false)?;
    let area = match node {
        _ if whole.width <= width => whole,
        Node::Row(nodes) => broken(nodes, width)?,
        _ => return None,
    };
    let rows = area.rows.into_iter().map(|mut row| {
        while let Some((text, _)) = row.last_mut() {
            text.truncate(text.trim_end().len());
            if !text.is_empty() {
                break;
            }
            row.pop();
        }
        row
    });
    Some(Drawing {
        rows: rows.collect(),
        base: area.base,
    })
}

/// A row too long for `width`, on more lines: each starts with a sign, as
/// far in as two letters.
fn broken(nodes: &[Node], width: usize) -> Option<Area> {
    const INDENT: usize = 2;
    let mut lines: Vec<Area> = Vec::new();
    let mut line = Area::default();
    let mut part = Area::default();
    let things = spaced(nodes, false);
    let signed = |node: &Node| matches!(node.class(), Class::Bin | Class::Rel);
    let mut things = things.into_iter().peekable();
    let mut first_space = 0;
    while let Some((space, node)) = things.next() {
        let starts = part.rows.is_empty();
        if starts {
            first_space = space;
        }
        part.join(area(node, false)?, if starts { 0 } else { space });
        let ends = things
            .peek()
            .is_none_or(|(space, n)| *space > 0 && signed(n));
        if !ends {
            continue;
        }
        let part = std::mem::take(&mut part);
        let indent = if lines.is_empty() { 0 } else { INDENT };
        if !line.rows.is_empty() && indent + line.width + first_space + part.width > width {
            lines.push(std::mem::take(&mut line));
        }
        let indent = if lines.is_empty() { 0 } else { INDENT };
        if line.rows.is_empty() && indent + part.width > width {
            return None;
        }
        let apart = if line.rows.is_empty() { 0 } else { first_space };
        line.join(part, apart);
    }
    lines.push(line);
    let tall = lines.iter().any(|l| l.height() > 1);
    let mut out = Area::default();
    for (i, line) in lines.into_iter().enumerate() {
        if i == 0 {
            out.base = line.base;
        } else if tall {
            out.rows.push(Vec::new());
        }
        let indent = if i == 0 { 0 } else { INDENT };
        out.rows.extend(line.at(indent, 0).rows);
    }
    Some(out)
}

/// `node` drawn; `tight` in a script.
fn area(node: &Node, tight: bool) -> Option<Area> {
    Some(match node {
        Node::Symbol { .. } | Node::Space(_) => Area::new(pieces(node, tight)?),
        Node::Row(nodes) => {
            let mut out = Area::default();
            for (space, node) in spaced(nodes, tight) {
                out.join(area(node, tight)?, space);
            }
            match out.rows.is_empty() {
                true => Area::new(Vec::new()),
                false => out,
            }
        }
        Node::Fraction(..) if tight => Area::new(pieces(node, tight)?),
        Node::Fraction(a, b) => {
            let (a, b) = (area(a, false)?, area(b, false)?);
            let line = "─".repeat(a.width.max(b.width) + 2);
            Area::stacked(vec![a, Area::new(signs(&line)), b], 1)
        }
        Node::Choose(a, b) => {
            let (a, b) = (area(a, false)?, area(b, false)?);
            let gap = Area::new(Vec::new());
            fenced("(", Area::stacked(vec![a, gap, b], 1), ")")
        }
        Node::Root { degree, of } => {
            let inner = area(of, false)?;
            if inner.height() == 1 {
                let mut out = Area::new(signs(&root_sign(degree)?));
                out.join(Area::new(under_root(of)?), 0);
                return Some(out);
            }
            let sign = root_sign(degree)?;
            let before = sign.width();
            let last = inner.height() - 1;
            let mut rows = vec![signs(&format!(
                "{}┌{}",
                " ".repeat(before),
                "─".repeat(inner.width + 1)
            ))];
            for (i, row) in inner.rows.into_iter().enumerate() {
                let mut line = signs(&match i == last {
                    true => format!("{sign}│ "),
                    false => format!("{}│ ", " ".repeat(before)),
                });
                line.extend(row);
                rows.push(line);
            }
            Area {
                width: before + 2 + inner.width,
                rows,
                base: inner.base + 1,
            }
        }
        Node::Script {
            base,
            sub,
            sup,
            limits,
        } => {
            let script = |s: &Option<Box<Node>>| match s {
                Some(node) => area(node, true).map(Some),
                None => Some(None),
            };
            let (below, above) = (script(sub)?, script(sup)?);
            let of = area(base, tight)?;
            if *limits && !tight {
                let mut areas: Vec<Area> = above.into_iter().collect();
                let main = areas.len();
                areas.push(of);
                areas.extend(below);
                return Some(Area::stacked(areas, main));
            }
            scripted(of, below, above)
        }
        Node::Fence(open, of, close) => fenced(open, area(of, tight)?, close),
        Node::Grid { rows, kind } => grid(rows, *kind, tight)?,
        Node::Accent(accent, of) => {
            let of = area(of, tight)?;
            let one = (of.height() == 1)
                .then(|| accented(*accent, of.rows[0].clone()))
                .flatten();
            if let Some(row) = one {
                return Some(Area {
                    rows: vec![row],
                    ..of
                });
            }
            let mark = match accent {
                Accent::Over | Accent::Under => "─".repeat(of.width),
                Accent::Mark('\u{302}') => "^".into(),
                Accent::Mark('\u{303}') => "~".into(),
                Accent::Mark('\u{20D7}') => format!("{}→", "─".repeat(of.width - 1)),
                _ => return None,
            };
            let mark = Area::new(signs(&mark));
            match accent {
                Accent::Under => Area::stacked(vec![of, mark], 0),
                _ => Area::stacked(vec![mark, of], 1),
            }
        }
        Node::Brace { of, above } => {
            let of = area(of, tight)?;
            let width = of.width.max(3);
            let (left, right) = ((width - 3) / 2, (width - 2) / 2);
            let (l, r) = ("─".repeat(left), "─".repeat(right));
            let brace = |a, m, b| Area::new(signs(&format!("{a}{l}{m}{r}{b}")));
            match above {
                true => Area::stacked(vec![brace('╭', '┴', '╮'), of], 1),
                false => Area::stacked(vec![of, brace('╰', '┬', '╯')], 0),
            }
        }
        Node::Boxed(of) => {
            let of = area(of, tight)?;
            let line = "─".repeat(of.width + 2);
            let mut rows = vec![signs(&format!("┌{line}┐"))];
            for row in of.rows {
                let mut out = signs("│ ");
                for (text, look) in padded(row, 0, of.width) {
                    push(&mut out, &text, look);
                }
                push(&mut out, " │", Look::default());
                rows.push(out);
            }
            rows.push(signs(&format!("└{line}┘")));
            Area {
                rows,
                width: of.width + 4,
                base: of.base + 1,
            }
        }
    })
}

/// What is raised and lowered after `of`: in small letters where there are
/// such, else half a line higher or lower.
fn scripted(mut of: Area, below: Option<Area>, above: Option<Area>) -> Area {
    let small = |a: &Option<Area>, letters: fn(&str) -> Option<String>| {
        let a = a.as_ref().filter(|a| a.height() == 1)?;
        letters(&text(&a.rows[0])).map(|s| Area::new(signs(&s)))
    };
    let (sub, sup) = (small(&below, lowered), small(&above, raised));
    let all_small = sub.is_some() == below.is_some() && sup.is_some() == above.is_some();
    if of.height() == 1 && all_small {
        for script in [sub, sup].into_iter().flatten() {
            of.join(script, 0);
        }
        return of;
    }
    // In a column beside it: one ends above its first row, the other starts
    // below its last; beside something tall, they are level with those.
    let tall = of.height() > 1;
    let above = sup.filter(|_| tall).or(above);
    let below = sub.filter(|_| tall).or(below);
    let width = [&above, &below]
        .into_iter()
        .flatten()
        .map(|a| a.width)
        .max()
        .unwrap_or(0);
    let mut column: Vec<Vec<Piece>> = Vec::new();
    let mut base = of.base;
    let between = if tall { of.height() - 2 } else { 1 };
    match above {
        Some(above) => {
            base = above.height() + of.base - usize::from(tall);
            column.extend(above.at(0, width).rows);
        }
        None if tall => column.push(Vec::new()),
        None => {}
    }
    column.extend((0..between).map(|_| Vec::new()));
    if let Some(below) = below {
        column.extend(below.at(0, width).rows);
    }
    while column.len() <= base {
        column.push(Vec::new());
    }
    of.join(
        Area {
            rows: column,
            width,
            base,
        },
        0,
    );
    of
}

/// `of` between brackets as tall as it.
fn fenced(open: &str, of: Area, close: &str) -> Area {
    let side = |bracket: &str| -> Vec<Vec<Piece>> {
        let n = of.height();
        let (top, middle, end, pointed) = match bracket {
            _ if n == 1 => return vec![signs(bracket)],
            "" => return vec![Vec::new(); n],
            "(" => ("⎛", "⎜", "⎝", None),
            ")" => ("⎞", "⎟", "⎠", None),
            "[" => ("⎡", "⎢", "⎣", None),
            "]" => ("⎤", "⎥", "⎦", None),
            "⌊" => ("⎢", "⎢", "⎣", None),
            "⌋" => ("⎥", "⎥", "⎦", None),
            "⌈" => ("⎡", "⎢", "⎢", None),
            "⌉" => ("⎤", "⎥", "⎥", None),
            "{" if n == 2 => ("⎰", "", "⎱", None),
            "}" if n == 2 => ("⎱", "", "⎰", None),
            "{" => ("⎧", "⎪", "⎩", Some("⎨")),
            "}" => ("⎫", "⎪", "⎭", Some("⎬")),
            "|" => ("│", "│", "│", None),
            "‖" => ("║", "║", "║", None),
            // None as tall: one beside the middle.
            other => {
                let row = |i| {
                    if i == of.base {
                        signs(other)
                    } else {
                        signs(" ")
                    }
                };
                return (0..n).map(row).collect();
            }
        };
        (0..n)
            .map(|i| match i {
                0 => signs(top),
                _ if i == n - 1 => signs(end),
                _ if i == n / 2 => signs(pointed.unwrap_or(middle)),
                _ => signs(middle),
            })
            .collect()
    };
    let (left, right) = (side(open), side(close));
    let inside = usize::from(of.height() > 1 && !matches!(open, "(" | "["));
    let base = of.base;
    let bracket = |rows: Vec<Vec<Piece>>| Area {
        width: rows.first().map_or(0, |r| width(r)),
        rows,
        base,
    };
    let mut out = bracket(left);
    out.join(of, inside);
    out.join(bracket(right), if close.is_empty() { 0 } else { inside });
    out
}

fn grid(rows: &[Vec<Node>], kind: Grid, tight: bool) -> Option<Area> {
    let columns = rows.iter().map(Vec::len).max()?;
    let mut cells: Vec<Vec<Area>> = Vec::new();
    for row in rows {
        let mut areas = Vec::new();
        for (c, cell) in row.iter().enumerate() {
            let cell = match (kind, cell) {
                // The sign that they line up at stands apart from what is
                // before it.
                (Grid::Aligned, cell) if c % 2 == 1 => {
                    let mut nodes = vec![Node::Row(Vec::new())];
                    match cell {
                        Node::Row(more) => nodes.extend(more.iter().cloned()),
                        one => nodes.push(one.clone()),
                    }
                    Node::Row(nodes)
                }
                (_, cell) => cell.clone(),
            };
            areas.push(area(&cell, tight)?);
        }
        cells.push(areas);
    }
    let width_of = |c: usize| {
        let widths = cells.iter().filter_map(|row| row.get(c)).map(|a| a.width);
        widths.max().unwrap_or(0)
    };
    let widths: Vec<usize> = (0..columns).map(width_of).collect();
    let tall = cells.iter().flatten().any(|a| a.height() > 1);
    let mut out = Area::default();
    for (r, row) in cells.into_iter().enumerate() {
        let mut line = Area::default();
        for (c, cell) in row.into_iter().enumerate() {
            let spare = widths[c].saturating_sub(cell.width);
            let before = match kind {
                Grid::Aligned if c % 2 == 0 => spare,
                Grid::Aligned | Grid::Cases => 0,
                Grid::Matrix | Grid::Centred => spare / 2,
            };
            let apart = match kind {
                _ if c == 0 => 0,
                Grid::Aligned if c % 2 == 1 => 0,
                Grid::Aligned => 4,
                _ => 2,
            };
            line.join(cell.at(before, widths[c]), apart);
        }
        if r > 0 && tall {
            out.rows.push(Vec::new());
        }
        out.width = out.width.max(line.width);
        out.rows.extend(line.rows);
    }
    let width = out.width;
    out.rows = out.rows.into_iter().map(|r| padded(r, 0, width)).collect();
    out.base = (out.height() - 1) / 2;
    Some(out)
}

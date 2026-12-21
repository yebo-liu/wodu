//! Selections and text objects as source ranges, and the text they cover.

use crate::layout::{BlockKind, DocLayout, Pos, TextPos};
use crate::vim::{TextObject, VisualKind};

use super::text;

/// Source text from `a` to `b`, both inclusive. Blocks are joined by a blank
/// line, or by a single newline between blocks of the same element (list
/// items, table rows), so soft wraps never show up in copied text.
pub fn text(l: &DocLayout, a: TextPos, b: TextPos) -> String {
    let (a, b) = if a <= b { (a, b) } else { (b, a) };
    let mut out = String::new();
    let mut prev_element: Option<usize> = None;
    let last = b.block.min(l.blocks.len().saturating_sub(1));
    for (bi, block) in l.blocks.iter().enumerate().take(last + 1).skip(a.block) {
        if block.len == 0 {
            continue;
        }
        let start = if bi == a.block { a.ch } else { 0 };
        let end = if bi == b.block { b.ch } else { block.len - 1 }.min(block.len - 1);
        if start > end {
            continue;
        }
        if let Some(prev) = prev_element {
            out.push_str(if prev == block.element { "\n" } else { "\n\n" });
        }
        let drawn =
            (block.equation || block.kind == BlockKind::Code) && block.chars.contains(&'\n');
        let drawn = drawn || block.kind == BlockKind::Figure;
        match &block.source {
            // Part of a drawing is of no use.
            Some(source) if drawn || (start == 0 && end + 1 == block.len) => out.push_str(source),
            _ => out.extend(&block.chars[start..=end]),
        }
        prev_element = Some(block.element);
    }
    out
}

/// The source position just before `t` (end of the previous block at a block start).
pub fn before(l: &DocLayout, t: TextPos) -> TextPos {
    if t.ch > 0 {
        TextPos {
            block: t.block,
            ch: t.ch - 1,
        }
    } else if t.block > 0 {
        let block = t.block - 1;
        TextPos {
            block,
            ch: l.blocks[block].len.saturating_sub(1),
        }
    } else {
        t
    }
}

/// Source position for the start of a range at screen position `p`: like
/// `text_pos`, but a line without text maps forward to the next block.
fn start_pos(l: &DocLayout, p: Pos) -> Option<TextPos> {
    let v = l.lines.get(p.line)?;
    if v.block.is_some() {
        return Some(l.text_pos(p));
    }
    let block = l.lines[p.line..].iter().find_map(|v| v.block)?;
    Some(TextPos { block, ch: 0 })
}

/// Both positions are in one table row. Its cells stand side by side, so
/// text further down may come earlier.
pub fn in_one_row(l: &DocLayout, a: Pos, b: Pos) -> bool {
    let block = |p: Pos| l.lines.get(p.line).and_then(|v| v.block);
    let row = |i: usize| l.blocks[i].kind == crate::layout::BlockKind::TableRow;
    block(a).is_some_and(|i| row(i) && block(b) == Some(i))
}

/// The selection between `anchor` and `cursor`.
pub fn visual_range(
    l: &DocLayout,
    anchor: Pos,
    cursor: Pos,
    kind: VisualKind,
) -> Option<(TextPos, TextPos)> {
    let (a, b) = if anchor <= cursor {
        (anchor, cursor)
    } else {
        (cursor, anchor)
    };
    match kind {
        VisualKind::Line => line_range(l, a.line, b.line),
        VisualKind::Char => {
            let start = start_pos(l, a)?;
            let end = l.text_pos(b);
            if start > end && in_one_row(l, a, b) {
                // Down and to the left in a row of wrapped cells: back to an
                // earlier cell.
                return Some((end, start));
            }
            (start <= end).then_some((start, end))
        }
    }
}

/// Whole screen lines `first..=last`, as a source range.
pub fn line_range(l: &DocLayout, first: usize, last: usize) -> Option<(TextPos, TextPos)> {
    let last = last.min(l.last_line());
    let start_line = (first..=last).find(|&i| l.lines[i].block.is_some())?;
    let end_line = (first..=last).rev().find(|&i| l.lines[i].block.is_some())?;

    let sb = l.lines[start_line].block?;
    let start_ch = if start_line == l.blocks[sb].lines.start {
        0
    } else {
        min_ch(l, start_line).unwrap_or(0)
    };

    let eb = l.lines[end_line].block?;
    let block = &l.blocks[eb];
    let end_ch = if end_line + 1 >= block.lines.end {
        block.len.saturating_sub(1)
    } else {
        // Up to the char before the next line's first char, so a space dropped
        // at the wrap is included.
        min_ch(l, end_line + 1)
            .map(|c| c.saturating_sub(1))
            .or_else(|| max_ch(l, end_line))
            .unwrap_or(0)
    };
    // A closed fold's line stands for its hidden text too.
    let (eb, end_ch) = if end_line + 1 >= block.lines.end {
        let mut b = eb;
        while l.blocks.get(b + 1).is_some_and(|n| n.hidden) {
            b += 1;
        }
        (
            b,
            if b == eb {
                end_ch
            } else {
                l.blocks[b].len.saturating_sub(1)
            },
        )
    } else {
        (eb, end_ch)
    };
    Some((
        TextPos {
            block: sb,
            ch: start_ch,
        },
        TextPos {
            block: eb,
            ch: end_ch,
        },
    ))
}

fn min_ch(l: &DocLayout, line: usize) -> Option<usize> {
    l.lines[line].cells.iter().filter_map(|c| c.ch).min()
}

fn max_ch(l: &DocLayout, line: usize) -> Option<usize> {
    l.lines[line].cells.iter().filter_map(|c| c.ch).max()
}

/// The range of a text object around `at`.
pub fn object_range(l: &DocLayout, at: TextPos, obj: TextObject) -> Option<(TextPos, TextPos)> {
    match obj {
        TextObject::Word { around, big } => text::word_range(l, at, around, big),
        TextObject::Sentence { around } => text::sentence_range(l, at, around),
        TextObject::Paragraph { .. } => {
            let block = l.blocks.get(at.block)?;
            (block.len > 0).then_some((
                TextPos {
                    block: at.block,
                    ch: 0,
                },
                TextPos {
                    block: at.block,
                    ch: block.len - 1,
                },
            ))
        }
        TextObject::Quote => inside(l, at, '"', '"'),
        TextObject::Paren => inside(l, at, '(', ')'),
        TextObject::Bracket => inside(l, at, '[', ']'),
        TextObject::Brace => inside(l, at, '{', '}'),
    }
}

/// The text between the nearest `open` before `at` and the matching `close`
/// after it, within `at`'s paragraph (`gi(` and friends). Typographic quotes
/// count as `"`. None when `at` is not inside such a pair or it is empty.
fn inside(l: &DocLayout, at: TextPos, open: char, close: char) -> Option<(TextPos, TextPos)> {
    let chars = &l.blocks.get(at.block)?.chars;
    let is = |c: char, want: char| c == want || (want == '"' && matches!(c, '“' | '”'));
    let here = at.ch.min(chars.len().checked_sub(1)?);
    // Walk back to an unmatched opener, counting nested pairs.
    let mut depth = 0usize;
    let mut start = None;
    for i in (0..=here).rev() {
        let c = chars[i];
        if open != close && is(c, close) && i != here {
            depth += 1;
        } else if is(c, open) {
            if depth == 0 {
                start = Some(i);
                break;
            }
            depth -= 1;
        }
    }
    let start = start?;
    let mut depth = 0usize;
    let mut end = None;
    for (i, &c) in chars.iter().enumerate().skip(start + 1) {
        if open != close && is(c, open) {
            depth += 1;
        } else if is(c, close) {
            if depth == 0 {
                end = Some(i);
                break;
            }
            depth -= 1;
        }
    }
    let end = end?;
    (end > start + 1).then_some((
        TextPos {
            block: at.block,
            ch: start + 1,
        },
        TextPos {
            block: at.block,
            ch: end - 1,
        },
    ))
}

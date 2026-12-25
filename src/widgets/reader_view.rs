//! Paints the visible window of a [`DocLayout`]: text, search highlights and
//! the visual selection. Figures are drawn by the caller in the slots it
//! returns, because image protocols need the frame.

use unicode_width::UnicodeWidthStr;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Line,
};

use crate::layout::{Anchor, AnchorKind, DocLayout, Match, Pos, TextPos};
use crate::reader::select;
use crate::vim::VisualKind;

/// Where a figure goes on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FigureSlot {
    /// Index into `DocLayout::figures`.
    pub figure: usize,
    pub area: Rect,
    /// The figure's top is above the window: draw its lower part.
    pub clip_top: bool,
}

pub struct ReaderView<'a> {
    pub layout: &'a DocLayout,
    pub top: usize,
    /// Matches to highlight (empty when highlighting is off).
    pub matches: &'a [Match],
    /// The match under the cursor.
    pub current: Option<usize>,
    pub selection: Option<(Pos, Pos, VisualKind)>,
    /// The selected one of the reader's highlights (its anchor's id).
    pub own: Option<usize>,
    /// Jump labels: the key drawn at a screen position.
    pub labels: &'a [(Pos, char)],
    /// Dark or light terminal, for the fill behind search matches.
    pub background: crate::theme::Background,
}

const CURRENT: Style = Style::new().bg(Color::Yellow).fg(Color::Black);
const SELECTED: Style = Style::new().add_modifier(Modifier::REVERSED);
const LABEL: Style = Style::new()
    .fg(Color::Black)
    .bg(Color::Magenta)
    .add_modifier(Modifier::BOLD);

impl ReaderView<'_> {
    /// Paint into `area` and return the figure slots that are visible.
    pub fn render(&self, area: Rect, buf: &mut Buffer) -> Vec<FigureSlot> {
        let l = self.layout;
        let rows = area.height as usize;
        let end = (self.top + rows).min(l.lines.len());
        for (line, v) in l.lines.iter().enumerate().take(end).skip(self.top) {
            let y = area.y + (line - self.top) as u16;
            buf.set_line(area.x, y, &Line::from(v.spans.clone()), area.width);
            self.highlight_line(line, area.x, y, buf);
        }
        for &(pos, key) in self.labels {
            if pos.line < self.top || pos.line >= end || pos.col >= area.width {
                continue;
            }
            let (x, y) = (area.x + pos.col, area.y + (pos.line - self.top) as u16);
            // A label over the left half of a wide char blanks its right half.
            let wide = buf.cell((x, y)).is_some_and(|c| c.symbol().width() > 1);
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(key).set_style(LABEL);
            }
            if wide {
                if let Some(cell) = buf.cell_mut((x + 1, y)) {
                    cell.set_char(' ');
                }
            }
        }
        self.figure_slots(area)
    }

    fn highlight_line(&self, line: usize, x: u16, y: u16, buf: &mut Buffer) {
        let l = self.layout;
        let v = &l.lines[line];
        if let Some(block) = v.block {
            let here = |a: &&Anchor| a.start.block <= block && block <= a.end.block;
            let own = l.anchors.iter().filter(|a| a.kind == AnchorKind::Own);
            for a in own.filter(here) {
                let h = &l.own[a.id];
                let mut style = self.background.highlight(h.ink, self.own == Some(a.id));
                // One with a note is underlined.
                if !h.note.is_empty() {
                    style = style.add_modifier(Modifier::UNDERLINED);
                }
                for cell in &v.cells {
                    if cell.ch.is_some_and(|ch| a.contains(TextPos { block, ch })) {
                        paint(buf, x + cell.col, y, cell.width, style);
                    }
                }
            }
            let lo = self.matches.partition_point(|m| m.block < block);
            let hi = self.matches.partition_point(|m| m.block <= block);
            for (i, m) in self.matches[lo..hi].iter().enumerate() {
                let style = if Some(lo + i) == self.current {
                    CURRENT
                } else {
                    self.background.search_match()
                };
                for cell in &v.cells {
                    if cell.ch.is_some_and(|c| m.start <= c && c < m.end) {
                        paint(buf, x + cell.col, y, cell.width, style);
                    }
                }
            }
        }
        if let Some((a, b, kind)) = self.selection {
            if line < a.line || line > b.line {
                return;
            }
            // In a table row the cells stand side by side: what is selected
            // goes by the text, not by the screen.
            let row = v.block.filter(|&b| {
                kind == VisualKind::Char && l.blocks[b].kind == crate::layout::BlockKind::TableRow
            });
            let range = row.and_then(|_| select::visual_range(l, a, b, kind));
            for cell in &v.cells {
                let inside = match kind {
                    VisualKind::Line => true,
                    VisualKind::Char if row.is_some() => {
                        let at = row.zip(cell.ch).map(|(block, ch)| TextPos { block, ch });
                        at.zip(range).is_some_and(|(at, (s, e))| s <= at && at <= e)
                    }
                    VisualKind::Char => {
                        (line > a.line || cell.col >= a.col) && (line < b.line || cell.col <= b.col)
                    }
                };
                if inside {
                    paint(buf, x + cell.col, y, cell.width, SELECTED);
                }
            }
        }
    }

    fn figure_slots(&self, area: Rect) -> Vec<FigureSlot> {
        let l = self.layout;
        let rows = area.height as usize;
        let bottom = self.top + rows; // exclusive
        l.figures
            .iter()
            .enumerate()
            .filter_map(|(figure, f)| {
                let first = f.first_line;
                let end = first + f.rows as usize; // exclusive
                if end <= self.top || first >= bottom {
                    return None;
                }
                let start = first.max(self.top);
                let stop = end.min(bottom);
                Some(FigureSlot {
                    figure,
                    area: Rect {
                        x: area.x + f.x.min(area.width),
                        y: area.y + (start - self.top) as u16,
                        width: f.cols.min(area.width.saturating_sub(f.x)),
                        height: (stop - start) as u16,
                    },
                    clip_top: first < self.top,
                })
            })
            .collect()
    }
}

fn paint(buf: &mut Buffer, x: u16, y: u16, width: u8, style: Style) {
    for dx in 0..u16::from(width.max(1)) {
        if let Some(cell) = buf.cell_mut((x + dx, y)) {
            cell.set_style(style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_util::*;
    use crate::layout::{search, Query};

    fn row(buf: &Buffer, y: u16) -> String {
        (0..buf.area.width)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn paints_lines_from_top() {
        let d = doc(vec![para("one"), para("two"), para("three")]);
        let l = DocLayout::build(&d, 20, &opts());
        let area = Rect::new(0, 0, 20, 3);
        let mut buf = Buffer::empty(area);
        let view = ReaderView {
            layout: &l,
            top: 2,
            matches: &[],
            current: None,
            selection: None,
            own: None,
            labels: &[],
            background: Default::default(),
        };
        view.render(area, &mut buf);
        assert_eq!(row(&buf, 0), "two");
        assert_eq!(row(&buf, 1), "");
        assert_eq!(row(&buf, 2), "three");
    }

    #[test]
    fn highlights_matches_and_current() {
        let d = doc(vec![para("ab cd ab")]);
        let l = DocLayout::build(&d, 20, &opts());
        let matches = search(&l, &Query::new("ab"));
        let area = Rect::new(0, 0, 20, 2);
        let mut buf = Buffer::empty(area);
        let view = ReaderView {
            layout: &l,
            top: 0,
            matches: &matches,
            current: Some(1),
            selection: None,
            own: None,
            labels: &[],
            background: Default::default(),
        };
        view.render(area, &mut buf);
        assert_eq!(buf[(0, 0)].bg, Color::Indexed(240));
        assert_eq!(buf[(1, 0)].bg, Color::Indexed(240));
        assert_eq!(buf[(3, 0)].bg, Color::Reset);
        assert_eq!(buf[(6, 0)].bg, Color::Yellow);
    }

    #[test]
    fn char_selection_is_reversed() {
        let d = doc(vec![para("alpha beta")]);
        let l = DocLayout::build(&d, 20, &opts());
        let area = Rect::new(0, 0, 20, 1);
        let mut buf = Buffer::empty(area);
        let view = ReaderView {
            layout: &l,
            top: 0,
            matches: &[],
            current: None,
            selection: Some((
                Pos { line: 0, col: 2 },
                Pos { line: 0, col: 4 },
                VisualKind::Char,
            )),
            own: None,
            labels: &[],
            background: Default::default(),
        };
        view.render(area, &mut buf);
        let reversed: Vec<bool> = (0..6)
            .map(|x| buf[(x, 0)].modifier.contains(Modifier::REVERSED))
            .collect();
        assert_eq!(reversed, vec![false, false, true, true, true, false]);
    }

    #[test]
    fn figure_slots_clip_at_edges() {
        let d = doc(vec![para("a"), figure("Fig"), para("b")]);
        let mut o = opts();
        o.figure_rows.insert(1, 6); // figure rows are lines 2..=7
        let l = DocLayout::build(&d, 20, &o);
        let area = Rect::new(0, 0, 20, 4);
        let mut buf = Buffer::empty(area);
        let mut view = ReaderView {
            layout: &l,
            top: 4,
            matches: &[],
            current: None,
            selection: None,
            own: None,
            labels: &[],
            background: Default::default(),
        };
        let slots = view.render(area, &mut buf);
        assert_eq!(
            slots,
            vec![FigureSlot {
                figure: 0,
                area: Rect::new(0, 0, 20, 4),
                clip_top: true
            }]
        );
        view.top = 0;
        let slots = view.render(area, &mut buf);
        assert_eq!(slots[0].area, Rect::new(0, 2, 20, 2));
        assert!(!slots[0].clip_top);
    }

    #[test]
    fn labels_are_drawn_over_cells() {
        let d = doc(vec![para("abc 地图")]);
        let l = DocLayout::build(&d, 20, &opts());
        let area = Rect::new(0, 0, 20, 1);
        let mut buf = Buffer::empty(area);
        let labels = [
            (Pos { line: 0, col: 1 }, 's'),
            (Pos { line: 0, col: 4 }, 'd'),
        ];
        let view = ReaderView {
            layout: &l,
            top: 0,
            matches: &[],
            current: None,
            selection: None,
            own: None,
            labels: &labels,
            background: Default::default(),
        };
        view.render(area, &mut buf);
        assert_eq!(row(&buf, 0), "asc d 图");
        assert_eq!(buf[(1, 0)].bg, Color::Magenta);
    }
}

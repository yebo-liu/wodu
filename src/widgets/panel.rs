//! A bordered panel of `key  description` entries laid out in columns, shown
//! above the status line (which-key, `:marks`, `:set`).

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Modifier,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Widget},
};
use unicode_width::UnicodeWidthStr;

/// Space between columns.
const GAP: usize = 3;

#[derive(Debug, Clone, Default)]
pub struct Panel {
    pub title: String,
    pub entries: Vec<(String, String)>,
}

impl Panel {
    /// Width of the key column and of one whole column.
    fn column_widths(&self) -> (usize, usize) {
        let key = self
            .entries
            .iter()
            .map(|(k, _)| k.width())
            .max()
            .unwrap_or(0);
        let desc = self
            .entries
            .iter()
            .map(|(_, d)| d.width())
            .max()
            .unwrap_or(0);
        (key, key + 2 + desc)
    }

    /// Columns that fit in `width` (border included).
    fn columns(&self, width: u16) -> usize {
        let inner = (width as usize).saturating_sub(2);
        let (_, col) = self.column_widths();
        ((inner + GAP) / (col + GAP).max(1)).clamp(1, self.entries.len().max(1))
    }

    /// Rows the panel needs at `width`, border included.
    pub fn height(&self, width: u16) -> u16 {
        let cols = self.columns(width);
        (self.entries.len().div_ceil(cols) + 2) as u16
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(crate::theme::faint())
            .title(Span::styled(
                format!(" {} ", self.title),
                crate::theme::accent().add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(area);
        block.render(area, buf);
        if inner.width == 0 || inner.height == 0 {
            return;
        }
        let cols = self.columns(area.width);
        let rows = self.entries.len().div_ceil(cols);
        let (key_w, col_w) = self.column_widths();
        let key_style = crate::theme::accent().add_modifier(Modifier::BOLD);
        // Fill down each column first, like which-key.
        for (i, (key, desc)) in self.entries.iter().enumerate() {
            let (col, row) = (i / rows, i % rows);
            if row >= inner.height as usize {
                continue;
            }
            let x = inner.x as usize + col * (col_w + GAP);
            if x >= inner.right() as usize {
                continue;
            }
            let room = inner.right() - x as u16;
            let pad = " ".repeat(key_w.saturating_sub(key.width()) + 2);
            let line = Line::from(vec![
                Span::styled(key.as_str(), key_style),
                Span::raw(pad),
                Span::raw(desc.as_str()),
            ]);
            buf.set_line(x as u16, inner.y + row as u16, &line, room);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(buf: &Buffer, y: u16) -> String {
        (0..buf.area.width)
            .map(|x| buf[(x, y)].symbol().to_string())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    fn panel(n: usize) -> Panel {
        Panel {
            title: "z".into(),
            entries: (0..n)
                .map(|i| (format!("{}", (b'a' + i as u8) as char), format!("item {i}")))
                .collect(),
        }
    }

    #[test]
    fn entries_fill_columns_top_to_bottom() {
        // Column width: key 1 + 2 + "item 0" 6 = 9; 2 columns fit in 2 + 9 + 3 + 9.
        let p = panel(4);
        assert_eq!(p.columns(23), 2);
        assert_eq!(p.height(23), 4);
        let area = Rect::new(0, 0, 23, 4);
        let mut buf = Buffer::empty(area);
        p.render(area, &mut buf);
        assert_eq!(row(&buf, 0), "┌ z ──────────────────┐");
        assert_eq!(row(&buf, 1), "│a  item 0   c  item 2│");
        assert_eq!(row(&buf, 2), "│b  item 1   d  item 3│");
    }

    #[test]
    fn narrow_panel_uses_one_column() {
        let p = panel(3);
        assert_eq!(p.columns(10), 1);
        assert_eq!(p.height(10), 5);
    }
}

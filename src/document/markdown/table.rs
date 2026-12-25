//! `<table>` in Markdown, as the tables that Markdown writes itself.

use super::html::Tag;
use super::{lines_only, plain};
use crate::document::models::{FormattedRun, TableCell, TableData, TextAlignment};

/// Columns at most, and rows that one cell may cover.
const MOST: usize = 100;

#[derive(Default)]
struct Cell {
    runs: Vec<FormattedRun>,
    /// `<th>`
    head: bool,
    /// How many columns and rows it covers.
    across: usize,
    down: usize,
    alignment: TextAlignment,
}

/// A table being read. Markdown may stand between its tags, so it goes on
/// from one piece of HTML to the next.
#[derive(Default)]
pub struct Table {
    rows: Vec<Vec<Cell>>,
    /// Inside `<td>` or `<th>`.
    open: bool,
    /// Tables inside a cell of it: only their text is kept.
    inner: usize,
}

impl Table {
    /// Where the text of the cell goes, if one is open.
    pub fn cell(&mut self) -> Option<&mut Vec<FormattedRun>> {
        let cell = self.rows.last_mut()?.last_mut().filter(|_| self.open)?;
        Some(&mut cell.runs)
    }

    /// Start a new line in the open cell.
    pub fn new_line(&mut self) {
        if let Some(runs) = self.cell().filter(|runs| !runs.is_empty()) {
            runs.push(plain("\n".into()));
        }
    }

    /// A tag of the table's own. True when it ends the table.
    pub fn tag(&mut self, tag: &Tag) -> bool {
        match (tag.name.as_str(), tag.closes) {
            ("table", false) if self.open => self.inner += 1,
            ("table", true) if self.inner > 0 => self.inner -= 1,
            ("table", true) => return true,
            ("tr" | "td" | "th", closes) if self.inner > 0 => match (tag.name.as_str(), closes) {
                ("tr", _) => self.new_line(),
                (_, true) => {
                    if let Some(runs) = self.cell() {
                        runs.push(plain("  ".into()));
                    }
                }
                _ => {}
            },
            ("tr", closes) => {
                self.open = false;
                if !closes {
                    self.rows.push(Vec::new());
                }
            }
            ("td" | "th", true) => self.open = false,
            ("td" | "th", false) => {
                if self.rows.is_empty() {
                    self.rows.push(Vec::new());
                }
                let number = |key: &str| {
                    let n = tag.get(key).and_then(|n| n.trim().parse().ok());
                    n.unwrap_or(1).clamp(1, MOST)
                };
                let style = tag.get("style").unwrap_or_default().replace(' ', "");
                let aligned = |to: &str| {
                    tag.get("align").is_some_and(|a| a.eq_ignore_ascii_case(to))
                        || style.contains(&format!("text-align:{to}"))
                };
                let cell = Cell {
                    runs: Vec::new(),
                    head: tag.name == "th",
                    across: number("colspan"),
                    down: number("rowspan"),
                    alignment: match (aligned("center"), aligned("right")) {
                        (true, _) => TextAlignment::Center,
                        (_, true) => TextAlignment::Right,
                        _ => TextAlignment::Left,
                    },
                };
                if let Some(row) = self.rows.last_mut() {
                    row.push(cell);
                    self.open = true;
                }
            }
            _ => {}
        }
        false
    }

    /// The table, unless it is empty.
    pub fn done(self) -> Option<TableData> {
        let headed = self
            .rows
            .iter()
            .find(|row| !row.is_empty())
            .is_some_and(|row| row.iter().all(|c| c.head));
        let mut grid: Vec<Vec<TableCell>> = Vec::new();
        // For each column, the rows still covered from above, and how many
        // more columns that cell covers.
        let mut above: Vec<(usize, usize)> = Vec::new();
        for row in self.rows.into_iter().filter(|row| !row.is_empty()) {
            let mut cells: Vec<TableCell> = Vec::new();
            let mut row = row.into_iter();
            loop {
                let c = cells.len();
                if let Some(&(down @ 1.., across)) = above.get(c) {
                    above[c].0 = down - 1;
                    let mut cell = TableCell::new(String::new());
                    cell.joins_above = true;
                    cell.across = across;
                    cells.push(cell);
                    cells.extend((0..across).map(|_| TableCell::new(String::new())));
                    continue;
                }
                let Some(mut cell) = row.next().filter(|_| c < MOST) else {
                    // Cells from above may stand beyond the last one.
                    if above[c.min(above.len())..]
                        .iter()
                        .any(|(down, _)| *down > 0)
                    {
                        cells.push(TableCell::new(String::new()));
                        continue;
                    }
                    break;
                };
                lines_only(&mut cell.runs);
                if cell.head && !headed {
                    cell.runs.iter_mut().for_each(|r| r.formatting.bold = true);
                }
                let content = cell.runs.iter().map(|r| r.text.as_str()).collect();
                let mut made = TableCell::new(content);
                made.mark(&cell.runs);
                made.alignment = cell.alignment;
                made.across = cell.across - 1;
                if above.len() < c + cell.across {
                    above.resize(c + cell.across, (0, 0));
                }
                above[c..c + cell.across].fill((0, 0));
                above[c] = (cell.down - 1, cell.across - 1);
                cells.push(made);
                cells.extend((1..cell.across).map(|_| TableCell::new(String::new())));
            }
            grid.push(cells);
        }
        let columns = grid.iter().map(Vec::len).max()?;
        for row in &mut grid {
            row.resize_with(columns, || TableCell::new(String::new()));
        }
        let headers = match headed {
            true => grid.remove(0),
            false => Vec::new(),
        };
        Some(TableData::new(headers, grid))
    }
}

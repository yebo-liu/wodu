//! Tables. A cell too long for its column wraps inside it, so nothing is cut;
//! when columns would be too narrow to read, each row is shown as
//! `Header: value` lines instead. Pictures stand in their cells.

use super::*;

/// Columns narrower than this (when their text is longer) are not worth
/// reading: the rows are stacked instead.
const NARROW: usize = 8;
/// Between two columns.
const GAP: &str = " │ ";
/// A table with at least so many columns, none wider than `SHORT`, shows a
/// row that does not fit as several lines of columns, so far apart.
const MANY: usize = 6;
const SHORT: usize = 24;
const APART: usize = 2;

/// Widths for columns whose longest lines are `natural` wide, in `room`
/// columns without the gaps. All of them when they fit; else the short ones
/// keep theirs and the long ones share the rest. None when a column would be
/// too narrow to read.
fn widths(natural: &[usize], room: usize) -> Option<Vec<usize>> {
    if natural.iter().sum::<usize>() <= room {
        return Some(natural.to_vec());
    }
    let mut out = vec![0; natural.len()];
    let mut long: Vec<usize> = (0..natural.len()).collect();
    let mut left = room;
    loop {
        let share = left / long.len().max(1);
        let short: Vec<usize> = long
            .iter()
            .copied()
            .filter(|&i| natural[i] <= share)
            .collect();
        if short.is_empty() {
            let mut extra = left - share * long.len();
            for &i in &long {
                out[i] = share + usize::from(extra > 0);
                extra = extra.saturating_sub(1);
            }
            break;
        }
        for &i in &short {
            out[i] = natural[i];
            left -= natural[i];
        }
        long.retain(|i| !short.contains(i));
    }
    let narrow = long.iter().any(|&i| out[i] < NARROW);
    (!narrow || natural.len() == 1).then_some(out)
}

/// The width of the longest line of `s`.
fn longest_line(s: &str) -> usize {
    s.split('\n').map(UnicodeWidthStr::width).max().unwrap_or(0)
}

/// Between two pictures beside each other.
const AIR: &str = "   ";
/// In place of a picture that cannot be drawn.
const PICTURE: &str = "[picture]";

struct Cell {
    /// Where its text starts in the row's.
    at: usize,
    runs: Vec<FormattedRun>,
    alignment: TextAlignment,
    pictures: Vec<Picture>,
    /// More columns it covers (see `TableCell::across`).
    across: usize,
    joins_above: bool,
}

impl Cell {
    fn has_text(&self) -> bool {
        self.runs.iter().any(|r| !r.text.trim().is_empty())
    }
}

/// A picture in a cell.
struct Picture {
    /// Which one of the table.
    nth: usize,
    /// Columns that give it the size it has on the page; None for as many as
    /// there are.
    cols: Option<usize>,
    below_text: bool,
}

/// What a picture is on screen.
#[derive(Clone, Copy)]
enum Shown {
    /// So many columns and rows.
    Drawn(u16, u16),
    Named,
}

impl Shown {
    fn rows(self) -> usize {
        match self {
            Shown::Drawn(_, rows) => usize::from(rows),
            Shown::Named => 1,
        }
    }
}

/// One row: its text, and its cells.
struct Row {
    text: String,
    cells: Vec<Cell>,
    /// It is an equation and its number, or nothing.
    equation: bool,
}

/// The columns a picture takes on the page, where an inch holds twelve.
fn page_columns(p: &CellPicture) -> usize {
    p.width.map_or(24, |px| (px as usize / 8).max(3))
}

impl Builder<'_> {
    pub(super) fn table(&mut self, index: usize, table: &TableData) {
        if table.metadata.page_break {
            self.page_lines.push(self.out.lines.len());
        }
        let mut first_block = true;
        if let Some(title) = &table.metadata.title {
            let style = self.style(Color::Cyan).add_modifier(Modifier::BOLD);
            let block = self.begin_block(index, BlockKind::Caption, title.clone(), true);
            let gs = plain_graphemes(title, style);
            self.wrapped(&gs, block, ("", style), "");
            self.end_block(block);
            first_block = false;
        }

        let has_header = table.metadata.has_headers && !table.headers.is_empty();
        let header = has_header.then_some(&table.headers);
        let of_pictures = table.is_of_pictures();
        let full = self.width as usize;
        let all = || header.into_iter().chain(&table.rows);
        let cols = all().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            return self.blank();
        }
        let natural: Vec<usize> = (0..cols)
            .map(|c| {
                all()
                    .filter_map(|row| row.get(c))
                    // One over several columns has room in all of them.
                    .filter(|cell| cell.across == 0)
                    .map(|cell| {
                        let pictures = cell.pictures.iter().map(|p| match of_pictures {
                            true => full,
                            false => page_columns(p),
                        });
                        let widest = pictures.max().unwrap_or(0);
                        let text = match cell.content.contains('$') {
                            true => Cow::Owned(text_of(&self.read(&cell.runs()))),
                            false => Cow::Borrowed(cell.content.as_str()),
                        };
                        longest_line(&text).max(widest)
                    })
                    .max()
                    .unwrap_or(0)
                    .max(3)
            })
            .collect();
        let room = (self.width as usize).saturating_sub((cols - 1) * GAP.width());
        match widths(&natural, room.max(1)) {
            Some(widths) if of_pictures => {
                self.pictures_in_columns(index, table, &widths, first_block)
            }
            Some(widths) => self.columns(index, table, header, &widths, first_block),
            None => self.stacked(index, table, header, &natural, first_block),
        }
        self.blank();
    }

    /// `nth` counts the table's pictures; `full` draws them as wide as can be.
    fn row(&self, cells: &[TableCell], nth: &mut usize, full: bool) -> Row {
        let written: Vec<&str> = cells.iter().map(|c| c.content.as_str()).collect();
        let mut text = String::new();
        let mut at = 0;
        let mut out = Vec::new();
        for (c, cell) in cells.iter().enumerate() {
            if c > 0 {
                text.push('\t');
                at += 1;
            }
            let runs = self.read(&cell.runs()).into_owned();
            let shown = text_of(&runs);
            let pictures = cell.pictures.iter().map(|p| {
                *nth += 1;
                Picture {
                    nth: *nth - 1,
                    cols: (!full).then(|| page_columns(p)),
                    below_text: p.below_text,
                }
            });
            out.push(Cell {
                at,
                runs,
                alignment: cell.alignment,
                pictures: pictures.collect(),
                across: cell.across.min(cells.len() - 1 - c),
                joins_above: cell.joins_above,
            });
            at += shown.chars().count();
            text.push_str(&shown);
        }
        Row {
            text,
            cells: out,
            equation: is_equation_line(&written.join("\t")),
        }
    }

    /// A table of pictures: nothing between them but air.
    fn pictures_in_columns(
        &mut self,
        index: usize,
        table: &TableData,
        widths: &[usize],
        mut first_block: bool,
    ) {
        let mut nth = 0;
        for cells in std::iter::once(&table.headers).chain(&table.rows) {
            if cells.is_empty() {
                continue;
            }
            // A caption in a row of its own stays close to its picture.
            if nth > 0 && cells.iter().any(|c| !c.pictures.is_empty()) {
                self.blank();
            }
            let row = self.row(cells, &mut nth, true);
            self.row_in_columns(index, &row, widths, (AIR, false), first_block);
            first_block = false;
        }
    }

    /// Picture `p` of table `index` in `width` columns.
    fn shown(&self, index: usize, p: &Picture, width: usize) -> Shown {
        let Some(&aspect) = self.opts.cell_pictures.get(&(index, p.nth)) else {
            return Shown::Named;
        };
        let width = p.cols.map_or(width, |c| c.min(width)).max(1) as f32;
        let tallest = f32::from(self.opts.tallest.max(1));
        let rows = (width * aspect).round().clamp(1.0, tallest);
        let cols = width.min((rows / aspect).ceil().max(1.0));
        Shown::Drawn(cols as u16, rows as u16)
    }

    /// Put picture `p` on the screen `x` columns in, its top on `line`.
    fn place(&mut self, index: usize, p: &Picture, shown: Shown, x: usize, line: usize) {
        if let Shown::Drawn(cols, rows) = shown {
            self.out.figures.push(FigureRef {
                first_line: line,
                rows,
                x: x as u16,
                cols,
                element: index,
                nth: p.nth,
            });
        }
    }

    /// Rows side by side in columns `widths` wide.
    fn columns(
        &mut self,
        index: usize,
        table: &TableData,
        header: Option<&Vec<TableCell>>,
        widths: &[usize],
        mut first_block: bool,
    ) {
        let mut nth = 0;
        let second = usize::from(header.is_some() && table.has_second_header());
        if let Some(header) = header {
            for cells in std::iter::once(header).chain(&table.rows[..second]) {
                let row = self.row(cells, &mut nth, false);
                self.row_in_columns(index, &row, widths, (GAP, true), first_block);
                first_block = false;
            }
            self.rule(widths, Style::default());
        }
        let rows: Vec<Row> = table.rows[second..]
            .iter()
            .map(|r| self.row(r, &mut nth, false))
            .collect();
        // Where one row ends and the next starts only shows without help
        // when every row is one line.
        let first = self.out.lines.len();
        let mut figure = self.out.figures.len();
        for row in &rows {
            self.row_in_columns(index, row, widths, (GAP, false), first_block);
            first_block = false;
        }
        if self.out.lines.len() - first == rows.len() {
            return;
        }
        // Again, with rules between: the blocks are the same, their lines
        // move down by the rules above them, and the pictures with them.
        let lines = self.out.lines.split_off(first);
        let blocks = self.out.blocks.len() - rows.len();
        let mut lines = lines.into_iter();
        let dim = self.style(Color::DarkGray);
        for i in 0..rows.len() {
            if i > 0 {
                self.rule(widths, dim);
            }
            let start = self.out.lines.len();
            let len = self.out.blocks[blocks + i].lines.len();
            while let Some(f) = self.out.figures.get_mut(figure) {
                if f.first_line + i >= start + len {
                    break;
                }
                f.first_line += i;
                figure += 1;
            }
            self.out.lines.extend(lines.by_ref().take(len));
            self.out.blocks[blocks + i].lines = start..start + len;
        }
    }

    /// A line across the columns.
    fn rule(&mut self, widths: &[usize], style: Style) {
        let parts: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
        let mut lb = self.line();
        lb.push(&parts.join("─┼─"), style, None);
        self.push(lb, LineKind::Rule, None);
    }

    fn row_in_columns(
        &mut self,
        index: usize,
        row: &Row,
        widths: &[usize],
        (gap, header): (&str, bool),
        para_start: bool,
    ) {
        let block = self.begin_block(index, BlockKind::TableRow, row.text.clone(), para_start);
        self.out.blocks[block].equation = row.equation;
        // A cell over several columns has their widths and what is between;
        // the empty ones it covers are not drawn.
        let mut own = vec![0; widths.len()];
        let mut covered = vec![false; widths.len()];
        for c in 0..widths.len() {
            let across = row.cells.get(c).map_or(0, |cell| cell.across);
            if !covered[c] {
                own[c] = widths[c..=c + across].iter().sum::<usize>() + across * gap.width();
                covered[c + 1..=c + across].fill(true);
            }
        }
        let cells: Vec<_> = row
            .cells
            .iter()
            .enumerate()
            .map(|(c, cell)| {
                let mut gs = graphemes(&cell.runs, self.color, self.opts.background);
                for g in &mut gs {
                    g.ch += cell.at;
                    if header {
                        g.style = self.header_style(g.style);
                    }
                }
                let mut lines = wrap(&gs, own[c].max(1));
                if !cell.pictures.is_empty() && !cell.has_text() {
                    lines.clear();
                }
                (gs, lines, cell.alignment)
            })
            .collect();
        // The pictures above and below the text of their cells.
        let top = self.out.lines.len();
        let mut above = vec![0; cells.len()];
        let mut heights = vec![0; cells.len()];
        let mut named = HashSet::new();
        let mut x = 0;
        for (c, cell) in row.cells.iter().enumerate() {
            let text = cells[c].1.len();
            for below_text in [false, true] {
                for p in cell.pictures.iter().filter(|p| p.below_text == below_text) {
                    let shown = self.shown(index, p, widths[c]);
                    self.place(index, p, shown, x, top + heights[c]);
                    if matches!(shown, Shown::Named) {
                        named.insert((c, heights[c]));
                    }
                    heights[c] += shown.rows();
                }
                if !below_text {
                    above[c] = heights[c];
                    heights[c] += text;
                }
            }
            x += widths[c] + gap.width();
        }
        let height = heights.into_iter().max().unwrap_or(1);
        let dim = self.style(Color::DarkGray);
        for r in 0..height {
            let mut lb = self.line();
            let mut x = 0;
            for (c, w) in own.iter().enumerate().filter(|(c, _)| !covered[*c]) {
                let next = c + 1 + row.cells.get(c).map_or(0, |cell| cell.across);
                if let Some((gs, lines, alignment)) = cells.get(c) {
                    if named.contains(&(c, r)) {
                        lb.push(PICTURE, dim, None);
                    }
                    let line = r.checked_sub(above[c]).and_then(|r| lines.get(r));
                    let line = line.map_or(&[][..], Vec::as_slice);
                    // A space at the end of a wrapped line takes no room.
                    let end = line.iter().rposition(|&i| gs[i].s != " ");
                    let line = &line[..end.map_or(0, |e| e + 1)];
                    let used: usize = line.iter().map(|&i| gs[i].width).sum();
                    let pad = match used {
                        0 => 0,
                        _ => w.saturating_sub(used),
                    };
                    let left = match alignment {
                        TextAlignment::Right => pad,
                        TextAlignment::Center => pad / 2,
                        TextAlignment::Left | TextAlignment::Justify => 0,
                    };
                    lb.pad_to((x + left) as u16, Style::default());
                    for &i in line {
                        lb.push_grapheme(gs[i].s, gs[i].style, Some(gs[i].ch));
                    }
                }
                x += w;
                lb.pad_to(x as u16, Style::default());
                if next < widths.len() {
                    lb.push(gap, dim, None);
                    x += gap.width();
                }
            }
            self.push(lb, LineKind::Text, Some(block));
        }
        for cell in &row.cells {
            self.anchors_from(block, cell.at, &cell.runs);
        }
        self.end_block(block);
    }

    fn header_style(&self, style: Style) -> Style {
        let style = style.add_modifier(Modifier::BOLD);
        if self.color && style.fg.is_none() {
            style.fg(Color::Yellow)
        } else {
            style
        }
    }

    /// Each row by itself, with a rule between rows: as `Header: value`
    /// lines, or, when there are many short cells, as headers over values.
    fn stacked(
        &mut self,
        index: usize,
        table: &TableData,
        header: Option<&Vec<TableCell>>,
        natural: &[usize],
        mut first_block: bool,
    ) {
        let mut names: Vec<String> = Vec::new();
        // The headers over several columns: the first, how many, the name.
        let mut groups: Vec<(usize, usize, String)> = Vec::new();
        let mut rows: Vec<&Vec<TableCell>> = table.rows.iter().collect();
        let mut nth = 0;
        let of_pictures = table.is_of_pictures();
        if let Some(header) = header {
            if rows.is_empty() || of_pictures {
                rows.insert(0, header);
            } else {
                let name = |c: &TableCell| {
                    let name = text_of(&self.read(&c.runs()));
                    name.split_whitespace().collect::<Vec<_>>().join(" ")
                };
                names = header.iter().map(name).collect();
                for (c, cell) in header.iter().enumerate().filter(|(_, c)| c.across > 0) {
                    let name = std::mem::take(&mut names[c]);
                    groups.push((c, 1 + cell.across.min(header.len() - 1 - c), name));
                }
                let mut headers = vec![header];
                if table.has_second_header() {
                    let second = rows.remove(0);
                    names.resize(names.len().max(second.len()), String::new());
                    for (c, cell) in second.iter().enumerate() {
                        let below = name(cell);
                        if !below.is_empty() && !names[c].is_empty() {
                            names[c].push(' ');
                        }
                        names[c].push_str(&below);
                    }
                    headers.push(second);
                }
                // The headers' own blocks stay, so that blocks have the same
                // numbers at every width.
                for header in headers {
                    let row = self.row(header, &mut nth, false);
                    let block = self.begin_block(index, BlockKind::TableRow, row.text, first_block);
                    self.out.blocks[block].equation = row.equation;
                    first_block = false;
                    self.end_block(block);
                }
            }
        }
        let width = self.width as usize;
        let dim = self.style(Color::DarkGray);
        let short = natural.iter().all(|w| *w <= SHORT && *w * 3 <= width)
            && natural.len() >= MANY
            && !names.is_empty()
            && table.pictures().next().is_none();
        if !short {
            // Each value says all of its name.
            for (from, count, group) in &groups {
                for name in names.iter_mut().skip(*from).take(*count) {
                    *name = match name.is_empty() {
                        true => group.clone(),
                        false => format!("{group}, {name}"),
                    };
                }
            }
        }
        // The last value of each column, for the cells joined to it.
        let mut last = vec![String::new(); natural.len()];
        for (n, cells) in rows.into_iter().enumerate() {
            if n > 0 && !of_pictures {
                let mut lb = self.line();
                lb.push(&"─".repeat(width), dim, None);
                self.push(lb, LineKind::Rule, None);
            }
            let row = self.row(cells, &mut nth, of_pictures);
            let text = row.text.clone();
            let block = self.begin_block(index, BlockKind::TableRow, text, first_block);
            self.out.blocks[block].equation = row.equation;
            first_block = false;
            for (c, cell) in row.cells.iter().enumerate() {
                if !cell.joins_above {
                    last[c] = text_of(&cell.runs).trim().to_string();
                }
            }
            if short {
                self.short_cells(block, &row, (&names, &groups), natural, &last);
                self.end_block(block);
                continue;
            }
            for (c, cell) in row.cells.iter().enumerate() {
                self.stacked_pictures(index, block, cell, false);
                if cell.joins_above && !cell.has_text() && !last[c].is_empty() {
                    let name = names.get(c).filter(|n| !n.is_empty());
                    let name = name.map_or(format!("{}: ", c + 1), |n| format!("{n}: "));
                    let mut gs = plain_graphemes(&name, self.header_style(Style::default()));
                    gs.extend(plain_graphemes(&last[c], dim));
                    for line in wrap(&gs, width) {
                        let mut lb = self.line();
                        for i in line {
                            lb.push(gs[i].s, gs[i].style, None);
                        }
                        self.push(lb, LineKind::Text, Some(block));
                    }
                    continue;
                }
                if !cell.has_text() {
                    self.stacked_pictures(index, block, cell, true);
                    continue;
                }
                let (at, runs) = (cell.at, &cell.runs);
                let name = match names.get(c).filter(|n| !n.is_empty()) {
                    Some(name) => format!("{name}: "),
                    None if of_pictures => String::new(),
                    None => format!("{}: ", c + 1),
                };
                let style = self.header_style(Style::default());
                let mut gs = graphemes(runs, self.color, self.opts.background);
                for g in &mut gs {
                    g.ch += at;
                }
                let indent = if width > 12 { "  " } else { "" };
                if name.width() <= width / 2 {
                    self.wrapped_after(&gs, block, (&name, style), indent);
                } else {
                    // A long name has lines of its own.
                    for line in wrap(&plain_graphemes(name.trim_end(), style), width) {
                        let text: Vec<&str> = name.graphemes(true).collect();
                        let mut lb = self.line();
                        for i in line {
                            lb.push(text[i], style, None);
                        }
                        self.push(lb, LineKind::Text, Some(block));
                    }
                    self.wrapped(&gs, block, (indent, Style::default()), indent);
                }
                self.anchors_from(block, at, runs);
                self.stacked_pictures(index, block, cell, true);
            }
            self.end_block(block);
        }
    }

    /// The pictures of `cell` above or below its text, on lines of their own.
    /// A row whose cells are short: as many as fit beside each other, each
    /// under its header, and what a header over several columns covers beside
    /// its name.
    fn short_cells(
        &mut self,
        block: usize,
        row: &Row,
        (names, groups): (&[String], &[(usize, usize, String)]),
        natural: &[usize],
        last: &[String],
    ) {
        let width = self.width as usize;
        let head = self.header_style(Style::default());
        let dim = self.style(Color::DarkGray);
        let widest = natural.iter().copied().max().unwrap_or(0);
        let label = groups.iter().map(|g| g.2.width()).max().unwrap_or(0);
        // The names of groups stand before their columns, or over them.
        let beside = label > 0 && label <= width / 4 && label + APART + widest <= width;
        let indent = match (label, beside) {
            (0, _) => 0,
            (_, true) => label + APART,
            (_, false) => APART,
        };
        let mut from = 0;
        while from < natural.len() {
            let group = groups.iter().find(|g| g.0 == from);
            let to = match group {
                Some((_, count, _)) => from + count,
                None => {
                    let next = groups.iter().map(|g| g.0).filter(|g| *g > from).min();
                    next.unwrap_or(natural.len())
                }
            };
            let mut name = group.map_or("", |g| g.2.as_str());
            let indent = if beside || group.is_some() { indent } else { 0 };
            if !beside && !name.is_empty() {
                for line in wrap(&plain_graphemes(name, head), width) {
                    let text: Vec<&str> = name.graphemes(true).collect();
                    let mut lb = self.line();
                    for i in line {
                        lb.push(text[i], head, None);
                    }
                    self.push(lb, LineKind::Text, Some(block));
                }
                name = "";
            }
            while from < to {
                let mut end = from;
                let mut x = indent;
                while end < to && (end == from || x + natural[end] <= width) {
                    x += natural[end] + APART;
                    end += 1;
                }
                let mut lb = self.line();
                lb.push(name, head, None);
                name = "";
                let mut x = indent;
                let columns = natural.iter().enumerate().take(end).skip(from);
                for (c, natural) in columns {
                    lb.pad_to(x as u16, Style::default());
                    lb.push(names.get(c).map_or("", String::as_str), dim, None);
                    x += natural + APART;
                }
                self.push(lb, LineKind::Text, Some(block));
                let mut lb = self.line();
                let mut x = indent;
                let columns = natural.iter().enumerate().take(end).skip(from);
                for (c, natural) in columns {
                    lb.pad_to(x as u16, Style::default());
                    x += natural + APART;
                    let Some(cell) = row.cells.get(c) else {
                        continue;
                    };
                    if cell.joins_above && !cell.has_text() {
                        lb.push(&last[c], dim, None);
                    }
                    for g in graphemes(&cell.runs, self.color, self.opts.background) {
                        lb.push_grapheme(g.s, g.style, Some(g.ch + cell.at));
                    }
                }
                self.push(lb, LineKind::Text, Some(block));
                from = end;
            }
        }
        for cell in &row.cells {
            self.anchors_from(block, cell.at, &cell.runs);
        }
    }

    fn stacked_pictures(&mut self, index: usize, block: usize, cell: &Cell, below: bool) {
        for p in cell.pictures.iter().filter(|p| p.below_text == below) {
            let shown = self.shown(index, p, self.width as usize);
            self.place(index, p, shown, 0, self.out.lines.len());
            for _ in 0..shown.rows() {
                let mut lb = self.line();
                if matches!(shown, Shown::Named) {
                    lb.push(PICTURE, self.style(Color::DarkGray), None);
                }
                self.push(lb, LineKind::Text, Some(block));
            }
        }
    }

    /// As `wrapped`, but the first line starts right after `first`, and the
    /// others at `rest`.
    fn wrapped_after(&mut self, gs: &[Grapheme], block: usize, first: (&str, Style), rest: &str) {
        let width = self.width as usize;
        let lines = wrap(gs, width.saturating_sub(first.0.width()).max(1));
        let Some((head, _)) = lines.split_first() else {
            return;
        };
        let mut lb = self.line();
        lb.push(first.0, first.1, None);
        for &i in head {
            lb.push_grapheme(gs[i].s, gs[i].style, Some(gs[i].ch));
        }
        self.push(lb, LineKind::Text, Some(block));
        // The rest is wrapped again, to the wider lines it has.
        let mut from = head.last().map_or(0, |i| i + 1);
        while gs.get(from).is_some_and(|g| g.s == " " || g.s == "\n") {
            from += 1;
        }
        if from < gs.len() {
            self.wrapped(&gs[from..], block, (rest, Style::default()), rest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_util::*;

    #[test]
    fn short_columns_keep_their_width_and_long_ones_share() {
        assert_eq!(widths(&[3, 4], 80), Some(vec![3, 4]));
        assert_eq!(widths(&[4, 60, 50], 60), Some(vec![4, 28, 28]));
        assert_eq!(widths(&[4, 20, 90], 60), Some(vec![4, 20, 36]));
        assert_eq!(widths(&[20; 9], 60), None);
        // Short text may have a narrow column.
        assert_eq!(widths(&[3, 3, 30], 20), Some(vec![3, 3, 14]));
        assert_eq!(widths(&[30], 5), Some(vec![5]));
    }

    const WORDS: &str = "Coastal dunes store the sand that beaches draw on during storms";

    fn shown(l: &DocLayout) -> Vec<String> {
        l.lines
            .iter()
            .map(|v| line_text(v).trim_end().to_string())
            .collect()
    }

    #[test]
    fn long_cells_wrap_in_their_column() {
        let d = doc(vec![table(&[
            &["Site", "Note"],
            &["A1", WORDS],
            &["B2", "x"],
        ])]);
        let l = DocLayout::build(&d, 30, &opts());
        assert_eq!(
            shown(&l),
            [
                "Site │ Note",
                "─────┼────────────────────────",
                "A1   │ Coastal dunes store the",
                "     │ sand that beaches draw",
                "     │ on during storms",
                "─────┼────────────────────────",
                "B2   │ x",
            ]
        );
        // The row is one block, and its text is the cells' without the wraps.
        assert_eq!(l.blocks[1].lines, 2..5);
        assert_eq!(l.blocks[1].text, format!("A1\t{WORDS}"));
        assert_eq!(l.blocks[2].lines, 6..7);
    }

    /// `table`, with a picture above the text of the cells in `at` (row,
    /// column), the header row being 0.
    fn with_pictures(rows: &[&[&str]], at: &[(usize, usize)]) -> DocumentElement {
        let mut element = table(rows);
        if let DocumentElement::Table { table } = &mut element {
            for &(r, c) in at {
                let row = match r {
                    0 => &mut table.headers,
                    r => &mut table.rows[r - 1],
                };
                row[c].pictures.push(CellPicture {
                    image_path: None,
                    width: Some(80),
                    below_text: false,
                });
            }
        }
        element
    }

    /// Where each picture is: its line, column, columns and rows.
    fn places(l: &DocLayout) -> Vec<(usize, u16, u16, u16)> {
        let place = |f: &FigureRef| (f.first_line, f.x, f.cols, f.rows);
        l.figures.iter().map(place).collect()
    }

    /// Options that draw `count` pictures half as high as wide, on screen.
    fn drawing(count: usize) -> LayoutOptions {
        LayoutOptions {
            cell_pictures: (0..count).map(|n| ((0, n), 0.25)).collect(),
            tallest: 20,
            ..opts()
        }
    }

    #[test]
    fn pictures_stand_beside_each_other_over_their_captions() {
        let figure = with_pictures(
            &[&["", ""], &["a, before", "b, after"], &["", "c, later"]],
            &[(0, 0), (0, 1), (2, 1)],
        );
        let d = doc(vec![figure]);
        let l = DocLayout::build(&d, 43, &drawing(3));
        assert_eq!(places(&l), [(0, 0, 20, 5), (0, 23, 20, 5), (7, 23, 20, 5)]);
        let lines = shown(&l);
        assert_eq!(lines[5], "a, before              b, after");
        assert_eq!(lines[12], "                       c, later");
        assert!(!lines.iter().any(|l| l.contains(['│', '─'])));
        // One over another where there is no room.
        let l = DocLayout::build(&d, 12, &drawing(3));
        assert_eq!(places(&l)[..2], [(0, 0, 12, 3), (3, 0, 12, 3)]);
        assert!(shown(&l).contains(&"a, before".to_string()));
        // And no taller than the window.
        let l = DocLayout::build(&d, 203, &drawing(3));
        assert_eq!(places(&l)[0], (0, 0, 80, 20));
    }

    #[test]
    fn pictures_in_a_table_have_their_size_on_the_page() {
        let symbols = with_pictures(
            &[&["Symbol", "Name"], &["", "fault"], &["dip", "strike"]],
            &[(1, 0), (2, 0)],
        );
        let d = doc(vec![symbols]);
        let l = DocLayout::build(&d, 60, &drawing(2));
        // The second row is one lower for the rule above it.
        assert_eq!(places(&l), [(2, 0, 10, 3), (6, 0, 10, 3)]);
        let lines = shown(&l);
        assert_eq!(lines[2], "           │ fault");
        assert_eq!(lines[6], "           │ strike");
        assert_eq!(lines[9], "dip        │");
        // With pictures off they are told of.
        let l = DocLayout::build(&d, 60, &opts());
        assert!(l.figures.is_empty());
        assert_eq!(shown(&l)[2], "[picture]  │ fault");
    }

    #[test]
    fn short_tables_have_no_rules_between_rows() {
        let d = doc(vec![table(&[&["A", "B"], &["1", "2"], &["3", "4"]])]);
        let l = DocLayout::build(&d, 30, &opts());
        assert_eq!(shown(&l).len(), 4);
    }

    #[test]
    fn rows_stack_when_columns_would_be_narrow() {
        let d = doc(vec![table(&[
            &["Name", "Where it was measured", "Note", "Again"],
            &["Alpha site", "Northern transects", "", WORDS],
            &[
                "Beta site",
                "Southern transects",
                "dry ground",
                "none of them",
            ],
        ])]);
        let l = DocLayout::build(&d, 30, &opts());
        let text = shown(&l);
        assert_eq!(text[0], "Name: Alpha site");
        assert_eq!(text[1], "Where it was measured:");
        assert_eq!(text[2], "  Northern transects");
        assert_eq!(text[3], "Again: Coastal dunes store the");
        assert_eq!(text[4], "  sand that beaches draw on");
        assert!(text.contains(&"─".repeat(30)));
        assert!(!text.iter().any(|t| t.starts_with("Note: ") && t.len() < 7));
        // Blocks have the same numbers as in columns.
        let wide = DocLayout::build(&d, 200, &opts());
        let texts = |l: &DocLayout| l.blocks.iter().map(|b| b.text.clone()).collect::<Vec<_>>();
        assert_eq!(texts(&l), texts(&wide));
    }

    /// Two methods over three columns each, beside the sample's name.
    fn grouped() -> DocumentElement {
        let mut t = table(&[
            &["", "Standard Euler", "", "", "Iterative Euler", "", ""],
            &[
                "Sample", "X (µm)", "Y (µm)", "D (°)", "X (µm)", "Y (µm)", "D (°)",
            ],
            &["1", "1227.6", "206.8", "258.1", "1331.0", "194.1", "181.8"],
            &["", "1073.6", "492.8", "253.8", "989.6", "607.5", "275.2"],
        ]);
        if let DocumentElement::Table { table } = &mut t {
            table.headers[1].across = 2;
            table.headers[4].across = 2;
            table.rows[2][0].joins_above = true;
        }
        t
    }

    #[test]
    fn a_header_over_several_columns_covers_them() {
        let l = DocLayout::build(&doc(vec![grouped()]), 100, &opts());
        let text = shown(&l);
        assert_eq!(
            text[..4],
            [
                "       │ Standard Euler          │ Iterative Euler",
                "Sample │ X (µm) │ Y (µm) │ D (°) │ X (µm) │ Y (µm) │ D (°)",
                "───────┼────────┼────────┼───────┼────────┼────────┼──────",
                "1      │ 1227.6 │ 206.8  │ 258.1 │ 1331.0 │ 194.1  │ 181.8",
            ]
        );
    }

    #[test]
    fn many_short_cells_stand_under_their_headers() {
        let l = DocLayout::build(&doc(vec![grouped()]), 46, &opts());
        let text = shown(&l);
        assert_eq!(
            text[..13],
            [
                "Sample",
                "1",
                "Standard Euler",
                "  X (µm)  Y (µm)  D (°)",
                "  1227.6  206.8   258.1",
                "Iterative Euler",
                "  X (µm)  Y (µm)  D (°)",
                "  1331.0  194.1   181.8",
                &"─".repeat(46),
                "Sample",
                "1",
                "Standard Euler",
                "  X (µm)  Y (µm)  D (°)",
            ]
        );
        // Too few or too wide for that: every value with its whole name.
        let l = DocLayout::build(&doc(vec![grouped()]), 16, &opts());
        let text = shown(&l).join(" ");
        assert!(text.contains("Standard Euler, X (µm):"), "{text}");
        // The blocks are the same, and nothing is lost.
        let texts = |w| {
            let l = DocLayout::build(&doc(vec![grouped()]), w, &opts());
            l.blocks.iter().map(|b| b.text.clone()).collect::<Vec<_>>()
        };
        assert_eq!(texts(16), texts(100));
        assert_eq!(texts(46), texts(100));
    }

    #[test]
    fn no_text_is_lost_at_any_width() {
        let d = doc(vec![
            table(&[
                &["Site name", "Description of it", "N"],
                &["A1", WORDS, "12"],
                &["B2", "averyveryverylongwordwithoutanyspaces", "3"],
                &["", "", ""],
            ]),
            table(&[&["only", "a header of two"]]),
        ]);
        for width in 1..120 {
            let l = DocLayout::build(&d, width, &opts());
            for (b, block) in l.blocks.iter().enumerate() {
                let stacked_header = block.lines.is_empty();
                let mut seen = vec![false; block.len];
                for v in &l.lines[block.lines.clone()] {
                    assert!(v.cells.iter().all(|c| c.col < width));
                    for ch in v.cells.iter().filter_map(|c| c.ch) {
                        seen[ch] = true;
                    }
                }
                for (i, c) in block.chars.iter().enumerate() {
                    assert!(
                        seen[i] || c.is_whitespace() || stacked_header,
                        "{c:?} of block {b} at width {width}"
                    );
                }
            }
        }
    }

    #[test]
    fn aligned_cells_keep_the_columns_in_line() {
        let mut t = table(&[&["Site", "Where", "Unit"], &["A1", WORDS, "metres"]]);
        if let DocumentElement::Table { table } = &mut t {
            table.rows[0][1].alignment = TextAlignment::Right;
            table.rows[0][2].alignment = TextAlignment::Center;
        }
        for width in 24..80 {
            let l = DocLayout::build(&doc(vec![t.clone()]), width, &opts());
            let lines = shown(&l);
            assert!(lines.iter().any(|t| t.contains("metres")), "{width}");
            if !lines[1].contains('┼') {
                continue;
            }
            let bars = |s: &str| -> Vec<usize> {
                let at = s.char_indices().filter(|(_, c)| matches!(c, '│' | '┼'));
                at.map(|(i, _)| s[..i].width()).collect()
            };
            for line in &lines[2..] {
                assert!(bars(&lines[1]).starts_with(&bars(line)), "{width}: {line}");
            }
        }
    }

    #[test]
    fn wide_characters_and_ragged_rows() {
        let d = doc(vec![table(&[
            &["地点", "说明", "数"],
            &[
                "沙丘",
                "海岸沙丘在风的作用下向内陆迁移，速度取决于植被覆盖",
                "4",
            ],
            &["一"],
        ])]);
        for width in 2..60 {
            let l = DocLayout::build(&d, width, &opts());
            let last = l.blocks.last().unwrap();
            assert_eq!(last.text, "一");
            assert!(!last.lines.is_empty());
        }
    }

    #[test]
    fn a_selection_goes_by_the_text_of_the_cells() {
        use crate::reader::select;
        use crate::vim::VisualKind;
        let d = doc(vec![table(&[
            &["Site", "Note", "Who"],
            &["A1", WORDS, "someone else entirely and more"],
        ])]);
        let l = DocLayout::build(&d, 50, &opts());
        // From the second cell's first line to its last.
        let a = l.screen_pos(TextPos { block: 1, ch: 3 });
        let b = l.screen_pos(TextPos {
            block: 1,
            ch: 3 + WORDS.len() - 1,
        });
        assert!(b.line > a.line);
        let (s, e) = select::visual_range(&l, a, b, VisualKind::Char).unwrap();
        assert_eq!(select::text(&l, s, e), WORDS);
        // Down and to the left, into the first cell.
        let c = Pos { col: 0, ..b };
        assert!(select::in_one_row(&l, a, c));
    }

    #[test]
    fn links_and_matches_are_found_in_wrapped_cells() {
        let mut t = table(&[&["Site", "Note"], &["A1", WORDS]]);
        if let DocumentElement::Table { table } = &mut t {
            let cell = &mut table.rows[0][1];
            let mut runs = cell.runs();
            let rest = runs[0].text.split_off(WORDS.find("storms").unwrap());
            runs.push(FormattedRun {
                text: rest,
                meta: crate::document::RunMeta {
                    link: Some("https://x.org".into()),
                    ..Default::default()
                },
                ..Default::default()
            });
            cell.mark(&runs);
        }
        let l = DocLayout::build(&doc(vec![t]), 30, &opts());
        let at = l.screen_pos(l.anchors[0].start);
        assert_eq!(at.line, 4);
        let text: String = l.lines[4].cells.iter().map(|c| c.c).collect();
        assert!(text.ends_with("storms"));
        let found = search(&l, &Query::new("beaches draw on"));
        assert_eq!(found.len(), 1, "across a wrap");
    }
}

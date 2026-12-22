//! Text motions over a laid-out document: words, find in block, sentences,
//! paragraphs and headings, and the word and sentence text objects.
//!
//! Every function is pure: it reads a [`DocLayout`] and returns a cell-start
//! position (or a source range). None of them panics on an empty layout or an
//! out-of-range position.
//!
//! Word motions walk a character stream: every drawn source character (a cell
//! with `ch: Some(_)`) in line order. Two neighbouring stream cells are
//! separated by a virtual space when they belong to different blocks, or when
//! the source text between them holds whitespace that is not drawn (a space
//! dropped at a wrap, the tab between table cells, truncated table text).
//! Decoration cells (bullets, heading markers, borders) are never landed on.

use crate::layout::search::is_word_char;
use crate::layout::{DocLayout, Pos, TextPos};
use crate::vim::FindKind;

/// Vim-style character class. A word is a run of one class, except that each
/// [`CharClass::Cjk`] char is a word by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharClass {
    /// Whitespace, tabs included.
    Space,
    /// Letters, digits and `_` outside the CJK ranges.
    Word,
    /// Everything else, CJK punctuation included.
    Punct,
    /// A CJK ideograph, kana or Hangul syllable.
    Cjk,
}

/// The class of `c`. With `big` (vim's WORD) only blanks and non-blanks are
/// told apart: every non-blank is [`CharClass::Word`].
pub fn class(c: char, big: bool) -> CharClass {
    if c.is_whitespace() {
        CharClass::Space
    } else if big {
        CharClass::Word
    } else if is_cjk(c) {
        CharClass::Cjk
    } else if c.is_alphanumeric() || c == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF // CJK Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0x20000..=0x2FA1F // Extensions B to F, Compatibility Supplement
            | 0x3041..=0x309F // Hiragana
            | 0x30A1..=0x30FA // Katakana letters (not the double hyphen U+30A0)
            | 0x30FC..=0x30FF // Katakana marks (not the middle dot U+30FB)
            | 0xAC00..=0xD7A3 // Hangul syllables
    )
}

// ---------------------------------------------------------------------------
// The character stream
// ---------------------------------------------------------------------------

/// Direction of a walk through the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    Fwd,
    Back,
}

/// A stream cell: one drawn source character.
#[derive(Debug, Clone, Copy)]
struct Item {
    /// Screen position (the cell's start column).
    pos: Pos,
    /// Index of the cell in its line's `cells`.
    cell: usize,
    /// Source position of the character.
    at: TextPos,
    /// The character (first char of the grapheme).
    c: char,
    /// Whitespace separates this cell from the stream cell before it (or it is
    /// the first stream cell).
    space_before: bool,
}

/// The document's character stream: the cells with a source char, in line
/// order.
struct Stream<'a> {
    l: &'a DocLayout,
}

impl<'a> Stream<'a> {
    fn new(l: &'a DocLayout) -> Self {
        Self { l }
    }

    /// Source position of cell `cell` on `line`, if it is a stream cell.
    fn text_at(&self, line: usize, cell: usize) -> Option<TextPos> {
        let v = self.l.lines.get(line)?;
        Some(TextPos {
            block: v.block?,
            ch: v.cells.get(cell)?.ch?,
        })
    }

    /// True when undrawn whitespace (or a block boundary) lies between stream
    /// chars `a` and `b`, `a` coming first.
    fn gap(&self, a: TextPos, b: TextPos) -> bool {
        // On screen, a wrapped table cell goes on after the cells beside it.
        a.block != b.block
            || b.ch <= a.ch
            || self
                .l
                .blocks
                .get(a.block)
                .and_then(|blk| blk.chars.get(a.ch + 1..b.ch))
                .is_some_and(|between| between.iter().any(|c| c.is_whitespace()))
    }

    /// The stream cell `cell` on `line`, whose stream predecessor is at `prev`.
    fn make(&self, line: usize, cell: usize, prev: Option<TextPos>) -> Option<Item> {
        let at = self.text_at(line, cell)?;
        let c = self.l.lines[line].cells[cell];
        Some(Item {
            pos: Pos { line, col: c.col },
            cell,
            at,
            c: c.c,
            space_before: prev.is_none_or(|p| self.gap(p, at)),
        })
    }

    /// The stream cell `cell` on `line`, if it is one.
    fn get(&self, line: usize, cell: usize) -> Option<Item> {
        let prev = self
            .find_back(line, cell)
            .and_then(|(pl, pc)| self.text_at(pl, pc));
        self.make(line, cell, prev)
    }

    /// The first stream cell at or after cell `cell` on `line`.
    fn find_fwd(&self, mut line: usize, mut cell: usize) -> Option<(usize, usize)> {
        while let Some(v) = self.l.lines.get(line) {
            if v.block.is_some() {
                if let Some(i) = v.cells.iter().skip(cell).position(|c| c.ch.is_some()) {
                    return Some((line, cell + i));
                }
            }
            line += 1;
            cell = 0;
        }
        None
    }

    /// The last stream cell before cell `cell` on `line` (`usize::MAX`: the
    /// whole line), looking at earlier lines when this one has none.
    fn find_back(&self, mut line: usize, mut cell: usize) -> Option<(usize, usize)> {
        loop {
            let v = self.l.lines.get(line)?;
            if v.block.is_some() {
                let end = cell.min(v.cells.len());
                if let Some(i) = v.cells[..end].iter().rposition(|c| c.ch.is_some()) {
                    return Some((line, i));
                }
            }
            line = line.checked_sub(1)?;
            cell = usize::MAX;
        }
    }

    fn next(&self, it: &Item) -> Option<Item> {
        let (line, cell) = self.find_fwd(it.pos.line, it.cell + 1)?;
        self.make(line, cell, Some(it.at))
    }

    fn prev(&self, it: &Item) -> Option<Item> {
        let (line, cell) = self.find_back(it.pos.line, it.cell)?;
        self.get(line, cell)
    }

    fn step(&self, it: &Item, dir: Dir) -> Option<Item> {
        match dir {
            Dir::Fwd => self.next(it),
            Dir::Back => self.prev(it),
        }
    }

    fn first(&self) -> Option<Item> {
        let (line, cell) = self.find_fwd(0, 0)?;
        self.get(line, cell)
    }

    fn last(&self) -> Option<Item> {
        let (line, cell) = self.find_back(self.l.last_line(), usize::MAX)?;
        self.get(line, cell)
    }

    /// Where a motion from `p` starts: the stream cell under `p` (`true`), or
    /// else the nearest one at or after `p` (forward) or at or before it
    /// (backward), which the motion may land on (`false`).
    fn start(&self, p: Pos, dir: Dir) -> Option<(Item, bool)> {
        if self.l.is_empty() {
            return None;
        }
        let line = p.line.min(self.l.last_line());
        let i = self.l.cell_index(Pos { line, col: p.col });
        if let Some(it) = i.and_then(|i| self.get(line, i)) {
            return Some((it, true));
        }
        let (line, cell) = match dir {
            Dir::Fwd => self.find_fwd(line, i.unwrap_or(0)),
            Dir::Back => self.find_back(line, i.map_or(0, |i| i + 1)),
        }?;
        Some((self.get(line, cell)?, false))
    }

    /// True when `it` is the first char of a word.
    fn starts_word(&self, it: &Item, big: bool) -> bool {
        let k = class(it.c, big);
        k != CharClass::Space
            && (k == CharClass::Cjk
                || it.space_before
                || self.prev(it).is_none_or(|p| class(p.c, big) != k))
    }

    /// True when `it` is the last char of a word.
    fn ends_word(&self, it: &Item, big: bool) -> bool {
        let k = class(it.c, big);
        k != CharClass::Space
            && (k == CharClass::Cjk
                || self
                    .next(it)
                    .is_none_or(|n| n.space_before || class(n.c, big) != k))
    }
}

/// Moves `count` times to the next stream cell in direction `dir` for which
/// `hit` holds. When the stream ends first, lands on its last cell in that
/// direction. Off the stream (decoration, blank line) the nearest stream cell
/// is itself the first candidate.
fn seek(
    l: &DocLayout,
    from: Pos,
    dir: Dir,
    count: usize,
    hit: impl Fn(&Stream, &Item) -> bool,
) -> Pos {
    let s = Stream::new(l);
    let Some((mut cur, on_cell)) = s.start(from, dir) else {
        return l.snap(from.line, from.col);
    };
    let mut next = if on_cell {
        s.step(&cur, dir)
    } else {
        Some(cur)
    };
    for _ in 0..count.max(1) {
        loop {
            let Some(it) = next else {
                return cur.pos;
            };
            next = s.step(&it, dir);
            cur = it;
            if hit(&s, &it) {
                break;
            }
        }
    }
    cur.pos
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

/// `w` / `W`: the start of the `count`th next word, or the last stream cell.
pub fn word_fwd(l: &DocLayout, from: Pos, big: bool, count: usize) -> Pos {
    seek(l, from, Dir::Fwd, count, |s, it| s.starts_word(it, big))
}

/// `b` / `B`: the start of the `count`th previous word (the current one when
/// the cursor is inside it), or the first stream cell.
pub fn word_back(l: &DocLayout, from: Pos, big: bool, count: usize) -> Pos {
    seek(l, from, Dir::Back, count, |s, it| s.starts_word(it, big))
}

/// `e` / `E`: the last char of the `count`th word ending after the cursor (so
/// it always moves at least one char), or the last stream cell.
pub fn word_end(l: &DocLayout, from: Pos, big: bool, count: usize) -> Pos {
    seek(l, from, Dir::Fwd, count, |s, it| s.ends_word(it, big))
}

/// `ge` / `gE`: the last char of the `count`th previous word, or the first
/// stream cell.
pub fn word_end_back(l: &DocLayout, from: Pos, big: bool, count: usize) -> Pos {
    seek(l, from, Dir::Back, count, |s, it| s.ends_word(it, big))
}

// ---------------------------------------------------------------------------
// Find in block
// ---------------------------------------------------------------------------

/// For each char of block `b`, whether a cell draws it.
fn drawn_chars(l: &DocLayout, b: usize) -> Vec<bool> {
    let Some(block) = l.blocks.get(b) else {
        return Vec::new();
    };
    let mut drawn = vec![false; block.len];
    for v in l.lines.get(block.lines.clone()).unwrap_or_default() {
        for ch in v.cells.iter().filter_map(|c| c.ch) {
            if let Some(d) = drawn.get_mut(ch) {
                *d = true;
            }
        }
    }
    drawn
}

/// `f F t T` and their repeats `; ,`: the `count`th occurrence of `c` in the
/// cursor's block (not just its screen line), forward or backward from the
/// cursor's char. `t`/`T` stop one char short of it. With `repeat` and a
/// count of one, `t`/`T` skip an occurrence right next to the cursor, so `;`
/// makes progress (as vim does). Only drawn occurrences count, so text hidden
/// by truncation cannot trap the cursor. None when there is no such
/// occurrence.
pub fn find_char(
    l: &DocLayout,
    from: Pos,
    kind: FindKind,
    c: char,
    count: usize,
    repeat: bool,
) -> Option<Pos> {
    if l.is_empty() {
        return None;
    }
    let at = l.text_pos(from);
    let chars = &l.blocks.get(at.block)?.chars;
    let drawn = drawn_chars(l, at.block);
    let is_hit = |i: &usize| chars[*i] == c && drawn[*i];
    let nth = count.max(1) - 1;
    let skip = usize::from(repeat && count <= 1 && matches!(kind, FindKind::T | FindKind::BackT));
    let target = match kind {
        FindKind::F | FindKind::T => {
            let i = (at.ch + 1 + skip..chars.len()).filter(is_hit).nth(nth)?;
            if kind == FindKind::T {
                i - 1
            } else {
                i
            }
        }
        FindKind::BackF | FindKind::BackT => {
            let end = at.ch.saturating_sub(skip).min(chars.len());
            let i = (0..end).rev().filter(is_hit).nth(nth)?;
            if kind == FindKind::BackT {
                i + 1
            } else {
                i
            }
        }
    };
    Some(l.screen_pos(TextPos {
        block: at.block,
        ch: target,
    }))
}

// ---------------------------------------------------------------------------
// Sentences
// ---------------------------------------------------------------------------

/// Closing quotes and brackets allowed between a stop and the space after it.
const CLOSERS: &[char] = &[')', ']', '"', '\'', '’', '”'];

/// Closing quotes and brackets that may follow a CJK stop.
const CJK_CLOSERS: &[char] = &['」', '』', '）', '】', '》', '〉'];

/// Opening quotes and brackets that may begin a sentence.
const OPENERS: &[char] = &[
    '(', '[', '{', '"', '\'', '“', '‘', '«', '「', '『', '（', '【',
];

/// Words that end with a '.' without ending a sentence (lower case, without
/// the final '.'). "al" counts only after "et", and any single letter (an
/// initial) counts too.
const ABBREVIATIONS: &[&str] = &[
    "e.g", "i.e", "fig", "figs", "eq", "eqs", "ca", "c", "cf", "vs", "etc", "no", "vol", "pp",
    "ref", "refs", "sect", "approx",
];

/// Char indices where sentences start in `chars`: the first non-blank char,
/// then every char that follows a '.', '?' or '!' (and any closing quotes or
/// brackets) and at least one whitespace char, when it is an upper-case
/// letter, a digit, an opening quote or bracket, or a CJK char. A '.' that
/// ends an abbreviation (Fig., e.g., et al., an initial, ...) is not a
/// boundary. After a CJK stop ('。', '？', '！') the next char that is not a
/// stop, closing quote or blank starts a sentence, with no space needed.
pub fn sentence_starts(chars: &[char]) -> Vec<usize> {
    let mut starts = Vec::new();
    let Some(first) = chars.iter().position(|c| !c.is_whitespace()) else {
        return starts;
    };
    starts.push(first);
    for (i, &c) in chars.iter().enumerate().skip(first) {
        let next = match c {
            '。' | '？' | '！' => after_cjk_stop(chars, i),
            '.' | '?' | '!' => after_stop(chars, i),
            _ => None,
        };
        if let Some(j) = next {
            // A run of CJK stops gives the same start more than once.
            if starts.last() != Some(&j) {
                starts.push(j);
            }
        }
    }
    starts
}

/// The sentence start after the '.', '?' or '!' at `i`, if there is one.
fn after_stop(chars: &[char], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while chars.get(j).is_some_and(|c| CLOSERS.contains(c)) {
        j += 1;
    }
    let blank_from = j;
    while chars.get(j).is_some_and(|c| c.is_whitespace()) {
        j += 1;
    }
    let next = *chars.get(j)?;
    let opens = next.is_uppercase()
        || next.is_numeric()
        || OPENERS.contains(&next)
        || class(next, false) == CharClass::Cjk;
    if j == blank_from || !opens || (chars[i] == '.' && is_abbreviation(chars, i)) {
        return None;
    }
    Some(j)
}

/// The sentence start after the CJK stop at `i`, if anything follows.
fn after_cjk_stop(chars: &[char], i: usize) -> Option<usize> {
    (i + 1..chars.len()).find(|&j| {
        let c = chars[j];
        !(matches!(c, '。' | '？' | '！')
            || CLOSERS.contains(&c)
            || CJK_CLOSERS.contains(&c)
            || c.is_whitespace())
    })
}

/// True when the '.' at `i` ends an abbreviation or an initial: the letters
/// and dots before it are in [`ABBREVIATIONS`], are a single letter, or are
/// "al" after "et".
fn is_abbreviation(chars: &[char], i: usize) -> bool {
    let start = chars[..i]
        .iter()
        .rposition(|&c| !(c.is_alphabetic() || c == '.'))
        .map_or(0, |p| p + 1);
    let word = &chars[start..i];
    if word.len() == 1 && word[0].is_alphabetic() {
        return true;
    }
    let lower: String = word.iter().flat_map(|c| c.to_lowercase()).collect();
    if lower == "al" {
        return preceded_by_et(chars, start);
    }
    ABBREVIATIONS.contains(&lower.as_str())
}

/// True when the word "et" and whitespace come right before index `start`.
fn preceded_by_et(chars: &[char], start: usize) -> bool {
    let before = &chars[..start];
    let Some(end) = before.iter().rposition(|c| !c.is_whitespace()) else {
        return false;
    };
    if end + 1 == start {
        return false;
    }
    let word_start = before[..=end]
        .iter()
        .rposition(|c| !c.is_alphabetic())
        .map_or(0, |p| p + 1);
    before[word_start..=end]
        .iter()
        .flat_map(|c| c.to_lowercase())
        .eq("et".chars())
}

/// `)`: the `count`th next sentence start after the cursor, moving on to the
/// first start of the next block with text when the cursor's block has no
/// more. Only starts drawn after the cursor count, so a start hidden by
/// truncation cannot trap it. Past the last sentence, the last stream cell.
pub fn sentence_fwd(l: &DocLayout, from: Pos, count: usize) -> Pos {
    let from = l.snap(from.line, from.col);
    let at = l.text_pos(from);
    let mut cur = from;
    let mut left = count.max(1);
    for (b, block) in l.blocks.iter().enumerate().skip(at.block) {
        for ch in sentence_starts(&block.chars) {
            if b == at.block && ch < at.ch {
                continue;
            }
            let p = l.screen_pos(TextPos { block: b, ch });
            if p > cur {
                cur = p;
                left -= 1;
                if left == 0 {
                    return cur;
                }
            }
        }
    }
    Stream::new(l)
        .last()
        .map(|it| it.pos)
        .filter(|&p| p > cur)
        .unwrap_or(cur)
}

/// `(`: the `count`th sentence start before the cursor (the one before when
/// the cursor is exactly on a start), moving on to the last start of the
/// previous block with text. Before the first sentence, the first stream cell.
pub fn sentence_back(l: &DocLayout, from: Pos, count: usize) -> Pos {
    let from = l.snap(from.line, from.col);
    let at = l.text_pos(from);
    let mut cur = from;
    let mut left = count.max(1);
    let end = l.blocks.len().min(at.block + 1);
    for b in (0..end).rev() {
        for ch in sentence_starts(&l.blocks[b].chars).into_iter().rev() {
            if b == at.block && ch > at.ch {
                continue;
            }
            let p = l.screen_pos(TextPos { block: b, ch });
            if p < cur {
                cur = p;
                left -= 1;
                if left == 0 {
                    return cur;
                }
            }
        }
    }
    Stream::new(l)
        .first()
        .map(|it| it.pos)
        .filter(|&p| p < cur)
        .unwrap_or(cur)
}

// ---------------------------------------------------------------------------
// Paragraphs and headings
// ---------------------------------------------------------------------------

/// `}`: the first line of the `count`th next paragraph (a block with
/// `para_start`, so a table is one stop; a figure's first row), or the last
/// line.
pub fn para_fwd(l: &DocLayout, from: Pos, count: usize) -> Pos {
    let line = l
        .blocks
        .iter()
        .filter(|b| b.para_start && !b.hidden && b.lines.start > from.line)
        .map(|b| b.lines.start)
        .nth(count.max(1) - 1)
        .unwrap_or(l.last_line());
    l.snap(line, 0)
}

/// `{`: the first line of the cursor's paragraph when the cursor is below it,
/// else of the paragraph before (counting `count` paragraphs), or line 0. A
/// blank line belongs to the paragraph above.
pub fn para_back(l: &DocLayout, from: Pos, count: usize) -> Pos {
    let line = l
        .blocks
        .iter()
        .rev()
        .filter(|b| b.para_start && !b.hidden && b.lines.start < from.line)
        .map(|b| b.lines.start)
        .nth(count.max(1) - 1)
        .unwrap_or(0);
    l.snap(line, 0)
}

/// `]]`: the line of the `count`th heading below the cursor's line, or the
/// last line.
pub fn section_fwd(l: &DocLayout, from: Pos, count: usize) -> Pos {
    let line = l
        .headings
        .iter()
        .map(|h| h.line)
        .filter(|&h| h > from.line)
        .nth(count.max(1) - 1)
        .unwrap_or(l.last_line());
    l.snap(line, 0)
}

/// `[[`: the line of the `count`th heading above the cursor's line, or line 0.
pub fn section_back(l: &DocLayout, from: Pos, count: usize) -> Pos {
    let line = l
        .headings
        .iter()
        .rev()
        .map(|h| h.line)
        .filter(|&h| h < from.line)
        .nth(count.max(1) - 1)
        .unwrap_or(0);
    l.snap(line, 0)
}

// ---------------------------------------------------------------------------
// Text objects
// ---------------------------------------------------------------------------

/// The run of same-class chars around index `i` (a CJK char stands alone),
/// as inclusive indices.
fn class_run(chars: &[char], i: usize, big: bool) -> (usize, usize) {
    let k = class(chars[i], big);
    if k == CharClass::Cjk {
        return (i, i);
    }
    let start = chars[..i]
        .iter()
        .rposition(|&c| class(c, big) != k)
        .map_or(0, |p| p + 1);
    let end = chars[i..]
        .iter()
        .position(|&c| class(c, big) != k)
        .map_or(chars.len(), |p| i + p);
    (start, end - 1)
}

/// `iw aw iW aW`: inclusive source range of the word at `at` in its block.
/// Inner is the run of same-class chars containing `at` (a CJK char alone; a
/// whitespace run is a run too). Around adds the whitespace after the word,
/// or, when there is none, the whitespace before it. Around on whitespace
/// takes the whitespace and the word after it (before it at the block end).
/// None when `at` is not a char of a block.
pub fn word_range(
    l: &DocLayout,
    at: TextPos,
    around: bool,
    big: bool,
) -> Option<(TextPos, TextPos)> {
    let chars = &l.blocks.get(at.block)?.chars;
    if at.ch >= chars.len() {
        return None;
    }
    let (mut start, mut end) = class_run(chars, at.ch, big);
    if around {
        let on_space = chars[at.ch].is_whitespace();
        let space_after = chars.get(end + 1).is_some_and(|c| c.is_whitespace());
        let space_before = start > 0 && chars[start - 1].is_whitespace();
        if on_space {
            if end + 1 < chars.len() {
                end = class_run(chars, end + 1, big).1;
            } else if start > 0 {
                start = class_run(chars, start - 1, big).0;
            }
        } else if space_after {
            end = class_run(chars, end + 1, big).1;
        } else if space_before {
            start = class_run(chars, start - 1, big).0;
        }
    }
    let pos = |ch| TextPos {
        block: at.block,
        ch,
    };
    Some((pos(start), pos(end)))
}

/// `is as`: inclusive source range of the sentence at `at`, from the sentence
/// start at or before it to the char before the next start (or the block
/// end). Inner drops trailing whitespace, around keeps it. None when `at` is
/// not a char of a block with text.
pub fn sentence_range(l: &DocLayout, at: TextPos, around: bool) -> Option<(TextPos, TextPos)> {
    let chars = &l.blocks.get(at.block)?.chars;
    if at.ch >= chars.len() {
        return None;
    }
    let starts = sentence_starts(chars);
    if starts.is_empty() {
        return None;
    }
    let i = starts.partition_point(|&s| s <= at.ch);
    // In leading blanks before the first sentence, start at the block start.
    let start = i.checked_sub(1).map_or(0, |i| starts[i]);
    let mut end = starts.get(i).copied().unwrap_or(chars.len()) - 1;
    if !around {
        while end > start && chars[end].is_whitespace() {
            end -= 1;
        }
    }
    let pos = |ch| TextPos {
        block: at.block,
        ch,
    };
    Some((pos(start), pos(end)))
}

/// For `*` and `#`: the keyword (a run of letters, digits and `_`, as the
/// whole-word search sees words) under the cursor, or else the next keyword
/// after it in the same block. On decoration the cursor counts as being on
/// the next drawn char of its line. None on lines without text and when no
/// keyword follows.
pub fn word_under(l: &DocLayout, at: Pos) -> Option<String> {
    let v = l.lines.get(at.line)?;
    let chars = &l.blocks.get(v.block?)?.chars;
    let i = l.cell_index(at)?;
    let ch = v.cells[i..]
        .iter()
        .find_map(|c| c.ch)
        .or_else(|| v.cells.iter().rev().find_map(|c| c.ch))?;
    let first = (ch..chars.len()).find(|&i| is_word_char(chars[i]))?;
    let start = chars[..first]
        .iter()
        .rposition(|&c| !is_word_char(c))
        .map_or(0, |p| p + 1);
    let end = chars[first..]
        .iter()
        .position(|&c| !is_word_char(c))
        .map_or(chars.len(), |p| first + p);
    Some(chars[start..end].iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::DocumentElement;
    use crate::layout::test_util::*;

    fn lay(elements: Vec<DocumentElement>, width: u16) -> DocLayout {
        DocLayout::build(&doc(elements), width, &opts())
    }

    fn p(line: usize, col: u16) -> Pos {
        Pos { line, col }
    }

    fn tp(block: usize, ch: usize) -> TextPos {
        TextPos { block, ch }
    }

    /// Char index of `pat` in `s`.
    fn idx(s: &str, pat: &str) -> usize {
        s[..s.find(pat).expect("pattern")].chars().count()
    }

    fn starts(s: &str) -> Vec<usize> {
        sentence_starts(&s.chars().collect::<Vec<_>>())
    }

    #[test]
    fn classes() {
        assert_eq!(class(' ', false), CharClass::Space);
        assert_eq!(class('\t', true), CharClass::Space);
        assert_eq!(class('a', false), CharClass::Word);
        assert_eq!(class('_', false), CharClass::Word);
        assert_eq!(class('9', false), CharClass::Word);
        assert_eq!(class('.', false), CharClass::Punct);
        assert_eq!(class('.', true), CharClass::Word);
        assert_eq!(class('地', false), CharClass::Cjk);
        assert_eq!(class('地', true), CharClass::Word);
        assert_eq!(class('か', false), CharClass::Cjk);
        assert_eq!(class('カ', false), CharClass::Cjk);
        assert_eq!(class('한', false), CharClass::Cjk);
        assert_eq!(class('。', false), CharClass::Punct);
        assert_eq!(class('，', false), CharClass::Punct);
        assert_eq!(class('・', false), CharClass::Punct);
    }

    #[test]
    fn w_crosses_wrapped_lines_and_blocks() {
        let l = lay(vec![para("one two three four"), para("five")], 9);
        let texts: Vec<String> = l.lines.iter().map(line_text).collect();
        assert_eq!(texts, vec!["one two ", "three ", "four", "", "five"]);
        let mut pos = p(0, 0);
        let mut seen = Vec::new();
        for _ in 0..4 {
            pos = word_fwd(&l, pos, false, 1);
            seen.push(pos);
        }
        assert_eq!(seen, vec![p(0, 4), p(1, 0), p(2, 0), p(4, 0)]);
        assert_eq!(word_fwd(&l, p(0, 0), false, 4), p(4, 0));
        // Back again, and onto the ends of words.
        assert_eq!(word_back(&l, p(4, 0), false, 1), p(2, 0));
        assert_eq!(word_end(&l, p(1, 0), false, 1), p(1, 4));
        assert_eq!(word_end(&l, p(1, 4), false, 1), p(2, 3));
        assert_eq!(word_end_back(&l, p(4, 0), false, 1), p(2, 3));
    }

    #[test]
    fn w_e_b_ge_basic() {
        let l = lay(vec![para("foo.bar baz")], 40);
        assert_eq!(word_fwd(&l, p(0, 0), false, 1), p(0, 3));
        assert_eq!(word_fwd(&l, p(0, 3), false, 1), p(0, 4));
        assert_eq!(word_end(&l, p(0, 4), false, 1), p(0, 6));
        assert_eq!(word_back(&l, p(0, 6), false, 1), p(0, 4));
        assert_eq!(word_fwd(&l, p(0, 0), true, 1), p(0, 8));
        assert_eq!(word_end_back(&l, p(0, 8), false, 1), p(0, 6));
        // Big words and counts.
        assert_eq!(word_end(&l, p(0, 0), true, 1), p(0, 6));
        assert_eq!(word_back(&l, p(0, 8), true, 1), p(0, 0));
        assert_eq!(word_end_back(&l, p(0, 10), true, 1), p(0, 6));
        assert_eq!(word_fwd(&l, p(0, 0), false, 3), p(0, 8));
        assert_eq!(word_fwd(&l, p(0, 0), false, 0), p(0, 3));
        // The ends of the stream.
        assert_eq!(word_fwd(&l, p(0, 8), false, 1), p(0, 10));
        assert_eq!(word_fwd(&l, p(0, 10), false, 1), p(0, 10));
        assert_eq!(word_end(&l, p(0, 10), false, 1), p(0, 10));
        assert_eq!(word_back(&l, p(0, 0), false, 1), p(0, 0));
        assert_eq!(word_end_back(&l, p(0, 2), false, 1), p(0, 0));
    }

    #[test]
    fn cjk_chars_are_words() {
        let l = lay(vec![para("地磁 data")], 40);
        assert_eq!(word_fwd(&l, p(0, 0), false, 1), p(0, 2));
        assert_eq!(word_fwd(&l, p(0, 2), false, 1), p(0, 5));
        assert_eq!(word_end(&l, p(0, 0), false, 1), p(0, 2));
        assert_eq!(word_back(&l, p(0, 5), false, 1), p(0, 2));
        assert_eq!(word_end_back(&l, p(0, 5), false, 1), p(0, 2));
        assert_eq!(word_fwd(&l, p(0, 0), true, 1), p(0, 5));
    }

    #[test]
    fn word_split_across_lines_stays_one_word() {
        let l = lay(vec![para("abcdefghijkl mn")], 5);
        let texts: Vec<String> = l.lines.iter().map(line_text).collect();
        assert_eq!(texts, vec!["abcde", "fghij", "kl mn"]);
        assert_eq!(word_fwd(&l, p(0, 0), false, 1), p(2, 3));
        assert_eq!(word_end(&l, p(0, 0), false, 1), p(2, 1));
        assert_eq!(word_back(&l, p(2, 1), false, 1), p(0, 0));
    }

    #[test]
    fn w_on_table_rows_skips_tabs_and_follows_wrapped_cells() {
        let l = lay(
            vec![table(&[&["Name", "Value"], &["paleo magnetism", "x"]])],
            17,
        );
        assert_eq!(line_text(&l.lines[0]).trim_end(), "Name      │ Value");
        assert_eq!(line_text(&l.lines[2]).trim_end(), "paleo     │ x");
        assert_eq!(line_text(&l.lines[3]).trim_end(), "magnetism │");
        let mut pos = p(0, 0);
        let mut seen = Vec::new();
        for _ in 0..4 {
            pos = word_fwd(&l, pos, false, 1);
            seen.push(pos);
        }
        // As the screen reads, line by line.
        assert_eq!(seen, vec![p(0, 12), p(2, 0), p(2, 12), p(3, 0)]);
        assert_eq!(word_back(&l, p(3, 0), false, 1), p(2, 12));
        // The rule line between header and rows is skipped.
        assert_eq!(word_back(&l, p(2, 0), false, 1), p(0, 12));
    }

    #[test]
    fn motions_from_decoration_and_blank_lines() {
        let l = lay(vec![list(&["a point"], false), para("next")], 40);
        assert_eq!(line_text(&l.lines[0]), "• a point");
        // From the bullet: the nearest drawn char may be landed on.
        assert_eq!(word_fwd(&l, p(0, 0), false, 1), p(0, 2));
        assert_eq!(word_fwd(&l, p(0, 2), false, 1), p(0, 4));
        assert_eq!(word_end(&l, p(0, 0), false, 1), p(0, 2));
        // From the blank line after the list.
        assert_eq!(word_fwd(&l, p(1, 0), false, 1), p(2, 0));
        assert_eq!(word_back(&l, p(1, 0), false, 1), p(0, 4));
        assert_eq!(word_end_back(&l, p(1, 0), false, 1), p(0, 8));
        // Nothing after the last word: stay.
        assert_eq!(word_fwd(&l, p(2, 3), false, 1), p(2, 3));
    }

    #[test]
    fn find_in_block_and_repeat() {
        let l = lay(vec![para("a,b,c,d")], 40);
        let f = |from, kind, c, count, repeat| find_char(&l, from, kind, c, count, repeat);
        assert_eq!(f(p(0, 0), FindKind::F, ',', 1, false), Some(p(0, 1)));
        // `;` then `,`.
        assert_eq!(f(p(0, 1), FindKind::F, ',', 1, true), Some(p(0, 3)));
        assert_eq!(f(p(0, 3), FindKind::BackF, ',', 1, true), Some(p(0, 1)));
        assert_eq!(f(p(0, 0), FindKind::F, ',', 3, false), Some(p(0, 5)));
        assert_eq!(f(p(0, 0), FindKind::F, ',', 4, false), None);
        // `t,` stays put next to a ','; `;` skips it.
        assert_eq!(f(p(0, 0), FindKind::T, ',', 1, false), Some(p(0, 0)));
        assert_eq!(f(p(0, 0), FindKind::T, ',', 1, true), Some(p(0, 2)));
        assert_eq!(f(p(0, 2), FindKind::T, ',', 1, true), Some(p(0, 4)));
        // With a count the adjacent one counts, as in vim.
        assert_eq!(f(p(0, 0), FindKind::T, ',', 2, true), Some(p(0, 2)));
        // Backward.
        assert_eq!(f(p(0, 6), FindKind::BackF, ',', 1, false), Some(p(0, 5)));
        assert_eq!(f(p(0, 6), FindKind::BackF, ',', 2, false), Some(p(0, 3)));
        assert_eq!(f(p(0, 6), FindKind::BackT, ',', 1, false), Some(p(0, 6)));
        assert_eq!(f(p(0, 6), FindKind::BackT, ',', 1, true), Some(p(0, 4)));
        // Not found.
        assert_eq!(f(p(0, 0), FindKind::F, 'z', 1, false), None);
        assert_eq!(f(p(0, 0), FindKind::BackF, ',', 1, false), None);
        assert_eq!(f(p(0, 6), FindKind::T, ',', 1, false), None);
    }

    #[test]
    fn find_crosses_wrapped_lines_of_the_block() {
        let l = lay(vec![para("alpha beta gamma delta")], 11);
        assert_eq!(line_text(&l.lines[1]), "gamma delta");
        assert_eq!(
            find_char(&l, p(0, 0), FindKind::F, 'd', 1, false),
            Some(p(1, 6))
        );
        assert_eq!(
            find_char(&l, p(1, 1), FindKind::BackF, 'a', 1, false),
            Some(p(0, 9))
        );
        assert_eq!(
            find_char(&l, p(0, 6), FindKind::T, 'g', 1, false),
            Some(p(0, 10))
        );
    }

    #[test]
    fn find_reaches_the_wrapped_part_of_a_cell() {
        let l = lay(
            vec![table(&[&["Name", "Value"], &["paleo magnetism", "x"]])],
            17,
        );
        assert_eq!(
            find_char(&l, p(2, 0), FindKind::F, 't', 1, false),
            Some(p(3, 5))
        );
        assert_eq!(
            find_char(&l, p(2, 0), FindKind::F, 'x', 1, false),
            Some(p(2, 12))
        );
    }

    #[test]
    fn sentence_boundaries() {
        let s = "Smith et al. (2020) found poles. Fig. 3 shows them. Next one.";
        assert_eq!(starts(s), vec![0, idx(s, "Fig."), idx(s, "Next")]);
        let s = "J. Smith said. Then";
        assert_eq!(starts(s), vec![0, idx(s, "Then")]);
        assert_eq!(starts("e.g. this"), vec![0]);
        assert_eq!(starts("结束。下一句"), vec![0, 3]);
        let s = "  Leading. Next";
        assert_eq!(starts(s), vec![2, idx(s, "Next")]);
        let s = "Done? Yes! 3 more.";
        assert_eq!(starts(s), vec![0, idx(s, "Yes"), idx(s, "3")]);
        let s = "He left.” Then (as \"planned\"). \"Quote\" ends";
        assert_eq!(starts(s), vec![0, idx(s, "Then"), idx(s, "\"Quote")]);
        assert_eq!(starts("It ended. lower case"), vec![0]);
        let s = "See Eqs. 2 and Figs. 3–4, cf. Ref. 5 vs. Vol. 2. So";
        assert_eq!(starts(s), vec![0, idx(s, "So")]);
        let s = "Pole at 80 Ma. 地磁";
        assert_eq!(starts(s), vec![0, idx(s, "地")]);
        let s = "他说：“好。”然后！？走了";
        assert_eq!(starts(s), vec![0, idx(s, "然"), idx(s, "走")]);
        assert_eq!(starts(""), Vec::<usize>::new());
        assert_eq!(starts("   "), Vec::<usize>::new());
    }

    #[test]
    fn sentence_motions_cross_blocks() {
        let l = lay(vec![para("One. Two."), para("Three. Four.")], 40);
        assert_eq!(sentence_fwd(&l, p(0, 0), 1), p(0, 5));
        assert_eq!(sentence_fwd(&l, p(0, 5), 1), p(2, 0));
        assert_eq!(sentence_fwd(&l, p(2, 0), 1), p(2, 7));
        assert_eq!(sentence_fwd(&l, p(0, 0), 3), p(2, 7));
        assert_eq!(sentence_fwd(&l, p(1, 0), 1), p(2, 0));
        // Past the last sentence: the end of the text.
        assert_eq!(sentence_fwd(&l, p(2, 7), 1), p(2, 11));
        assert_eq!(sentence_back(&l, p(2, 7), 1), p(2, 0));
        assert_eq!(sentence_back(&l, p(2, 3), 1), p(2, 0));
        assert_eq!(sentence_back(&l, p(2, 0), 1), p(0, 5));
        assert_eq!(sentence_back(&l, p(1, 0), 1), p(0, 5));
        assert_eq!(sentence_back(&l, p(2, 7), 3), p(0, 0));
        assert_eq!(sentence_back(&l, p(0, 0), 1), p(0, 0));
    }

    #[test]
    fn sentence_motion_skips_abbreviations() {
        let s = "Smith et al. (2020) found poles. Fig. 3 shows them. Next one.";
        let l = lay(vec![para(s)], 100);
        let fig = idx(s, "Fig.") as u16;
        let next = idx(s, "Next") as u16;
        assert_eq!(sentence_fwd(&l, p(0, 0), 1), p(0, fig));
        assert_eq!(sentence_fwd(&l, p(0, fig), 1), p(0, next));
        assert_eq!(sentence_back(&l, p(0, next), 2), p(0, 0));
    }

    #[test]
    fn paragraph_motion_treats_table_as_one_stop() {
        let l = lay(
            vec![
                para("intro"),
                table(&[&["h1", "h2"], &["a", "b"], &["c", "d"]]),
                para("after"),
            ],
            40,
        );
        let starts: Vec<usize> = l.blocks.iter().map(|b| b.lines.start).collect();
        assert_eq!(starts, vec![0, 2, 4, 5, 7]);
        assert_eq!(para_fwd(&l, p(0, 0), 1), p(2, 0));
        assert_eq!(para_fwd(&l, p(2, 0), 1), p(7, 0));
        assert_eq!(para_fwd(&l, p(4, 0), 1), p(7, 0));
        assert_eq!(para_fwd(&l, p(0, 0), 2), p(7, 0));
        assert_eq!(para_fwd(&l, p(7, 0), 1), p(7, 0));
        assert_eq!(para_back(&l, p(7, 0), 1), p(2, 0));
        assert_eq!(para_back(&l, p(5, 0), 1), p(2, 0));
        assert_eq!(para_back(&l, p(2, 0), 1), p(0, 0));
        assert_eq!(para_back(&l, p(0, 0), 1), p(0, 0));
    }

    #[test]
    fn para_back_goes_to_start_then_previous() {
        let l = lay(vec![para("first"), para("one two three four five six")], 9);
        let texts: Vec<String> = l.lines.iter().map(line_text).collect();
        assert_eq!(
            texts,
            vec!["first", "", "one two ", "three ", "four five", "six"]
        );
        let start = para_back(&l, p(4, 2), 1);
        assert_eq!(start, p(2, 0));
        assert_eq!(para_back(&l, start, 1), p(0, 0));
        // A blank line belongs to the paragraph above.
        assert_eq!(para_back(&l, p(6, 0), 1), p(2, 0));
        assert_eq!(para_back(&l, p(4, 2), 2), p(0, 0));
    }

    #[test]
    fn para_fwd_stops_at_first_figure_row() {
        let mut o = opts();
        o.figure_rows.insert(1, 3);
        let l = DocLayout::build(&doc(vec![para("text"), figure("Fig. 1 Map")]), 30, &o);
        assert_eq!(para_fwd(&l, p(0, 0), 1), p(2, 0));
        assert_eq!(para_back(&l, p(5, 0), 1), p(2, 0));
    }

    #[test]
    fn section_motions_go_to_headings() {
        let l = lay(
            vec![
                heading(1, "Intro", None),
                para("text one"),
                heading(2, "Methods", None),
                para("text two"),
            ],
            40,
        );
        assert_eq!(l.headings[1].line, 6);
        assert_eq!(section_fwd(&l, p(0, 0), 1), p(6, 0));
        assert_eq!(section_fwd(&l, p(3, 3), 1), p(6, 0));
        assert_eq!(section_fwd(&l, p(6, 0), 1), p(8, 0));
        assert_eq!(section_fwd(&l, p(0, 0), 2), p(8, 0));
        assert_eq!(section_back(&l, p(8, 0), 1), p(6, 0));
        assert_eq!(section_back(&l, p(6, 5), 1), p(0, 0));
        assert_eq!(section_back(&l, p(8, 0), 2), p(0, 0));
        assert_eq!(section_back(&l, p(0, 0), 1), p(0, 0));
    }

    #[test]
    fn word_objects() {
        let l = lay(
            vec![
                para("alpha beta gamma"),
                para("foo.bar baz"),
                para("地磁 x"),
            ],
            40,
        );
        let r = |at, around, big| word_range(&l, at, around, big);
        assert_eq!(r(tp(0, 7), false, false), Some((tp(0, 6), tp(0, 9))));
        assert_eq!(r(tp(0, 7), true, false), Some((tp(0, 6), tp(0, 10))));
        assert_eq!(r(tp(0, 12), true, false), Some((tp(0, 10), tp(0, 15))));
        assert_eq!(r(tp(0, 5), false, false), Some((tp(0, 5), tp(0, 5))));
        assert_eq!(r(tp(0, 5), true, false), Some((tp(0, 5), tp(0, 9))));
        assert_eq!(r(tp(1, 1), false, false), Some((tp(1, 0), tp(1, 2))));
        assert_eq!(r(tp(1, 3), false, false), Some((tp(1, 3), tp(1, 3))));
        assert_eq!(r(tp(1, 1), false, true), Some((tp(1, 0), tp(1, 6))));
        assert_eq!(r(tp(1, 1), true, true), Some((tp(1, 0), tp(1, 7))));
        assert_eq!(r(tp(2, 0), false, false), Some((tp(2, 0), tp(2, 0))));
        assert_eq!(r(tp(2, 1), true, false), Some((tp(2, 1), tp(2, 2))));
        assert_eq!(r(tp(0, 99), false, false), None);
    }

    #[test]
    fn sentence_objects() {
        let l = lay(vec![para("One two. Three four. "), para("   ")], 40);
        let r = |at, around| sentence_range(&l, at, around);
        assert_eq!(r(tp(0, 1), false), Some((tp(0, 0), tp(0, 7))));
        assert_eq!(r(tp(0, 1), true), Some((tp(0, 0), tp(0, 8))));
        assert_eq!(r(tp(0, 8), false), Some((tp(0, 0), tp(0, 7))));
        assert_eq!(r(tp(0, 12), false), Some((tp(0, 9), tp(0, 19))));
        assert_eq!(r(tp(0, 12), true), Some((tp(0, 9), tp(0, 20))));
        assert_eq!(r(tp(1, 0), false), None);
    }

    #[test]
    fn word_under_cursor() {
        let l = lay(vec![para("(alpha) beta, gamma."), para("x")], 40);
        assert_eq!(word_under(&l, p(0, 0)).as_deref(), Some("alpha"));
        assert_eq!(word_under(&l, p(0, 3)).as_deref(), Some("alpha"));
        assert_eq!(word_under(&l, p(0, 6)).as_deref(), Some("beta"));
        assert_eq!(word_under(&l, p(0, 12)).as_deref(), Some("gamma"));
        assert_eq!(word_under(&l, p(0, 19)), None);
        assert_eq!(word_under(&l, p(1, 0)), None);
        let l = lay(vec![list(&["item one"], false)], 40);
        assert_eq!(word_under(&l, p(0, 0)).as_deref(), Some("item"));
    }

    #[test]
    fn nothing_panics_on_empty_or_out_of_range_input() {
        let empty = DocLayout::default();
        let only_rule = lay(vec![DocumentElement::PageBreak], 20);
        let mut o = opts();
        o.figure_rows.insert(2, 2);
        let full = DocLayout::build(
            &doc(vec![
                heading(1, "Title", None),
                para("One. Two words"),
                figure("Fig. 1"),
                table(&[&["名称", "值"], &["古地磁学研究进展与展望", "x"]]),
                code("fn main() {}"),
                text_box(&["boxed text"]),
            ]),
            12,
            &o,
        );
        let far = p(999, 999);
        for l in [&empty, &only_rule, &full] {
            for from in [p(0, 0), far, p(l.last_line(), 0)] {
                for count in [0, 1, 50] {
                    for big in [false, true] {
                        word_fwd(l, from, big, count);
                        word_back(l, from, big, count);
                        word_end(l, from, big, count);
                        word_end_back(l, from, big, count);
                    }
                    for kind in [FindKind::F, FindKind::BackF, FindKind::T, FindKind::BackT] {
                        find_char(l, from, kind, 'o', count, true);
                        find_char(l, from, kind, 'x', count, false);
                    }
                    sentence_fwd(l, from, count);
                    sentence_back(l, from, count);
                    para_fwd(l, from, count);
                    para_back(l, from, count);
                    section_fwd(l, from, count);
                    section_back(l, from, count);
                }
                word_under(l, from);
            }
            for at in [tp(0, 0), tp(0, 999), tp(999, 999)] {
                for around in [false, true] {
                    word_range(l, at, around, false);
                    word_range(l, at, around, true);
                    sentence_range(l, at, around);
                }
            }
        }
        let origin = Pos::default();
        assert_eq!(word_fwd(&empty, far, false, 1), origin);
        assert_eq!(word_back(&empty, far, false, 1), origin);
        assert_eq!(sentence_fwd(&empty, far, 1), origin);
        assert_eq!(para_fwd(&empty, far, 1), origin);
        assert_eq!(section_back(&empty, far, 1), origin);
        assert_eq!(find_char(&empty, far, FindKind::F, 'a', 1, false), None);
        assert_eq!(word_range(&empty, tp(0, 0), false, false), None);
        assert_eq!(sentence_range(&empty, tp(0, 0), true), None);
        assert_eq!(word_under(&empty, origin), None);
        // Every motion lands on a real line of the layout.
        for from in [p(0, 0), far] {
            assert!(word_fwd(&full, from, false, 3).line <= full.last_line());
            assert!(sentence_fwd(&full, from, 3).line <= full.last_line());
            assert!(para_fwd(&full, from, 3).line <= full.last_line());
        }
    }
}

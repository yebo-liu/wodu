//! Reader behaviour on synthetic documents.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::layout::test_util::*;
use crate::layout::{DocLayout, Pos, TextPos};
use crate::vim::{Command, Fold, Motion, Scroll, TextObject, VisualKind, YankTarget};

/// `n` one-line paragraphs "line {i}": paragraph i is on line 2i.
fn fixture(n: usize, width: u16, height: u16) -> (DocLayout, ReaderState) {
    let d = doc((0..n).map(|i| para(&format!("line {i}"))).collect());
    layout_of(d, width, height)
}

fn layout_of(d: crate::document::Document, width: u16, height: u16) -> (DocLayout, ReaderState) {
    let l = DocLayout::build(&d, width, &opts());
    let mut r = ReaderState::new(3);
    r.set_height(&l, height);
    // The motions here are cursor mode's (`c`); normal mode only scrolls.
    r.mode = Mode::Cursor;
    (l, r)
}

/// As `layout_of`, reading in normal mode (no cursor shown).
fn reading(d: crate::document::Document, width: u16, height: u16) -> (DocLayout, ReaderState) {
    let (l, mut r) = layout_of(d, width, height);
    r.mode = Mode::Normal;
    r.reading = true;
    (l, r)
}

fn mv(motion: Motion) -> Command {
    Command::Move {
        motion,
        count: None,
    }
}

fn mvn(motion: Motion, n: usize) -> Command {
    Command::Move {
        motion,
        count: Some(n),
    }
}

fn sc(scroll: Scroll, count: Option<usize>) -> Command {
    Command::Scroll { scroll, count }
}

fn yank(target: YankTarget) -> Command {
    Command::Yank {
        target,
        count: None,
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn search(r: &mut ReaderState, l: &DocLayout, forward: bool, text: &str) -> Outcome {
    r.apply(l, Command::StartSearch { forward });
    for c in text.chars() {
        r.prompt_key(l, key(KeyCode::Char(c)));
    }
    r.prompt_key(l, key(KeyCode::Enter))
}

fn yanked(o: Outcome) -> String {
    match o {
        Outcome::Yank(s) => s,
        other => panic!("expected a yank, got {other:?}"),
    }
}

#[test]
fn j_moves_and_keeps_scrolloff() {
    let (l, mut r) = fixture(50, 40, 10);
    for _ in 0..7 {
        r.apply(&l, mv(Motion::Down));
    }
    assert_eq!(r.cursor.line, 7);
    assert_eq!(r.top, 1);
}

#[test]
fn ctrl_e_keeps_cursor_on_screen() {
    let (l, mut r) = fixture(50, 40, 10);
    r.apply(&l, sc(Scroll::LineDown, Some(5)));
    assert_eq!(r.top, 5);
    assert_eq!(r.cursor.line, 8);
    r.apply(&l, sc(Scroll::LineUp, Some(5)));
    assert_eq!(r.top, 0);
    assert_eq!(r.cursor.line, 6);
}

#[test]
fn half_page_moves_view_and_cursor() {
    let (l, mut r) = fixture(50, 40, 10);
    let o = r.apply(&l, sc(Scroll::HalfDown, None));
    assert_eq!((r.top, r.cursor.line), (5, 8));
    assert_eq!(o, Outcome::Animate { from_top: 0 });
    r.apply(&l, sc(Scroll::HalfUp, None));
    assert_eq!((r.top, r.cursor.line), (0, 3));
}

#[test]
fn page_down_and_up() {
    let (l, mut r) = fixture(50, 40, 10);
    r.apply(&l, sc(Scroll::PageDown, None));
    assert_eq!(r.top, 8);
    assert_eq!(r.cursor.line, 11);
    r.apply(&l, sc(Scroll::PageUp, None));
    assert_eq!(r.top, 0);
    assert_eq!(r.cursor.line, 6);
}

#[test]
fn g_and_gg_and_percent() {
    let (l, mut r) = fixture(50, 40, 10);
    r.apply(&l, mv(Motion::FileEnd));
    assert_eq!(r.cursor.line, l.lines.len() - 1);
    r.apply(&l, mvn(Motion::FileEnd, 5));
    assert_eq!(r.cursor.line, 4);
    r.apply(&l, mvn(Motion::Percent, 50));
    assert_eq!(r.cursor.line, (l.lines.len() * 50).div_ceil(100) - 1);
    r.apply(&l, mv(Motion::FileStart));
    assert_eq!(r.cursor.line, 0);
}

#[test]
fn h_m_l_respect_scrolloff() {
    let (l, mut r) = fixture(50, 40, 10);
    r.apply(&l, sc(Scroll::LineDown, Some(10)));
    r.apply(&l, mv(Motion::WindowTop));
    assert_eq!(r.cursor.line, 13);
    r.apply(&l, mv(Motion::WindowBottom));
    assert_eq!(r.cursor.line, 16);
    r.apply(&l, mv(Motion::WindowMiddle));
    assert_eq!(r.cursor.line, 14);
}

#[test]
fn zt_zz_zb() {
    let (l, mut r) = fixture(50, 40, 10);
    r.apply(&l, mvn(Motion::FileEnd, 30));
    r.apply(&l, sc(Scroll::CursorTop, None));
    assert_eq!(r.top, 29 - 3);
    r.apply(&l, sc(Scroll::CursorCenter, None));
    assert_eq!(r.top, 29 - 5);
    r.apply(&l, sc(Scroll::CursorBottom, None));
    assert_eq!(r.top, 29 + 3 + 1 - 10);
}

#[test]
fn j_k_keep_wanted_column_and_dollar_sticks() {
    let (l, mut r) = layout_of(
        doc(vec![
            para("long line here"),
            para("ab"),
            para("long line here"),
        ]),
        40,
        20,
    );
    r.apply(&l, mvn(Motion::Right, 4));
    r.apply(&l, mvn(Motion::Down, 2));
    assert_eq!(r.cursor, Pos { line: 2, col: 1 });
    r.apply(&l, mvn(Motion::Down, 2));
    assert_eq!(r.cursor, Pos { line: 4, col: 4 });
    r.apply(&l, mv(Motion::LineEnd));
    assert_eq!(r.cursor.col, 13);
    r.apply(&l, mvn(Motion::Up, 2));
    assert_eq!(r.cursor, Pos { line: 2, col: 1 });
    r.apply(&l, mvn(Motion::Up, 2));
    assert_eq!(r.cursor, Pos { line: 0, col: 13 });
}

#[test]
fn figure_is_one_stop_for_j_and_k() {
    let d = doc(vec![para("a"), figure("Fig. 1"), para("b")]);
    let mut o = opts();
    o.figure_rows.insert(1, 4);
    let l = DocLayout::build(&d, 30, &o);
    let mut r = ReaderState::new(3);
    r.set_height(&l, 20);
    let mut lines = vec![];
    for _ in 0..4 {
        r.apply(&l, mv(Motion::Down));
        lines.push(r.cursor.line);
    }
    assert_eq!(lines, vec![1, 2, 6, 7]);
    r.apply(&l, mvn(Motion::Up, 2));
    assert_eq!(r.cursor.line, 2);
}

#[test]
fn cursor_on_figure_shows_whole_figure() {
    let mut els = vec![];
    for i in 0..10 {
        els.push(para(&format!("p{i}")));
    }
    els.push(figure("Fig"));
    els.push(para("after"));
    let d = doc(els);
    let mut o = opts();
    o.figure_rows.insert(10, 6);
    let l = DocLayout::build(&d, 30, &o);
    let mut r = ReaderState::new(1);
    r.set_height(&l, 10);
    r.apply(&l, mvn(Motion::Down, 20)); // onto the figure's first row (line 20)
    assert_eq!(r.cursor.line, 20);
    assert!(
        r.top + 10 > 25,
        "figure rows 20..=25 visible, top = {}",
        r.top
    );
}

#[test]
fn mark_and_return() {
    let (l, mut r) = fixture(50, 40, 10);
    r.apply(&l, mvn(Motion::FileEnd, 11));
    r.apply(&l, Command::SetMark('a'));
    r.apply(&l, mv(Motion::FileEnd));
    r.apply(
        &l,
        Command::JumpMark {
            mark: 'a',
            exact: false,
        },
    );
    assert_eq!(r.cursor.line, 10);
    r.apply(
        &l,
        Command::JumpMark {
            mark: '`',
            exact: true,
        },
    );
    assert_eq!(r.cursor.line, l.text_pos_line_of_last_block());
    let o = r.apply(
        &l,
        Command::JumpMark {
            mark: 'z',
            exact: false,
        },
    );
    assert!(matches!(o, Outcome::Message(_)));
}

trait LastBlockLine {
    fn text_pos_line_of_last_block(&self) -> usize;
}

impl LastBlockLine for DocLayout {
    /// The last line maps to the end of the last block (a blank line has no text).
    fn text_pos_line_of_last_block(&self) -> usize {
        self.screen_pos(self.text_pos(Pos {
            line: self.last_line(),
            col: 0,
        }))
        .line
    }
}

#[test]
fn jumplist_ctrl_o_ctrl_i() {
    let (l, mut r) = fixture(50, 40, 10);
    let last = l.text_pos_line_of_last_block();
    r.apply(&l, mv(Motion::FileEnd));
    r.apply(&l, mv(Motion::FileStart));
    r.apply(&l, mvn(Motion::FileEnd, 21)); // line 20
    let mut seen = vec![];
    for cmd in [
        Command::JumpOlder { count: None },
        Command::JumpOlder { count: None },
        Command::JumpNewer { count: None },
        Command::JumpNewer { count: None },
    ] {
        r.apply(&l, cmd);
        seen.push(r.cursor.line);
    }
    assert_eq!(seen, vec![0, last, 0, 20]);
    let o = r.apply(&l, Command::JumpNewer { count: None });
    assert!(matches!(o, Outcome::Message(_)));
}

#[test]
fn jump_truncates_forward_list() {
    let (l, mut r) = fixture(50, 40, 10);
    r.apply(&l, mv(Motion::FileEnd));
    r.apply(&l, Command::JumpOlder { count: None });
    assert_eq!(r.cursor.line, 0);
    r.apply(&l, mvn(Motion::FileEnd, 10));
    let o = r.apply(&l, Command::JumpNewer { count: None });
    assert!(matches!(o, Outcome::Message(_)));
    assert_eq!(r.cursor.line, 9);
}

#[test]
fn search_prompt_incremental_and_cancel() {
    let (l, mut r) = fixture(50, 40, 10);
    r.apply(&l, Command::StartSearch { forward: true });
    assert_eq!(r.mode, Mode::Prompt);
    for c in "line 30".chars() {
        r.prompt_key(&l, key(KeyCode::Char(c)));
    }
    assert_eq!(r.cursor.line, 60);
    assert!(r.top <= 60 && 60 < r.top + 10);
    r.prompt_key(&l, key(KeyCode::Esc));
    assert_eq!(r.mode, Mode::Normal);
    assert_eq!((r.cursor.line, r.top), (0, 0));
    assert!(r.search.matches.is_empty());
}

#[test]
fn search_accept_n_and_wrap() {
    let (l, mut r) = fixture(12, 40, 10);
    search(&mut r, &l, true, "line 1");
    assert_eq!(r.cursor.line, 2);
    assert_eq!(r.search.matches.len(), 3);
    let mut seen = vec![];
    let mut last = Outcome::None;
    for _ in 0..3 {
        last = r.apply(
            &l,
            Command::SearchNext {
                reverse: false,
                count: None,
            },
        );
        seen.push(r.cursor.line);
    }
    assert_eq!(seen, vec![20, 22, 2]);
    assert!(matches!(last, Outcome::Message(ref m) if m.contains("BOTTOM")));
    // The jump back works: Ctrl-o returns to before the search.
    r.apply(&l, Command::JumpOlder { count: None });
    assert_eq!(r.cursor.line, 22);
}

#[test]
fn search_not_found_and_empty_history() {
    let (l, mut r) = fixture(5, 40, 10);
    let o = search(&mut r, &l, true, "zebra");
    assert!(matches!(o, Outcome::Message(ref m) if m.contains("not found")));
    assert_eq!(r.cursor.line, 0);
    let o = r.apply(
        &l,
        Command::SearchNext {
            reverse: false,
            count: None,
        },
    );
    assert!(matches!(o, Outcome::Message(_)));
}

#[test]
fn backward_search_and_capital_n() {
    let (l, mut r) = fixture(12, 40, 10);
    r.apply(&l, mvn(Motion::FileEnd, 21)); // line 20: "line 10"
    search(&mut r, &l, false, "line 1");
    assert_eq!(r.cursor.line, 2);
    r.apply(
        &l,
        Command::SearchNext {
            reverse: true,
            count: None,
        },
    );
    assert_eq!(r.cursor.line, 20);
}

#[test]
fn star_and_hash_search_the_word_under_cursor() {
    let (l, mut r) = layout_of(doc(vec![para("pole poles pole")]), 40, 10);
    r.apply(
        &l,
        Command::SearchWord {
            forward: true,
            count: None,
        },
    );
    assert_eq!(r.cursor, Pos { line: 0, col: 11 });
    assert_eq!(r.search.matches.len(), 2);
    r.apply(
        &l,
        Command::SearchWord {
            forward: false,
            count: None,
        },
    );
    assert_eq!(r.cursor, Pos { line: 0, col: 0 });
}

#[test]
fn history_recall_with_up() {
    let (l, mut r) = fixture(5, 40, 10);
    search(&mut r, &l, true, "line 1");
    search(&mut r, &l, true, "line 2");
    r.apply(&l, Command::StartSearch { forward: true });
    r.prompt_key(&l, key(KeyCode::Up));
    assert_eq!(r.search.prompt.as_ref().unwrap().edit.text, "line 2");
    r.prompt_key(&l, key(KeyCode::Up));
    assert_eq!(r.search.prompt.as_ref().unwrap().edit.text, "line 1");
    r.prompt_key(&l, key(KeyCode::Down));
    assert_eq!(r.search.prompt.as_ref().unwrap().edit.text, "line 2");
}

fn wrapped_para() -> (DocLayout, ReaderState) {
    // "alpha beta " / "gamma delta"
    layout_of(doc(vec![para("alpha beta gamma delta")]), 11, 10)
}

#[test]
fn visual_char_yank_joins_wrapped_lines() {
    let (l, mut r) = wrapped_para();
    r.apply(&l, Command::Visual(VisualKind::Char));
    r.apply(&l, mv(Motion::Down));
    r.apply(&l, mv(Motion::WordEnd { big: false }));
    assert_eq!(r.selection().map(|s| s.1), Some(Pos { line: 1, col: 4 }));
    let o = r.apply(&l, yank(YankTarget::Selection));
    assert_eq!(yanked(o), "alpha beta gamma");
    assert_eq!(r.mode, Mode::Normal);
    assert_eq!(r.cursor, Pos { line: 0, col: 0 });
}

#[test]
fn visual_line_yank_spans_blocks() {
    let (l, mut r) = fixture(3, 40, 10);
    r.apply(&l, Command::Visual(VisualKind::Line));
    r.apply(&l, mvn(Motion::Down, 2));
    let o = r.apply(&l, yank(YankTarget::Selection));
    assert_eq!(yanked(o), "line 0\n\nline 1");
}

#[test]
fn yank_paragraph_word_and_sentence_objects() {
    let (l, mut r) = wrapped_para();
    r.apply(&l, mv(Motion::Down));
    let o = r.apply(
        &l,
        yank(YankTarget::Object(TextObject::Paragraph { around: false })),
    );
    assert_eq!(yanked(o), "alpha beta gamma delta");

    let (l, mut r) = layout_of(doc(vec![para("alpha beta gamma")]), 40, 10);
    r.apply(&l, mvn(Motion::Right, 7));
    let iw = r.apply(
        &l,
        yank(YankTarget::Object(TextObject::Word {
            around: false,
            big: false,
        })),
    );
    assert_eq!(yanked(iw), "beta");
    let aw = r.apply(
        &l,
        yank(YankTarget::Object(TextObject::Word {
            around: true,
            big: false,
        })),
    );
    assert_eq!(yanked(aw), "beta ");

    let (l, mut r) = layout_of(doc(vec![para("One. Two two. Three.")]), 40, 10);
    r.apply(&l, mvn(Motion::Right, 5));
    let is = r.apply(
        &l,
        yank(YankTarget::Object(TextObject::Sentence { around: false })),
    );
    assert_eq!(yanked(is), "Two two.");
}

#[test]
fn yank_with_motions_and_yy() {
    let (l, mut r) = wrapped_para();
    let o = r.apply(
        &l,
        Command::Yank {
            target: YankTarget::Motion(Motion::WordFwd { big: false }),
            count: Some(2),
        },
    );
    assert_eq!(yanked(o), "alpha beta ");
    let o = r.apply(&l, yank(YankTarget::Motion(Motion::WordEnd { big: false })));
    assert_eq!(yanked(o), "alpha");
    let o = r.apply(&l, yank(YankTarget::Line));
    assert_eq!(yanked(o), "alpha beta ");
    assert_eq!(r.cursor, Pos { line: 0, col: 0 });
}

#[test]
fn select_object_enters_visual() {
    let (l, mut r) = layout_of(doc(vec![para("alpha beta gamma")]), 40, 10);
    r.apply(&l, mvn(Motion::Right, 7));
    r.apply(
        &l,
        Command::SelectObject(TextObject::Word {
            around: false,
            big: false,
        }),
    );
    assert_eq!(
        r.selection(),
        Some((
            Pos { line: 0, col: 6 },
            Pos { line: 0, col: 9 },
            VisualKind::Char
        ))
    );
}

#[test]
fn escape_and_swap_in_visual() {
    let (l, mut r) = layout_of(doc(vec![para("alpha beta gamma")]), 40, 10);
    r.apply(&l, Command::Visual(VisualKind::Char));
    r.apply(&l, mv(Motion::WordFwd { big: false }));
    r.apply(&l, Command::SwapVisualEnds);
    assert_eq!(r.cursor, Pos { line: 0, col: 0 });
    r.apply(&l, Command::Escape);
    assert_eq!(r.mode, Mode::Normal);
    r.apply(&l, Command::Visual(VisualKind::Line));
    r.apply(&l, Command::Visual(VisualKind::Line));
    assert_eq!(r.mode, Mode::Normal);
}

#[test]
fn relayout_keeps_the_cursor_on_its_text() {
    let d = doc(vec![para(
        "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu",
    )]);
    let narrow = DocLayout::build(&d, 12, &opts());
    let wide = DocLayout::build(&d, 40, &opts());
    let mut r = ReaderState::new(3);
    r.set_height(&narrow, 10);
    r.apply(&narrow, mvn(Motion::Down, 3));
    let before = narrow.text_pos(r.cursor);
    r.relayout(&narrow, &wide);
    assert_eq!(wide.text_pos(r.cursor), before);
}

#[test]
fn goto_heading_shows_it_at_the_top() {
    let mut els = vec![];
    for i in 0..30 {
        els.push(para(&format!("p{i}")));
    }
    els.push(heading(1, "Results", None));
    let (l, mut r) = layout_of(doc(els), 40, 10);
    let line = l.headings[0].line;
    r.goto_heading(&l, line);
    assert_eq!(r.cursor.line, line);
    assert_eq!(r.top, line - 3);
    r.apply(&l, Command::JumpOlder { count: None });
    assert_eq!(r.cursor.line, 0);
}

#[test]
fn empty_document_is_safe() {
    let l = DocLayout::default();
    let mut r = ReaderState::new(3);
    r.set_height(&l, 10);
    for cmd in [
        mv(Motion::Down),
        mv(Motion::FileEnd),
        sc(Scroll::PageDown, None),
        yank(YankTarget::Line),
        Command::SearchWord {
            forward: true,
            count: None,
        },
    ] {
        assert_eq!(r.apply(&l, cmd), Outcome::None);
    }
    assert_eq!(r.apply(&l, Command::Quit), Outcome::Quit);
    let _ = TextPos::default();
}

#[test]
fn first_non_blank_skips_markers_and_bullets() {
    let d = doc(vec![heading(1, "Intro", None), list(&["point"], false)]);
    let (l, mut r) = layout_of(d, 40, 10);
    r.apply(&l, mv(Motion::FirstNonBlank));
    assert_eq!(l.text_pos(r.cursor), TextPos { block: 0, ch: 0 });
    r.goto_heading(&l, 0);
    assert_eq!(l.text_pos(r.cursor), TextPos { block: 0, ch: 0 });
    r.apply(&l, mvn(Motion::Down, 3));
    r.apply(&l, mv(Motion::FirstNonBlank));
    assert_eq!(l.text_pos(r.cursor), TextPos { block: 1, ch: 0 });
}

#[test]
fn section_and_paragraph_motions_land_on_text() {
    let d = doc(vec![
        para("intro"),
        heading(1, "Methods", Some("2")),
        list(&["step"], false),
    ]);
    let (l, mut r) = layout_of(d, 40, 10);
    r.apply(&l, mv(Motion::SectionFwd));
    assert_eq!(l.text_pos(r.cursor), TextPos { block: 1, ch: 0 });
    r.apply(&l, mv(Motion::ParaFwd));
    assert_eq!(l.text_pos(r.cursor), TextPos { block: 2, ch: 0 });
    r.apply(&l, mv(Motion::ParaBack));
    assert_eq!(l.text_pos(r.cursor), TextPos { block: 1, ch: 0 });
}

fn ch(c: char) -> KeyEvent {
    key(KeyCode::Char(c))
}

#[test]
fn label_jump_by_pattern_and_label() {
    let d = doc(vec![para("alpha"), para("beta"), para("alpine")]);
    let (l, mut r) = layout_of(d, 40, 10);
    r.apply(&l, Command::Flash { visual: false });
    assert_eq!(r.mode, Mode::Label);
    r.label_key(&l, ch('a'));
    r.label_key(&l, ch('l'));
    let s = r.labels.as_ref().unwrap();
    // "alpha" at the cursor is not labelled; "alpine" on line 4 is.
    assert_eq!(s.matches.len(), 2);
    assert_eq!(s.labels.len(), 1);
    let key = s.labels[0].key;
    r.label_key(&l, ch(key));
    assert_eq!(r.mode, Mode::Cursor);
    assert_eq!(r.cursor, Pos { line: 4, col: 0 });
    // The jump is recorded.
    r.apply(&l, Command::JumpOlder { count: None });
    assert_eq!(r.cursor, Pos { line: 0, col: 0 });
}

#[test]
fn label_enter_esc_and_not_found() {
    let d = doc(vec![para("one"), para("two"), para("one")]);
    let (l, mut r) = layout_of(d, 40, 10);
    r.apply(&l, Command::Flash { visual: false });
    r.label_key(&l, ch('o'));
    r.label_key(&l, key(KeyCode::Enter));
    assert_eq!(r.cursor.line, 2);
    r.apply(&l, Command::Flash { visual: false });
    r.label_key(&l, key(KeyCode::Esc));
    assert_eq!(r.mode, Mode::Cursor);
    assert_eq!(r.cursor.line, 2);
    r.apply(&l, Command::Flash { visual: false });
    let out = r.label_key(&l, ch('z'));
    assert_eq!(out, Outcome::Message("Pattern not found: z".into()));
    assert_eq!(r.mode, Mode::Cursor);
}

#[test]
fn flash_visual_starts_a_selection_at_the_label() {
    let d = doc(vec![para("one"), para("two"), para("three")]);
    let (l, mut r) = reading(d, 40, 10);
    r.apply(&l, Command::Flash { visual: true });
    r.label_key(&l, ch('t'));
    r.label_key(&l, ch('w'));
    let key = r.labels.as_ref().unwrap().labels[0].key;
    r.label_key(&l, ch(key));
    assert_eq!(
        r.mode,
        Mode::Visual {
            kind: VisualKind::Char,
            anchor: Pos { line: 2, col: 0 }
        }
    );
    r.apply(&l, mv(Motion::LineEnd));
    let text = yanked(r.apply(&l, yank(YankTarget::Selection)));
    assert_eq!(text, "two");
}

// --- Folds -----------------------------------------------------------------

/// The reader plus the document, rebuilding the layout with the reader's folds
/// after each command the way the app does when `refold` is set.
struct Folding {
    d: crate::document::Document,
    l: DocLayout,
    r: ReaderState,
}

impl Folding {
    /// 0 "One", 3 "alpha", 6 "Sub", 8 "beta", 11 "Two", 14 "gamma".
    fn new() -> Self {
        Self::of(doc(vec![
            heading(1, "One", None),
            para("alpha"),
            heading(2, "Sub", None),
            para("beta"),
            heading(1, "Two", None),
            para("gamma"),
        ]))
    }

    fn of(d: crate::document::Document) -> Self {
        let (l, r) = layout_of(d.clone(), 40, 10);
        Self { d, l, r }
    }

    fn sync(&mut self) {
        if self.r.refold {
            self.r.refold = false;
            let mut o = opts();
            o.folds = self.r.folds.iter().copied().collect();
            let new = DocLayout::build(&self.d, 40, &o);
            self.r.refolded(&self.l, &new);
            self.l = new;
        }
    }

    fn cmd(&mut self, c: Command) -> Outcome {
        let o = self.r.apply(&self.l, c);
        self.sync();
        o
    }

    fn fold(&mut self, f: Fold) -> Outcome {
        self.cmd(Command::Fold(f))
    }

    fn at(&mut self, line: usize) {
        self.cmd(mvn(Motion::FileEnd, line + 1));
        assert_eq!(self.r.cursor.line, line);
    }

    fn closed(&self) -> Vec<usize> {
        self.r.folds.iter().copied().collect()
    }

    fn texts(&self) -> Vec<String> {
        self.l.lines.iter().map(line_text).collect()
    }

    fn cursor_text(&self) -> String {
        line_text(&self.l.lines[self.r.cursor.line])
    }
}

fn e490() -> Outcome {
    Outcome::Message("E490: No fold found".into())
}

#[test]
fn zc_from_the_body_closes_the_innermost_open_section() {
    let mut f = Folding::new();
    f.at(8); // "beta", inside Sub
    assert_eq!(f.fold(Fold::Close), Outcome::None);
    assert_eq!(f.closed(), vec![2]);
    assert_eq!(f.r.cursor, Pos { line: 6, col: 0 });
    assert_eq!(f.cursor_text(), "Sub  ⋯ 2 lines");
    // On the closed heading, zc closes the enclosing section.
    f.fold(Fold::Close);
    assert_eq!(f.closed(), vec![0, 2]);
    assert_eq!(f.r.cursor, Pos { line: 0, col: 0 });
    assert_eq!(f.cursor_text(), "One  ⋯ 7 lines");
    // Nothing left to close around the cursor.
    assert_eq!(f.fold(Fold::Close), e490());
    assert_eq!(f.closed(), vec![0, 2]);

    let mut f = Folding::new();
    f.at(3); // "alpha", in One but not in Sub
    f.fold(Fold::Close);
    assert_eq!(f.closed(), vec![0]);
    assert_eq!(
        f.texts(),
        vec!["One  ⋯ 7 lines", "", "Two", &"─".repeat(40), "", "gamma"]
    );
}

#[test]
fn zc_on_a_heading_line_closes_its_own_section() {
    let mut f = Folding::new();
    f.at(6);
    f.fold(Fold::Close);
    assert_eq!(f.closed(), vec![2]);
    assert_eq!(f.r.cursor.line, 6);
    let mut f = Folding::new();
    f.at(13); // the blank line under "Two" belongs to Two
    f.fold(Fold::Close);
    assert_eq!(f.closed(), vec![4]);
    assert_eq!(f.cursor_text(), "Two  ⋯ 2 lines");
}

#[test]
fn zc_skips_a_heading_with_nothing_to_hide() {
    let mut f = Folding::of(doc(vec![
        heading(1, "One", None),
        para("alpha"),
        heading(2, "Empty", None),
        heading(2, "Sub", None),
        para("beta"),
    ]));
    f.at(6); // "Empty"
    f.fold(Fold::Close);
    assert_eq!(f.closed(), vec![0]);
}

#[test]
fn zo_opens_the_fold_under_the_cursor_and_keeps_nested_state() {
    let mut f = Folding::new();
    f.at(8);
    f.fold(Fold::Close);
    f.fold(Fold::Close);
    assert_eq!(f.closed(), vec![0, 2]);
    assert_eq!(f.fold(Fold::Open), Outcome::None);
    assert_eq!(f.closed(), vec![2]);
    assert_eq!(f.r.cursor.line, 0);
    assert_eq!(line_text(&f.l.lines[6]), "Sub  ⋯ 2 lines");
    f.at(6);
    f.fold(Fold::Open);
    assert!(f.closed().is_empty());
    assert_eq!(f.l.lines.len(), 15);
    // Nothing closed: E490, and no relayout asked for.
    assert_eq!(f.fold(Fold::Open), e490());
    assert!(!f.r.refold);
}

#[test]
fn za_toggles() {
    let mut f = Folding::new();
    f.at(2);
    f.fold(Fold::Toggle);
    assert_eq!(f.closed(), vec![0]);
    assert_eq!(f.r.cursor.line, 0);
    f.fold(Fold::Toggle);
    assert!(f.closed().is_empty());
    assert_eq!(f.r.cursor.line, 0);
}

#[test]
fn recursive_folds_cover_nested_sections() {
    let mut f = Folding::new();
    f.at(2);
    f.fold(Fold::CloseRecursive);
    assert_eq!(f.closed(), vec![0, 2]);
    f.fold(Fold::OpenRecursive);
    assert!(f.closed().is_empty());
    f.fold(Fold::ToggleRecursive);
    assert_eq!(f.closed(), vec![0, 2]);
    f.fold(Fold::ToggleRecursive);
    assert!(f.closed().is_empty());
    // zO on a closed child leaves its parent alone.
    f.at(6);
    f.fold(Fold::Close);
    f.at(8);
    f.fold(Fold::Close);
    assert_eq!(f.closed(), vec![2, 4]);
    f.at(6);
    f.fold(Fold::OpenRecursive);
    assert_eq!(f.closed(), vec![4]);
}

#[test]
fn zm_closes_all_and_zr_opens_all() {
    let mut f = Folding::new();
    f.at(8);
    f.fold(Fold::CloseAll);
    assert_eq!(f.closed(), vec![0, 2, 4]);
    assert_eq!(f.texts(), vec!["One  ⋯ 7 lines", "", "Two  ⋯ 2 lines"]);
    assert_eq!(f.r.cursor.line, 0);
    f.fold(Fold::OpenAll);
    assert!(f.closed().is_empty());
    assert_eq!(f.l.lines.len(), 15);
}

#[test]
fn zm_and_zr_step_the_fold_level() {
    let mut f = Folding::new();
    f.fold(Fold::More); // level 2 -> 1
    assert_eq!(f.closed(), vec![2]);
    f.fold(Fold::More); // 1 -> 0
    assert_eq!(f.closed(), vec![0, 2, 4]);
    f.fold(Fold::More); // stays at 0
    assert_eq!(f.closed(), vec![0, 2, 4]);
    f.fold(Fold::Less); // 0 -> 1
    assert_eq!(f.closed(), vec![2]);
    f.fold(Fold::Less); // 1 -> 2
    assert!(f.closed().is_empty());
    f.fold(Fold::Less);
    assert!(f.closed().is_empty());
    // After a manual zc on a level-1 heading the level is 0.
    f.at(2);
    f.fold(Fold::Close);
    assert_eq!(f.closed(), vec![0]);
    f.fold(Fold::Less);
    assert_eq!(f.closed(), vec![2]);
}

#[test]
fn no_fold_before_the_first_heading() {
    let mut f = Folding::of(doc(vec![para("front"), heading(1, "A", None), para("a")]));
    assert_eq!(f.fold(Fold::Close), e490());
    assert_eq!(f.fold(Fold::Open), e490());
    assert_eq!(f.fold(Fold::Toggle), e490());
    assert_eq!(f.fold(Fold::CloseRecursive), e490());
    assert!(f.closed().is_empty());
    assert_eq!(f.fold(Fold::CloseAll), Outcome::None);
    assert_eq!(f.closed(), vec![1]);
}

#[test]
fn search_next_into_a_closed_fold_opens_it() {
    let mut f = Folding::new();
    search(&mut f.r, &f.l, true, "beta");
    f.sync();
    assert_eq!(f.r.cursor, Pos { line: 8, col: 0 });
    f.cmd(mv(Motion::FileStart));
    f.fold(Fold::CloseAll);
    assert_eq!(f.closed(), vec![0, 2, 4]);
    let o = f.cmd(Command::SearchNext {
        reverse: false,
        count: None,
    });
    assert_eq!(o, Outcome::None);
    // One and Sub hide "beta" and open; Two stays closed.
    assert_eq!(f.closed(), vec![4]);
    assert!(!f.r.refold);
    assert_eq!(f.r.cursor, Pos { line: 8, col: 0 });
    assert_eq!(f.cursor_text(), "beta");
    assert!(f.r.top <= 8 && 8 < f.r.top + 10);
    // The jump was recorded from the closed heading.
    f.cmd(Command::JumpOlder { count: None });
    assert_eq!(f.r.cursor, Pos { line: 0, col: 0 });
}

#[test]
fn search_into_a_closed_fold_from_the_prompt_opens_it() {
    let mut f = Folding::new();
    f.at(3);
    f.fold(Fold::Close);
    search(&mut f.r, &f.l, true, "alpha");
    assert!(f.r.refold);
    f.sync();
    assert!(f.closed().is_empty());
    assert_eq!(f.r.cursor, Pos { line: 3, col: 0 });
}

#[test]
fn mark_jump_into_a_closed_fold_opens_it() {
    let mut f = Folding::new();
    f.at(8);
    f.cmd(mvn(Motion::Right, 2));
    f.cmd(Command::SetMark('a'));
    f.cmd(mv(Motion::FileStart));
    f.fold(Fold::CloseAll);
    f.cmd(Command::JumpMark {
        mark: 'a',
        exact: true,
    });
    assert_eq!(f.closed(), vec![4]);
    assert_eq!(f.r.cursor, Pos { line: 8, col: 2 });
    f.fold(Fold::CloseAll);
    assert_eq!(f.r.cursor.line, 0);
    f.cmd(Command::JumpMark {
        mark: 'a',
        exact: false,
    });
    assert_eq!(f.closed(), vec![4]);
    assert_eq!(f.r.cursor, Pos { line: 8, col: 0 });
}

#[test]
fn j_and_k_step_over_a_closed_fold() {
    let mut f = Folding::new();
    f.at(2);
    f.fold(Fold::Close);
    let mut lines = vec![];
    for _ in 0..2 {
        f.cmd(mv(Motion::Down));
        lines.push(f.r.cursor.line);
    }
    assert_eq!(lines, vec![1, 2]);
    assert_eq!(f.cursor_text(), "Two");
    f.cmd(mvn(Motion::Up, 2));
    assert_eq!(f.r.cursor.line, 0);
}

#[test]
fn folding_keeps_the_cursor_row_on_screen() {
    let mut els: Vec<_> = (0..20).map(|i| para(&format!("p{i}"))).collect();
    els.push(heading(1, "H", None));
    els.extend((0..10).map(|i| para(&format!("q{i}"))));
    els.push(heading(1, "I", None));
    let mut f = Folding::of(doc(els));
    f.at(54); // q5
    let row = f.r.cursor.line - f.r.top;
    f.fold(Fold::Close);
    assert_eq!(f.closed(), vec![20]);
    assert_eq!(f.r.cursor.line, 41);
    assert_eq!(f.r.cursor.line - f.r.top, row);
}

#[test]
fn yy_on_a_closed_fold_yanks_its_text() {
    let d = doc(vec![
        heading(1, "One", None),
        para("alpha"),
        para("beta"),
        heading(1, "Two", None),
    ]);
    let mut o = opts();
    o.folds.insert(0);
    let l = DocLayout::build(&d, 40, &o);
    let mut r = ReaderState::new(3);
    r.set_height(&l, 10);
    let text = yanked(r.apply(&l, yank(YankTarget::Line)));
    assert_eq!(text, "One\n\nalpha\n\nbeta");
}

#[test]
fn picker_previews_leave_the_jump_list_alone_and_its_choice_returns_with_ctrl_o() {
    let (l, mut r) = fixture(60, 40, 10);
    let at = |block| TextPos { block, ch: 0 };
    r.goto_text(&l, at(5), false);
    let (from, top) = (
        l.text_pos(r.cursor),
        l.text_pos(Pos {
            line: r.top,
            col: 0,
        }),
    );
    // Previews show the place near the top and record nothing.
    r.preview(&l, at(40));
    assert_eq!(r.cursor.line, 80);
    assert_eq!(r.top, 80 - 3);
    r.preview(&l, at(30));
    // Esc: back where the reader was.
    r.restore_view(&l, from, top);
    assert_eq!(l.text_pos(r.cursor), from);
    assert_eq!(r.top, l.screen_pos(top).line);
    r.apply(&l, Command::JumpOlder { count: None });
    assert_eq!(l.text_pos(r.cursor), from, "no jump was recorded");
    // Enter: the jump list remembers where the reader was, not the previews.
    r.preview(&l, at(50));
    r.jump_from(&l, from, at(30));
    assert_eq!(l.text_pos(r.cursor), at(30));
    r.apply(&l, Command::JumpOlder { count: None });
    assert_eq!(l.text_pos(r.cursor), from);
}

#[test]
fn bracket_f_t_and_e_move_between_figures_tables_and_equations() {
    let image = || crate::document::DocumentElement::Image {
        description: "map".into(),
        width: None,
        height: None,
        relationship_id: None,
        image_path: None,
    };
    let d = doc(vec![
        para("Intro."),
        image(),
        para("Figure 1. A map."),
        table(&[&["a", "b"], &["1", "2"]]),
        para("Middle."),
        image(),
        crate::document::DocumentElement::Equation {
            latex: "E = mc^2".into(),
            fallback: String::new(),
        },
    ]);
    let (l, mut r) = layout_of(d, 40, 20);
    let jump = |r: &mut ReaderState, kind, forward| {
        r.apply(&l, mv(Motion::Review { kind, forward }));
        l.blocks[l.text_pos(r.cursor).block].kind
    };
    use crate::layout::BlockKind;
    use crate::vim::ReviewKind as K;
    assert_eq!(jump(&mut r, K::Figure, true), BlockKind::Figure);
    assert_eq!(jump(&mut r, K::Table, true), BlockKind::TableRow);
    assert_eq!(jump(&mut r, K::Figure, true), BlockKind::Figure);
    assert_eq!(jump(&mut r, K::Equation, true), BlockKind::Equation);
    assert_eq!(jump(&mut r, K::Figure, false), BlockKind::Figure);
    r.apply(
        &l,
        mvn(
            Motion::Review {
                kind: K::Figure,
                forward: false,
            },
            1,
        ),
    );
    assert_eq!(
        l.text_pos(r.cursor).block,
        l.blocks
            .iter()
            .position(|b| b.kind == BlockKind::Figure)
            .unwrap()
    );
}

// --- Reading in normal mode (Zotero Vim Plus) --------------------------------

/// Paragraphs "line {i}", with a comment on paragraph `commented` (comment 0).
fn commented_doc(n: usize, commented: usize) -> crate::document::Document {
    use crate::document::{Comment, DocumentElement, FormattedRun, RunMeta};
    let mut d = doc((0..n)
        .map(|i| {
            if i == commented {
                DocumentElement::Paragraph {
                    runs: vec![
                        run("see "),
                        FormattedRun {
                            meta: RunMeta {
                                comments: vec![0],
                                ..RunMeta::default()
                            },
                            ..run("this")
                        },
                    ],
                }
            } else {
                para(&format!("line {i}"))
            }
        })
        .collect());
    d.comments.push(Comment {
        id: 0,
        author: "A".into(),
        date: String::new(),
        text: "Check.".into(),
        parent: None,
        done: false,
    });
    d
}

fn comment_jump(forward: bool) -> Command {
    mv(Motion::Review {
        kind: crate::vim::ReviewKind::Comment,
        forward,
    })
}

#[test]
fn normal_scroll_parks_the_cursor_below_the_top() {
    let (l, mut r) = reading(
        doc((0..50).map(|i| para(&format!("p{i}"))).collect()),
        40,
        10,
    );
    r.apply(&l, sc(Scroll::LineDown, Some(5)));
    assert_eq!(r.top, 5);
    // Scrolloff 3: the first text line at or below line 8.
    assert_eq!(r.cursor.line, 8);
    r.apply(&l, sc(Scroll::LineUp, Some(5)));
    assert_eq!((r.top, r.cursor.line), (0, 0));
}

#[test]
fn a_short_document_does_not_page() {
    let (l, mut r) = reading(doc(vec![para("a"), para("b")]), 40, 10);
    let out = r.apply(
        &l,
        Command::Page {
            forward: true,
            count: None,
        },
    );
    assert_eq!((r.top, out), (0, Outcome::None));
}

#[test]
fn pages_are_a_screen_less_two_lines() {
    let (l, mut r) = reading(
        doc((0..50).map(|i| para(&format!("p{i}"))).collect()),
        40,
        10,
    );
    r.apply(
        &l,
        Command::Page {
            forward: true,
            count: None,
        },
    );
    assert_eq!(r.top, 8);
    r.apply(
        &l,
        Command::Page {
            forward: true,
            count: Some(2),
        },
    );
    assert_eq!(r.top, 24);
    r.apply(
        &l,
        Command::Page {
            forward: false,
            count: None,
        },
    );
    assert_eq!(r.top, 16);
    // Never past the last screenful.
    r.apply(
        &l,
        Command::Page {
            forward: true,
            count: Some(99),
        },
    );
    assert_eq!(r.top, l.lines.len() - 10);
}

#[test]
fn screens_are_numbered_as_pages_where_the_document_has_none() {
    let (l, mut r) = reading(
        doc((0..50).map(|i| para(&format!("p{i}"))).collect()),
        40,
        10,
    );
    let turn = |r: &mut ReaderState, forward| {
        r.apply(
            &l,
            Command::Page {
                forward,
                count: None,
            },
        );
        r.page_at(&l, r.top)
    };
    let pages = (l.lines.len() - 10).div_ceil(8) + 1;
    assert!(pages > 4, "{pages}");
    assert_eq!(r.page_at(&l, r.top), (1, pages));
    // Each `l` is one page on, and the last page is the end.
    for page in 2..=pages {
        assert_eq!(turn(&mut r, true), (page, pages));
    }
    assert_eq!(r.top, l.lines.len() - 10);
    assert_eq!(turn(&mut r, true), (pages, pages));
    // Each `h` is one page back, from the end too, where the screens are
    // not those met on the way down.
    for page in (1..pages).rev() {
        assert_eq!(turn(&mut r, false), (page, pages));
    }
    assert_eq!(r.top, 0);
    // So it is after scrolling by lines, on to the end.
    r.apply(&l, sc(Scroll::LineDown, Some(3)));
    let (page, _) = r.page_at(&l, r.top);
    assert_eq!(turn(&mut r, false), (1, pages));
    r.apply(&l, sc(Scroll::LineDown, Some(3)));
    for page in page + 1..=pages {
        assert_eq!(turn(&mut r, true), (page, pages));
    }
    assert_eq!(r.top, l.lines.len() - 10);
    // A document that fits the screen is one page.
    let (short, r) = reading(doc(vec![para("a")]), 40, 10);
    assert_eq!(r.page_at(&short, 0), (1, 1));
}

#[test]
fn review_jumps_select_and_esc_clears() {
    let (l, mut r) = reading(commented_doc(20, 12), 40, 10);
    r.apply(&l, comment_jump(true));
    let (sel, anchors) = r.selected(&l).expect("a selection");
    assert_eq!(
        sel.target,
        review::Target::Review(crate::vim::ReviewKind::Comment)
    );
    assert_eq!(anchors.len(), 1);
    assert_eq!(l.text_pos(r.cursor), sel.at);
    r.apply(&l, Command::Escape);
    assert!(r.selection.is_none());
    assert!(!r.highlight);
}

#[test]
fn heading_moves_select_the_heading() {
    let d = doc(vec![para("a"), heading(1, "Results", None), para("b")]);
    let (l, mut r) = reading(d, 40, 10);
    r.apply(&l, mv(Motion::SectionFwd));
    let (sel, anchors) = r.selected(&l).expect("a selection");
    assert_eq!(sel.target, review::Target::Heading);
    assert!(anchors.is_empty());
    assert_eq!(l.blocks[sel.at.block].text, "Results");
}

#[test]
fn a_selection_scrolled_off_the_screen_is_dropped() {
    let (l, mut r) = reading(commented_doc(40, 6), 40, 10);
    r.apply(&l, comment_jump(true));
    assert!(r.selection.is_some());
    r.apply(
        &l,
        Command::Page {
            forward: true,
            count: Some(3),
        },
    );
    assert!(r.selection.is_none());
}

#[test]
fn a_selection_outlives_a_new_layout() {
    let d = commented_doc(30, 20);
    let (l, mut r) = reading(d.clone(), 40, 10);
    r.apply(&l, comment_jump(true));
    let narrow = DocLayout::build(&d, 12, &opts());
    r.relayout(&l, &narrow);
    let (_, anchors) = r.selected(&narrow).expect("still selected");
    assert_eq!(anchors[0].id, 0);
}

#[test]
fn the_cursor_shows_at_the_selection_else_the_top() {
    let (l, mut r) = reading(commented_doc(30, 20), 40, 10);
    r.apply(&l, comment_jump(true));
    let at = r.cursor;
    r.apply(&l, Command::EnterCursor);
    assert_eq!((r.mode, r.cursor), (Mode::Cursor, at));
    r.apply(&l, Command::Escape);
    assert_eq!(r.mode, Mode::Normal);
    // Nothing selected: from the parked position near the top.
    let (l, mut r) = reading(commented_doc(30, 20), 40, 10);
    r.apply(&l, sc(Scroll::LineDown, Some(4)));
    r.apply(&l, Command::Visual(VisualKind::Char));
    // Line 7 (top 4 + scrolloff 3) is blank: the first text line is 8.
    assert!(matches!(r.mode, Mode::Visual { anchor, .. } if anchor.line == 8));
}

#[test]
fn zt_brings_the_selection_to_the_top() {
    let (l, mut r) = reading(commented_doc(30, 8), 40, 10);
    r.apply(&l, comment_jump(true));
    let line = r.cursor.line;
    r.apply(&l, sc(Scroll::CursorTop, None));
    assert_eq!(r.top, line - 3);
    assert!(r.selection.is_some());
}

#[test]
fn marks_can_be_deleted() {
    let (l, mut r) = reading(commented_doc(10, 2), 40, 10);
    r.apply(&l, Command::SetMark('a'));
    r.apply(&l, Command::SetMark('1'));
    r.apply(&l, Command::DeleteMark('a'));
    assert_eq!(r.marks.get('a'), None);
    assert!(r.marks.get('1').is_some());
    r.apply(&l, Command::DeleteAllMarks);
    assert!(r.marks.map.is_empty());
}

#[test]
fn braces_bring_the_next_paragraph_to_the_top() {
    let (l, mut r) = reading(
        doc((0..40).map(|i| para(&format!("p{i}"))).collect()),
        40,
        10,
    );
    r.apply(&l, mv(Motion::ParaFwd));
    // The paragraph after the top margin (line 3) starts on line 4.
    assert_eq!((r.top, r.cursor.line), (1, 4));
    r.apply(&l, sc(Scroll::LineDown, Some(10)));
    let top = r.top;
    r.apply(&l, mv(Motion::ParaFwd));
    assert!(r.top > top);
    r.apply(&l, mv(Motion::ParaBack));
    assert_eq!(r.top, top);
}

#[test]
fn hints_label_visible_items_and_select_one() {
    let (l, mut r) = reading(commented_doc(6, 2), 40, 10);
    r.apply(&l, Command::Hints);
    assert_eq!(r.mode, Mode::Label);
    let key = r.labels.as_ref().unwrap().labels[0].key;
    let out = r.label_key(&l, ch(key));
    assert_eq!(out, Outcome::App(Command::Activate));
    assert_eq!(r.mode, Mode::Normal);
    let (_, anchors) = r.selected(&l).expect("selected");
    assert_eq!(anchors[0].id, 0);
    // Nothing to label.
    let (l, mut r) = reading(doc(vec![para("plain")]), 40, 10);
    assert_eq!(
        r.apply(&l, Command::Hints),
        Outcome::Message("No targets".into())
    );
}

#[test]
fn inside_brackets_and_quotes() {
    let d = doc(vec![para("a (b [c] d) and \u{201c}q\u{201d}")]);
    let (l, mut r) = layout_of(d, 60, 10);
    let pick = |r: &mut ReaderState, ch: usize, obj| {
        r.cursor = l.screen_pos(TextPos { block: 0, ch });
        r.apply(&l, Command::Visual(VisualKind::Char));
        r.apply(&l, Command::SelectObject(obj));
        let text = yanked(r.apply(&l, yank(YankTarget::Selection)));
        r.mode = Mode::Cursor;
        text
    };
    assert_eq!(pick(&mut r, 3, TextObject::Paren), "b [c] d");
    assert_eq!(pick(&mut r, 6, TextObject::Bracket), "c");
    assert_eq!(pick(&mut r, 17, TextObject::Quote), "q");
}

#[test]
fn h_and_l_follow_word_pages() {
    use crate::document::{DocumentElement, FormattedRun, RunMeta};
    let page = |text: &str| DocumentElement::Paragraph {
        runs: vec![
            FormattedRun {
                meta: RunMeta {
                    page_break: true,
                    ..RunMeta::default()
                },
                ..run("")
            },
            run(text),
        ],
    };
    let mut elements: Vec<DocumentElement> = (0..10).map(|i| para(&format!("p{i}"))).collect();
    elements.push(page("page 2"));
    elements.extend((0..10).map(|i| para(&format!("q{i}"))));
    elements.push(page("page 3"));
    elements.extend((0..20).map(|i| para(&format!("r{i}"))));
    let (l, mut r) = reading(doc(elements), 40, 10);
    let starts = l.page_starts.clone();
    assert_eq!(starts.len(), 3);
    r.apply(
        &l,
        Command::Page {
            forward: true,
            count: None,
        },
    );
    assert_eq!(r.top, starts[1]);
    r.apply(
        &l,
        Command::Page {
            forward: true,
            count: None,
        },
    );
    assert_eq!(r.top, starts[2]);
    // Back from inside a page: its start first, then the page before.
    r.apply(&l, sc(Scroll::LineDown, Some(3)));
    r.apply(
        &l,
        Command::Page {
            forward: false,
            count: None,
        },
    );
    assert_eq!(r.top, starts[2]);
    r.apply(
        &l,
        Command::Page {
            forward: false,
            count: None,
        },
    );
    assert_eq!(r.top, starts[1]);
    // Past the last page: the end.
    r.apply(
        &l,
        Command::Page {
            forward: true,
            count: Some(5),
        },
    );
    assert_eq!(r.top, l.lines.len() - 10);
}

#[test]
fn other_presets_keep_their_cursor_while_scrolling() {
    let (l, mut r) = layout_of(
        doc((0..50).map(|i| para(&format!("p{i}"))).collect()),
        40,
        10,
    );
    r.mode = Mode::Normal;
    r.apply(&l, mv(Motion::FileEnd));
    let line = r.cursor.line;
    r.apply(&l, sc(Scroll::LineUp, None));
    // Kept inside the scroll margin, not parked at the top of the screen.
    assert!(r.cursor.line + 4 >= line, "{} vs {line}", r.cursor.line);
    assert!(r.cursor.line > r.top + 5);
}

#[test]
fn bracket_jumps_start_from_the_top_of_the_screen() {
    // The comment is on the first line shown, above the parked cursor.
    let (l, mut r) = reading(commented_doc(40, 10), 40, 10);
    r.apply(&l, sc(Scroll::LineDown, Some(20)));
    assert_eq!(r.top, 20);
    r.apply(&l, comment_jump(true));
    assert!(r.selection.is_some());
    assert_eq!(r.cursor.line, 20);
}

#[test]
fn flash_from_a_selection_moves_its_end() {
    let d = doc(vec![para("one two three four")]);
    let (l, mut r) = layout_of(d, 40, 10);
    r.apply(&l, Command::Visual(VisualKind::Char));
    r.apply(&l, Command::Flash { visual: true });
    r.label_key(&l, ch('f'));
    r.label_key(&l, ch('o'));
    let key = r.labels.as_ref().unwrap().labels[0].key;
    r.label_key(&l, ch(key));
    let text = yanked(r.apply(&l, yank(YankTarget::Selection)));
    assert_eq!(text, "one two three f");
}

#[test]
fn hints_skip_what_a_fold_hides() {
    let mut elements = vec![heading(1, "One", None)];
    if let crate::document::DocumentElement::Paragraph { runs } = &commented_doc(1, 0).elements[0] {
        elements.push(crate::document::DocumentElement::Paragraph { runs: runs.clone() });
    }
    elements.push(heading(1, "Two", None));
    let mut d = doc(elements);
    d.comments = commented_doc(1, 0).comments;
    let folded = DocLayout::build(
        &d,
        40,
        &crate::layout::LayoutOptions {
            folds: [0].into_iter().collect(),
            ..opts()
        },
    );
    let (labels, _) = labels::item_labels(&folded, 0, 10);
    assert!(labels.is_empty());
}

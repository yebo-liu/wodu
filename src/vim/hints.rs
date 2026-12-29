//! Which-key tables: what may follow each pending prefix, in plain words.
//! The keys follow Zotero Vim Plus; wodu's own groups use keys it leaves free.

use super::{KeyMode, PendingKind};

/// One possible continuation: the keys to type after the prefix and what they do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hint {
    pub keys: &'static str,
    pub desc: &'static str,
}

const fn h(keys: &'static str, desc: &'static str) -> Hint {
    Hint { keys, desc }
}

/// `g` in normal mode.
const G: &[Hint] = &[
    h("g", "First page"),
    h("d", "Reference-list entry or note"),
    h("z", "Cited work in Zotero"),
    h("x", "Open link or DOI"),
    h("r", "Where a work is cited, or this note linked"),
];

/// `g` in cursor mode: the motions too.
const G_CURSOR: &[Hint] = &[
    h("g", "Start of document"),
    h("e", "End of previous word"),
    h("E", "End of previous WORD"),
    h("j", "Down a line"),
    h("k", "Up a line"),
    h("d", "Reference-list entry or note"),
    h("z", "Cited work in Zotero"),
    h("x", "Open link or DOI"),
    h("r", "Where a work is cited, or this note linked"),
];

/// `g` in visual mode.
const G_VISUAL: &[Hint] = &[
    h("g", "Start of document"),
    h("e", "End of previous word"),
    h("E", "End of previous WORD"),
    h("j", "Down a line"),
    h("k", "Up a line"),
    h("i", "+inside word, quotes, brackets"),
    h("d", "Reference-list entry or note"),
    h("z", "Cited work in Zotero"),
    h("x", "Open link or DOI"),
    h("r", "Where a work is cited, or this note linked"),
];

const G_INNER: &[Hint] = &[
    h("w", "Word"),
    h("\"", "Inside quotes"),
    h("(", "Inside parentheses"),
    h("[", "Inside brackets"),
    h("{", "Inside braces"),
];

const Z: &[Hint] = &[
    h("z", "To the middle"),
    h("t", "To the top"),
    h("b", "To the bottom"),
    h("c", "Close fold"),
    h("o", "Open fold"),
    h("a", "Toggle fold"),
    h("C", "Close fold and folds inside"),
    h("O", "Open fold and folds inside"),
    h("A", "Toggle fold and folds inside"),
    h("M", "Close all folds"),
    h("R", "Open all folds"),
    h("m", "Fold one level more"),
    h("r", "Fold one level less"),
    h("j", "Next fold"),
    h("k", "Previous fold"),
];

/// [`Z`] while reading: with a highlight selected, some change its colour.
const Z_NORMAL: &[Hint] = &[
    h("z", "To the middle"),
    h("t", "To the top"),
    h("b", "To the bottom (a highlight: blue)"),
    h("c", "Close fold"),
    h("o", "Open fold (a highlight: orange)"),
    h("a", "Toggle fold"),
    h("C", "Close fold and folds inside"),
    h("O", "Open fold and folds inside"),
    h("A", "Toggle fold and folds inside"),
    h("M", "Close all folds"),
    h("R", "Open all folds"),
    h("m", "Fold one level more (a highlight: magenta)"),
    h("r", "Fold one level less (a highlight: red)"),
    h("j", "Next fold"),
    h("k", "Previous fold"),
    h("y", "Selected highlight: yellow"),
    h("g", "Selected highlight: green"),
    h("p", "Selected highlight: purple"),
    h("s", "Selected highlight: grey"),
];

/// [`Z`] on selected text.
const Z_VISUAL: &[Hint] = &[
    h("a", "Highlight and write a note"),
    h("y", "Highlight yellow"),
    h("r", "Highlight red"),
    h("g", "Highlight green"),
    h("b", "Highlight blue"),
    h("p", "Highlight purple"),
    h("m", "Highlight magenta"),
    h("o", "Highlight orange"),
    h("s", "Highlight grey"),
    h("z", "To the middle"),
    h("t", "To the top"),
    h("c", "Close fold"),
    h("C", "Close fold and folds inside"),
    h("O", "Open fold and folds inside"),
    h("A", "Toggle fold and folds inside"),
    h("M", "Close all folds"),
    h("R", "Open all folds"),
    h("j", "Next fold"),
    h("k", "Previous fold"),
];

const BIG_Z: &[Hint] = &[h("Z", "Close tab"), h("Q", "Close tab")];

const BRACKET_BACK: &[Hint] = &[
    h("s", "Previous heading"),
    h("[", "Previous heading"),
    h("a", "Previous comment or highlight"),
    h("f", "Previous figure"),
    h("t", "Previous table"),
    h("r", "Previous citation"),
    h("n", "Previous note"),
    h("c", "Previous change"),
    h("v", "Previous change, comment or note"),
    h("h", "Previous change (hunk)"),
    h("e", "Previous equation"),
    h("u", "Previous link"),
];

const BRACKET_FWD: &[Hint] = &[
    h("s", "Next heading"),
    h("]", "Next heading"),
    h("a", "Next comment or highlight"),
    h("f", "Next figure"),
    h("t", "Next table"),
    h("r", "Next citation"),
    h("n", "Next note"),
    h("c", "Next change"),
    h("v", "Next change, comment or note"),
    h("h", "Next change (hunk)"),
    h("e", "Next equation"),
    h("u", "Next link"),
];

const DELETE: &[Hint] = &[
    h("d", "Remove the selected highlight"),
    h("m", "+delete a mark"),
    h("M", "Delete all marks"),
];

const DELETE_MARK: &[Hint] = &[h("a-z", "Mark to delete")];

/// The leader menu, `Space`, as in Zotero Vim Plus. Groups start with `+`.
const LEADER: &[Hint] = &[
    h("/", "All keys"),
    h(",", "Open tabs"),
    h("Space", "Find a file"),
    h("e", "Outline"),
    h("m", "Marks"),
    h("o", "Open in its own app (Word, Obsidian)"),
    h("p", "Settings"),
    h("q", "Close tab (quit on the last)"),
    h("f", "+find files and lists"),
    h("b", "+tabs"),
    h("r", "+reading view"),
    h("y", "+yank"),
    h("w", "+windows"),
    h("z", "+zotero & citations"),
    h("u", "+ui toggles"),
];

const LEADER_TABS: &[Hint] = &[
    h("j", "Go to a tab by its letter"),
    h("b", "Back to the last tab"),
    h("d", "Close this tab"),
    h("o", "Close the other tabs"),
    h("u", "Reopen the tab closed last"),
];

const LEADER_FIND: &[Hint] = &[
    h("f", "Files in the library"),
    h("b", "Files in this folder"),
    h("s", "Search inside the library's files"),
    h("S", "Search inside this folder's files"),
    h("i", "Conversations with Claude (AI)"),
    h("h", "Headings"),
    h("g", "Figure and table captions"),
    h("c", "Citations"),
    h("a", "Comments and your highlights"),
    h("n", "Notes"),
    h("v", "Changes, comments and notes"),
    h("l", "Links"),
    h("e", "Equations"),
    h("j", "Jumps"),
    h("/", "Grep the text"),
    h("w", "Grep the word"),
    h("r", "Last list again"),
];

const LEADER_READ: &[Hint] = &[
    h("r", "Cycle markup, final, original"),
    h("m", "Markup"),
    h("f", "Final"),
    h("o", "Original"),
    h("n", "Review sidebar"),
    h("c", "Sidebar: changes"),
    h("a", "Sidebar: comments"),
    h("v", "Sidebar: changes, comments and notes"),
    h("t", "Light or dark theme"),
];

const LEADER_YANK: &[Hint] = &[
    h("y", "Citekey"),
    h("r", "Citation's references"),
    h("h", "Highlights and notes, as a reply"),
    h("d", "Whole document"),
];

const LEADER_WINDOW: &[Hint] = &[
    h("h", "Left: outline"),
    h("l", "Right: review sidebar"),
    h("w", "Other window"),
];

const LEADER_ZOTERO: &[Hint] = &[
    h("z", "Show cited work in Zotero"),
    h("o", "Open DOI or link"),
    h("d", "Reference-list entry"),
    h("r", "Where a work is cited, or this note linked"),
    h("k", "Details"),
    h("y", "Copy references"),
    h("m", "Missing from reference list"),
];

const LEADER_UI: &[Hint] = &[
    h("w", "Text width: full or capped"),
    h("c", "Colour"),
    h("i", "Pictures"),
    h("e", "Equations as LaTeX"),
    h("m", "Mermaid diagrams drawn"),
    h("l", "Line numbers"),
    h("L", "Relative line numbers"),
    h("h", "Search highlights"),
    h("S", "Smooth scrolling"),
    h("k", "Which-key popup"),
];

const WINDOW: &[Hint] = &[
    h("w", "Other window"),
    h("h", "Left: outline"),
    h("l", "Right: review sidebar"),
    h("p", "Previous window"),
    h("c", "Close sidebar"),
    h("q", "Close sidebar"),
    h("o", "Only the text"),
];

const MARK: &[Hint] = &[h("a-z", "Set a mark")];

const QUOTE_LINE: &[Hint] = &[
    h("a-z", "Line of the mark"),
    h("'", "Line before the last jump"),
];

const QUOTE_EXACT: &[Hint] = &[h("a-z", "Jump to mark"), h("`", "Before the last jump")];

const INNER: &[Hint] = &[
    h("w", "Word"),
    h("W", "WORD"),
    h("s", "Sentence"),
    h("p", "Paragraph"),
];

const AROUND: &[Hint] = &[
    h("w", "Word and its space"),
    h("W", "WORD and its space"),
    h("s", "Sentence and its space"),
    h("p", "Paragraph"),
];

const YANK: &[Hint] = &[
    h("y", "Line"),
    h("w", "To next word"),
    h("b", "Back to word start"),
    h("e", "To end of word"),
    h("}", "To end of paragraph"),
    h("{", "Back to paragraph start"),
    h(")", "To next sentence"),
    h("(", "Back to sentence start"),
    h("$", "To end of line"),
    h("0", "To start of line"),
    h("G", "To end of document"),
    h("gg", "To start of document"),
    h("iw", "Word"),
    h("aw", "Word and its space"),
    h("is", "Sentence"),
    h("as", "Sentence and its space"),
    h("ip", "Paragraph"),
    h("ap", "Paragraph"),
];

/// The continuations of `kind` in `mode`. For [`PendingKind::Mark`],
/// [`PendingKind::Quote`] and [`PendingKind::DeleteMark`] only the static
/// part (an `a-z` entry, and the last jump for quotes); the app adds the
/// marks that are set. Empty for [`PendingKind::Find`], where any character
/// follows.
pub fn hints(kind: PendingKind, mode: KeyMode) -> &'static [Hint] {
    match kind {
        PendingKind::G => match mode {
            KeyMode::Normal => G,
            KeyMode::Cursor => G_CURSOR,
            KeyMode::Visual => G_VISUAL,
        },
        PendingKind::GInner => G_INNER,
        PendingKind::Z => match mode {
            KeyMode::Normal => Z_NORMAL,
            KeyMode::Cursor => Z,
            KeyMode::Visual => Z_VISUAL,
        },
        PendingKind::BigZ => BIG_Z,
        PendingKind::Bracket { forward: false } => BRACKET_BACK,
        PendingKind::Bracket { forward: true } => BRACKET_FWD,
        PendingKind::Mark => MARK,
        PendingKind::Quote { exact: false } => QUOTE_LINE,
        PendingKind::Quote { exact: true } => QUOTE_EXACT,
        PendingKind::Delete => DELETE,
        PendingKind::DeleteMark => DELETE_MARK,
        PendingKind::Find => &[],
        PendingKind::Object { around: false } => INNER,
        PendingKind::Object { around: true } => AROUND,
        PendingKind::Yank => YANK,
        PendingKind::Window => WINDOW,
        PendingKind::Leader { group } => match group {
            None => LEADER,
            Some('f') => LEADER_FIND,
            Some('b') => LEADER_TABS,
            Some('r') => LEADER_READ,
            Some('y') => LEADER_YANK,
            Some('w') => LEADER_WINDOW,
            Some('z') => LEADER_ZOTERO,
            Some('u') => LEADER_UI,
            Some(_) => &[],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vim::{Feed, VimParser};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    /// Every pending kind, the keys that reach it and the mode they are typed in.
    const KINDS: [(PendingKind, &str, KeyMode); 32] = [
        (PendingKind::G, "g", KeyMode::Normal),
        (PendingKind::G, "g", KeyMode::Cursor),
        (PendingKind::G, "g", KeyMode::Visual),
        (PendingKind::GInner, "gi", KeyMode::Visual),
        (PendingKind::Z, "z", KeyMode::Normal),
        (PendingKind::Z, "z", KeyMode::Cursor),
        (PendingKind::BigZ, "Z", KeyMode::Normal),
        (
            PendingKind::Bracket { forward: false },
            "[",
            KeyMode::Normal,
        ),
        (PendingKind::Bracket { forward: true }, "]", KeyMode::Normal),
        (PendingKind::Bracket { forward: true }, "]", KeyMode::Cursor),
        (PendingKind::Mark, "m", KeyMode::Normal),
        (PendingKind::Quote { exact: false }, "'", KeyMode::Normal),
        (PendingKind::Quote { exact: true }, "`", KeyMode::Normal),
        (PendingKind::Delete, "d", KeyMode::Normal),
        (PendingKind::DeleteMark, "dm", KeyMode::Normal),
        (PendingKind::Find, "f", KeyMode::Cursor),
        (PendingKind::Object { around: false }, "yi", KeyMode::Cursor),
        (PendingKind::Object { around: true }, "ya", KeyMode::Cursor),
        (PendingKind::Object { around: false }, "i", KeyMode::Visual),
        (PendingKind::Yank, "y", KeyMode::Cursor),
        (PendingKind::Window, "\u{17}", KeyMode::Normal),
        (PendingKind::Leader { group: None }, " ", KeyMode::Normal),
        (PendingKind::Leader { group: None }, " ", KeyMode::Cursor),
        (
            PendingKind::Leader { group: Some('f') },
            " f",
            KeyMode::Normal,
        ),
        (
            PendingKind::Leader { group: Some('r') },
            " r",
            KeyMode::Normal,
        ),
        (
            PendingKind::Leader { group: Some('y') },
            " y",
            KeyMode::Normal,
        ),
        (
            PendingKind::Leader { group: Some('w') },
            " w",
            KeyMode::Normal,
        ),
        (
            PendingKind::Leader { group: Some('z') },
            " z",
            KeyMode::Normal,
        ),
        (
            PendingKind::Leader { group: Some('u') },
            " u",
            KeyMode::Normal,
        ),
        (
            PendingKind::Leader { group: Some('u') },
            " u",
            KeyMode::Visual,
        ),
        (PendingKind::Z, "z", KeyMode::Visual),
        (PendingKind::G, "g", KeyMode::Normal),
    ];

    /// A character key as a terminal reports it: upper-case letters carry Shift.
    fn key(c: char) -> KeyEvent {
        if c.is_ascii_control() {
            let letter = (c as u8 + b'a' - 1) as char;
            return KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL);
        }
        let mods = if c.is_ascii_uppercase() {
            KeyModifiers::SHIFT
        } else {
            KeyModifiers::NONE
        };
        KeyEvent::new(KeyCode::Char(c), mods)
    }

    /// The keys a hint stands for.
    fn typed(hint: &Hint) -> String {
        hint.keys.replace("Space", " ")
    }

    /// Every feed of `keys` typed into a fresh parser in `mode`.
    fn feed(keys: &str, mode: KeyMode) -> (VimParser, Vec<Feed>) {
        let mut p = VimParser::default();
        let feeds = keys.chars().map(|c| p.feed(key(c), mode)).collect();
        (p, feeds)
    }

    /// A range entry such as `a-z`, which the test cannot type.
    fn is_range(hint: &Hint) -> bool {
        hint.keys == "a-z"
    }

    #[test]
    fn prefixes_report_their_kind() {
        for (kind, keys, mode) in KINDS {
            let (p, _) = feed(keys, mode);
            assert_eq!(p.pending_kind(), Some(kind), "{keys:?} in {mode:?}");
        }
    }

    #[test]
    fn every_hint_completes_its_prefix() {
        for (kind, prefix, mode) in KINDS {
            for hint in hints(kind, mode).iter().filter(|h| !is_range(h)) {
                let keys = format!("{prefix}{}", typed(hint));
                let (p, feeds) = feed(&keys, mode);
                let (last, before) = feeds.split_last().expect("non-empty keys");
                if hint.desc.starts_with('+') {
                    assert!(p.pending_kind().is_some(), "{keys:?} in {mode:?}");
                    continue;
                }
                assert!(
                    matches!(last, Feed::Command(_)),
                    "{keys:?} in {mode:?}: {last:?}"
                );
                assert!(
                    before.iter().all(|f| matches!(f, Feed::Pending(_))),
                    "{keys:?}: {before:?}"
                );
            }
        }
    }

    #[test]
    fn every_completion_has_a_hint() {
        for (kind, prefix, mode) in KINDS {
            if matches!(
                kind,
                PendingKind::Find
                    | PendingKind::Mark
                    | PendingKind::Quote { .. }
                    | PendingKind::DeleteMark
                    | PendingKind::Yank
                    | PendingKind::Window
            ) {
                continue;
            }
            for c in ' '..='~' {
                let (p, feeds) = feed(&format!("{prefix}{c}"), mode);
                let more = p.pending_kind().is_some_and(|k| k != kind);
                if matches!(feeds.last(), Some(Feed::Command(_))) || more {
                    let listed = hints(kind, mode).iter().any(|h| typed(h) == c.to_string());
                    assert!(listed, "{prefix:?} + {c:?} in {mode:?} has no hint");
                }
            }
        }
    }

    #[test]
    fn mark_ranges_cover_letters_and_digits() {
        for (kind, prefix) in [
            (PendingKind::Mark, "m"),
            (PendingKind::Quote { exact: false }, "'"),
            (PendingKind::Quote { exact: true }, "`"),
            (PendingKind::DeleteMark, "dm"),
        ] {
            assert!(
                hints(kind, KeyMode::Normal).iter().any(is_range),
                "{kind:?}"
            );
            for c in ('a'..='z').chain('0'..='9') {
                let (_, feeds) = feed(&format!("{prefix}{c}"), KeyMode::Normal);
                assert!(
                    matches!(feeds.last(), Some(Feed::Command(_))),
                    "{prefix}{c}"
                );
            }
        }
    }

    #[test]
    fn quote_lists_the_last_jump() {
        assert!(hints(PendingKind::Quote { exact: false }, KeyMode::Normal)
            .iter()
            .any(|h| h.keys == "'"));
        assert!(hints(PendingKind::Quote { exact: true }, KeyMode::Normal)
            .iter()
            .any(|h| h.keys == "`"));
    }

    #[test]
    fn yank_lists_lines_motions_and_objects() {
        let keys: Vec<_> = hints(PendingKind::Yank, KeyMode::Cursor)
            .iter()
            .map(|h| h.keys)
            .collect();
        for k in ["y", "w", "}", "$", "0", "G", "gg", "iw", "ap"] {
            assert!(keys.contains(&k), "{k}");
        }
    }

    #[test]
    fn find_has_no_panel() {
        assert!(hints(PendingKind::Find, KeyMode::Cursor).is_empty());
    }

    #[test]
    fn keys_are_unique_and_described() {
        for (kind, _, mode) in KINDS {
            let all = hints(kind, mode);
            for (i, h) in all.iter().enumerate() {
                assert!(!h.desc.is_empty(), "{kind:?} {}", h.keys);
                assert!(!h.keys.is_empty(), "{kind:?}");
                assert!(
                    all[..i].iter().all(|o| o.keys != h.keys),
                    "{kind:?} lists {} twice",
                    h.keys
                );
            }
        }
    }
}

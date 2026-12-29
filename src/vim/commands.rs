//! Everything the keys do, for the list above the `:` line. It is made from
//! the which-key tables when it is asked for, so neither can fall behind
//! the other.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::hints::{hints, Hint};
use super::{Command, Feed, KeyMode, PendingKind, VimParser};

/// What an entry of the list does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Does {
    /// It types these keys. Some wait for one more, as `m` does.
    Keys(Vec<KeyEvent>),
    /// It is a line for `:`. One that ends in a space or `=` is not finished.
    Line(&'static str),
    /// Nothing from here: it is a key of another mode or list, and works in
    /// the place named.
    Elsewhere(&'static str),
}

/// How the names of commands that wait for a mark's letter end.
pub const THEN_A_LETTER: &str = "(then its letter)";

#[derive(Debug, Clone)]
pub struct Entry {
    pub what: String,
    /// The keys, as one reads them: `Space f h`.
    pub keys: String,
    /// More words that find it.
    pub also: String,
    pub does: Does,
}

/// Keys of normal mode that no which-key table holds, what they do, and
/// more words that find them.
const SINGLES: &[(&str, &str, &str)] = &[
    ("/", "Search in this document", "find text"),
    (
        "o",
        "Outline",
        "table of contents toc sidebar left headings",
    ),
    ("R", "Review sidebar", "changes comments notes right"),
    (
        "f",
        "A letter on every link, citation, comment and figure",
        "hints follow",
    ),
    ("Enter", "Open or follow what is selected", "link activate"),
    ("y", "Copy what is selected", "yank clipboard"),
    ("Ctrl-o", "Back to where you were", "jump older return"),
    ("Ctrl-i", "Forward again after going back", "jump newer"),
    ("m", "Set a mark (then its letter)", "bookmark"),
    ("`", "Go to a mark (then its letter)", "bookmark jump"),
    (
        "'",
        "Go to the line of a mark (then its letter)",
        "bookmark jump",
    ),
    ("c", "Cursor, to move by letters and words", "caret mode"),
    (
        "v",
        "Select text, to copy or highlight it",
        "visual annotate note comment",
    ),
    ("C", "Put the cursor at a label", "jump flash"),
    ("V", "Select from a label", "visual jump flash"),
    ("n", "Next match of the search", "find"),
    ("N", "Previous match of the search", "find"),
    (
        "*",
        "Search for the word at the top or selected",
        "find same",
    ),
    ("l", "Next page", "down screen"),
    ("h", "Previous page", "up screen"),
    ("Ctrl-d", "Half a page down", "scroll"),
    ("Ctrl-u", "Half a page up", "scroll"),
    ("G", "Last page", "end bottom"),
    ("}", "Next paragraph", ""),
    ("{", "Previous paragraph", ""),
    ("K", "Next tab", ""),
    ("J", "Previous tab", ""),
    ("?", "Help: all keys, and a search in them", "shortcuts"),
    ("q", "Close this tab; quit on the last", "exit"),
];

/// Lines for `:` that no key stands for.
const LINES: &[(&str, &str, &str)] = &[
    ("edit ", "Open a file by its path", "load"),
    (
        "write ",
        "Save a copy as Markdown, text, CSV or JSON",
        "export convert",
    ),
    (
        "w ",
        "Save a Word copy (.docx) with your highlights and notes as comments",
        "write export review annotate reply answer",
    ),
    (
        "highlights",
        "Copy your highlights and notes as Markdown",
        "export annotations comments",
    ),
    (
        "highlights ",
        "Save your highlights and notes in a file",
        "export annotations comments markdown",
    ),
    ("qall", "Quit: close all tabs", "exit"),
    (
        "set textwidth=",
        "Text width in columns",
        "margin line length",
    ),
    (
        "set scrolloff=",
        "Lines kept above and below the cursor",
        "scroll margin",
    ),
    (
        "set foldlevel=",
        "Fold headings from this level on",
        "collapse",
    ),
    ("set all", "All settings and their values", "options"),
];

/// Keys of the other places: which place, how it is named before what they
/// do, and the keys.
type Place = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);
const PLACES: &[Place] = &[
    (
        "with a cursor: press c first",
        "Cursor: ",
        &[
            ("h j k l", "move by letters and lines"),
            ("w b e", "move by words"),
            ("0 ^ $", "start and end of the line"),
            ("( )", "previous, next sentence"),
            ("{ }", "previous, next paragraph"),
            ("H M L", "top, middle, bottom of the screen"),
            ("f t", "to a character on the line (then type it)"),
            ("yiw yap", "copy a word, a paragraph (y, then a motion)"),
            ("K", "details of what is under it"),
            ("Esc", "hide it"),
        ],
    ),
    (
        "with text selected: press v first, or drag with the mouse",
        "Selection: ",
        &[
            ("y", "copy it"),
            ("yy", "copy the whole paragraph"),
            ("#", "search for it"),
            ("giw", "a word"),
            ("gi( gi[ gi{ gi\"", "the text inside brackets or quotes"),
        ],
    ),
    (
        "in the outline: press o first",
        "Outline: ",
        &[
            ("j k", "choose a heading"),
            ("l", "show the heading in the text, and open its fold"),
            ("Enter", "go to the heading"),
            ("h", "fold a heading"),
            ("M", "fold all headings"),
            ("R", "open all headings"),
            ("Esc", "back to the text"),
            ("o · q", "close it"),
        ],
    ),
    (
        "in the review sidebar: press R, then Ctrl-l",
        "Review sidebar: ",
        &[
            ("j k", "choose a comment, change, citation or note"),
            ("Enter", "go to it in the text"),
            ("h l", "previous, next tab of it"),
            ("K", "details"),
            ("Esc", "back to the text"),
            ("q", "close it"),
        ],
    ),
    (
        "in the lists, such as Space f f",
        "Lists: ",
        &[
            ("Ctrl-j Ctrl-k", "move while typing (or ↓ ↑)"),
            ("Ctrl-d Ctrl-u", "half a page"),
            ("Ctrl-w", "delete a word"),
            ("Esc", "stop typing: a letter picks a row, / types again"),
            ("Ctrl-f", "turn from names to what is inside, and back"),
            ("Ctrl-t", "turn from documents to conversations, and back"),
            ("Ctrl-x", "close a tab, in the list of tabs"),
            ("'word", "find the exact word"),
            ("!word", "find files without the word"),
            ("^word word$", "find it at the start, at the end"),
        ],
    ),
    (
        "with a highlight selected: ]a selects the next one",
        "Highlight: ",
        &[
            ("Enter", "open its note"),
            ("yy", "copy its note"),
            ("dd", "remove it"),
        ],
    ),
    (
        "in a shell",
        "Shell: ",
        &[
            ("wodu", "find a file and open it"),
            ("wodu --last", "the tabs of last time"),
            ("wodu claude", "the last conversation with Claude Code"),
        ],
    ),
];

/// The keys that do nothing in `mode` but work elsewhere, to be found by the
/// search of the `?` page.
pub fn elsewhere(mode: KeyMode) -> Vec<Entry> {
    let here = all(mode);
    let mut out: Vec<Entry> = Vec::new();
    for (other, place) in [
        (KeyMode::Normal, "while reading: Esc first"),
        (KeyMode::Cursor, PLACES[0].0),
        (KeyMode::Visual, PLACES[1].0),
    ] {
        for entry in all(other) {
            // The same key may say more in one mode than in another.
            let known = |e: &Entry| {
                e.what == entry.what || (e.keys == entry.keys && e.what.starts_with(&entry.what))
            };
            if other != mode && !here.iter().any(known) && !out.iter().any(known) {
                let does = Does::Elsewhere(place);
                out.push(Entry { does, ..entry });
            }
        }
    }
    for (place, name, keys) in PLACES {
        out.extend(keys.iter().map(|(keys, what)| Entry {
            what: format!("{name}{what}"),
            keys: keys.to_string(),
            also: place.to_string(),
            does: Does::Elsewhere(place),
        }));
    }
    out
}

/// How the commands of a leader menu are named, and more words for them.
fn group(letter: char) -> (&'static str, &'static str) {
    match letter {
        'f' => ("Find: ", "list go to"),
        'b' => ("", "tabs"),
        'r' => ("Reading: ", "review view"),
        'y' => ("Copy: ", "yank clipboard"),
        'w' => ("Window: ", "sidebar focus"),
        'z' => ("Zotero: ", "citations references"),
        'u' => ("Switch: ", "toggle show hide on off"),
        _ => ("", ""),
    }
}

/// Every command there is in `mode`, each once: other keys for it are named
/// beside the first.
pub fn all(mode: KeyMode) -> Vec<Entry> {
    let mut list = List {
        mode,
        entries: Vec::new(),
        made: Vec::new(),
    };
    if mode == KeyMode::Normal {
        for (keys, what, also) in SINGLES {
            list.add(keys, what.to_string(), also);
        }
    }
    let leader = |group| PendingKind::Leader { group };
    list.table("Space ", leader(None), "", "");
    for menu in hints(leader(None), mode) {
        let letter = menu
            .keys
            .chars()
            .next()
            .filter(|_| menu.desc.starts_with('+'));
        if let Some(letter) = letter {
            let (name, also) = group(letter);
            let prefix = format!("Space {letter} ");
            list.table(&prefix, leader(Some(letter)), name, also);
        }
    }
    list.table("g", PendingKind::G, "", "");
    list.table("]", PendingKind::Bracket { forward: true }, "", "");
    list.table("[", PendingKind::Bracket { forward: false }, "", "");
    list.table("z", PendingKind::Z, "", "scroll view line collapse expand");
    if mode == KeyMode::Normal {
        list.table("d", PendingKind::Delete, "", "remove");
        list.add(
            "dm",
            "Delete a mark (then its letter)".to_string(),
            "remove",
        );
    }
    list.table("Ctrl-w ", PendingKind::Window, "Window: ", "focus");
    for &(line, what, also) in LINES {
        list.entries.push(Entry {
            what: what.to_string(),
            keys: format!(":{}", line.trim_end()),
            also: also.to_string(),
            does: Does::Line(line),
        });
    }
    list.entries
}

struct List {
    mode: KeyMode,
    entries: Vec<Entry>,
    /// The commands of the first entries, to know another way to one.
    made: Vec<Option<Command>>,
}

impl List {
    fn table(&mut self, prefix: &str, kind: PendingKind, name: &str, also: &str) {
        for Hint { keys, desc } in hints(kind, self.mode) {
            if !desc.starts_with('+') {
                self.add(&format!("{prefix}{keys}"), format!("{name}{desc}"), also);
            }
        }
    }

    fn add(&mut self, keys: &str, what: String, also: &str) {
        let typed = events(keys);
        let mut parser = VimParser::default();
        let mut last = Feed::Ignored;
        for &key in &typed {
            last = parser.feed(key, self.mode);
        }
        let command = match last {
            Feed::Command(command) => Some(command),
            Feed::Pending(_) => None,
            Feed::Ignored => return,
        };
        let same = |made: &Option<Command>| command.is_some() && *made == command;
        if let Some(i) = self.made.iter().position(same) {
            let entry = &mut self.entries[i];
            entry.keys = format!("{} · {keys}", entry.keys);
            entry.also = format!("{} {what} {also}", entry.also);
            return;
        }
        self.made.push(command);
        self.entries.push(Entry {
            what,
            keys: keys.to_string(),
            also: also.to_string(),
            does: Does::Keys(typed),
        });
    }
}

/// The keys that `written`, such as `Space f h`, `gd` or `Ctrl-w h`, names.
fn events(written: &str) -> Vec<KeyEvent> {
    let plain = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let mut keys = Vec::new();
    for part in written.split(' ') {
        if let Some(letter) = part.strip_prefix("Ctrl-").and_then(|c| c.chars().next()) {
            let code = KeyCode::Char(letter);
            keys.push(KeyEvent::new(code, KeyModifiers::CONTROL));
        } else if part == "Space" {
            keys.push(plain(KeyCode::Char(' ')));
        } else if part == "Enter" {
            keys.push(plain(KeyCode::Enter));
        } else {
            keys.extend(part.chars().map(|c| plain(KeyCode::Char(c))));
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vim::ex;

    const MODES: [KeyMode; 3] = [KeyMode::Normal, KeyMode::Cursor, KeyMode::Visual];

    #[test]
    fn every_which_key_command_is_listed() {
        for mode in MODES {
            let all = all(mode);
            let named = |keys: &str| all.iter().any(|e| e.keys.split(" · ").any(|k| k == keys));
            for menu in hints(PendingKind::Leader { group: None }, mode) {
                let letter = menu.keys.chars().next();
                if !menu.desc.starts_with('+') {
                    assert!(named(&format!("Space {}", menu.keys)), "{menu:?}");
                    continue;
                }
                for h in hints(PendingKind::Leader { group: letter }, mode) {
                    let keys = format!("Space {} {}", menu.keys, h.keys);
                    assert!(named(&keys), "{keys} in {mode:?}");
                }
            }
        }
    }

    #[test]
    fn all_keys_of_normal_mode_do_something() {
        let all = all(KeyMode::Normal);
        for (keys, ..) in SINGLES {
            let listed = all.iter().any(|e| e.keys.split(" · ").any(|k| k == *keys));
            assert!(listed, "{keys}");
        }
    }

    #[test]
    fn a_command_is_listed_once() {
        let all = all(KeyMode::Normal);
        let outline = all.iter().find(|e| e.what == "Outline").unwrap();
        assert!(outline.keys.starts_with('o'), "{outline:?}");
        for (i, e) in all.iter().enumerate() {
            let twin = all[..i].iter().find(|other| other.what == e.what);
            assert!(twin.is_none(), "{e:?} and {twin:?}");
        }
    }

    #[test]
    fn the_lines_are_commands() {
        for (line, ..) in LINES {
            let whole = match line.chars().last() {
                Some('=') => format!("{line}4"),
                Some(' ') => format!("{line}x.md"),
                _ => line.to_string(),
            };
            assert!(ex::parse(&whole).is_ok(), "{whole}");
        }
    }
}

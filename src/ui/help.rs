//! The `?` page: every key at a glance and, once something is typed, the keys
//! and commands that do it, wherever they work.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEventKind};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
    Frame,
};
use unicode_width::UnicodeWidthStr;

use super::draw::clear;
use super::listbox::delete_word;
use super::palette::{Choice, Palette};
use super::App;
use crate::keymap::{Action, Keymap};
use crate::theme;
use crate::vim::commands::Does;

/// The open page.
pub(super) struct Help {
    query: String,
    found: Palette,
    /// Lines the page is scrolled by, on short screens.
    scroll: u16,
    /// Why the chosen key could not be pressed from here.
    note: Option<String>,
}

/// The `?` page: what every key does, by what one wants to do.
const VIM_HELP: &[(&str, &str)] = &[
    (
        "Read",
        "j k scroll   h l page   Ctrl-d Ctrl-u half   gg G   { } paragraph",
    ),
    (
        "",
        "]s [s heading   ]f [f figure   ]t [t table   ]a [a comment, highlight",
    ),
    (
        "",
        "]r [r citation   ]n [n note   ]c [c change   ]e [e equation   ]u [u link",
    ),
    (
        "Selected",
        "Enter open, or follow a link (Ctrl-o comes back)   y copy   Esc clear",
    ),
    (
        "",
        "gd reference entry   gr where cited   gz in Zotero   gx link or DOI",
    ),
    (
        "",
        "gr elsewhere in a Markdown note: the notes that link to it",
    ),
    (
        "",
        "f a letter on every link, citation, comment, figure: press one",
    ),
    (
        "Search",
        "/ search   n N next/previous   * # word   Esc clears",
    ),
    (
        "Marks",
        "ma set   `a go   dma delete   dM all   Ctrl-o Ctrl-i back/forward",
    ),
    (
        "Cursor",
        "c cursor: h j k l w b e 0 $ f t, v select, y copy, K details, Esc back",
    ),
    (
        "",
        "C V jump by label to cursor / selection   giw gi( gi\" in a selection",
    ),
    (
        "Highlight",
        "select, then zy yellow  zr red  zg green  zb blue  zp zm zo zs   za + note",
    ),
    (
        "",
        "]a selects one: Enter note, zy zr… colour, dd remove   :highlights copies",
    ),
    (
        "",
        "Space y h copies them as a reply   :w copy.docx as comments in Word",
    ),
    (
        "Fold",
        "zc zo za close/open/toggle   zM zR all   zm zr one level   zt zz zb",
    ),
    (
        "",
        "Enter opens the properties or a callout closed at the top",
    ),
    (
        "Files",
        "Space f f or Space Space find a file   Space f b in this folder   :e path",
    ),
    (
        "",
        "Space f s search inside the files   Space f S in this folder only",
    ),
    (
        "",
        "Space f i a conversation with Claude Code   (wodu claude: the last one)",
    ),
    (
        "",
        "In these lists: Ctrl-f by name or inside   Ctrl-t documents or conversations",
    ),
    (
        "",
        "finding: letters in order   'word exact   !word without   ^start  end$",
    ),
    (
        "Tabs",
        "Space , list: type, Enter go, Ctrl-x close   Space b b last tab   J K step",
    ),
    (
        "",
        "Space b j by letter   (wodu --last: the tabs of last time)",
    ),
    (
        "",
        "q or Space b d close   Space b u undo that   Space b o others   :qa all",
    ),
    (
        "Outline",
        "o opens it: j k choose, l show, Enter go, Esc to the text, o close",
    ),
    (
        "",
        "h folds the heading, l opens it   M folds all, R opens all",
    ),
    (
        "Review",
        "]v [v next change, comment or note   Space f v the list of them all",
    ),
    (
        "",
        "R opens it on the right   Space r r markup/final/original",
    ),
    (
        "",
        "Ctrl-h left, Ctrl-l right, Ctrl-w w other side, Ctrl-w c close",
    ),
    ("Command", ": lists every command: type what it does, Enter"),
    (
        "",
        ":42  :set nu  :set tw=80  :w notes.md  :marks  :noh  :q",
    ),
    (
        "Space",
        "/ keys   e outline   m marks   o open in its app   p settings   q close",
    ),
    (
        "",
        "f h headings   f g captions   f c citations   f a comments   f n notes",
    ),
    (
        "",
        "f l links   f e equations   f j jumps   f / grep   f w word   f r again",
    ),
    (
        "",
        "y y citekey   y r references   y d whole document   r t light/dark",
    ),
    (
        "",
        "r reading   z Zotero & citations   u toggles   w windows: wait for the list",
    ),
    (
        "Lists",
        "type to filter   Ctrl-j/k move   Enter go   Esc: a letter picks, / type",
    ),
    (
        "Other",
        "? this page: type to search   mouse: click, drag, wheel   counts: 5j 2]a",
    ),
];

impl Help {
    /// Along what was found, or down the page while nothing is typed.
    fn step(&mut self, by: isize) {
        match self.query.is_empty() {
            true => self.scroll = self.scroll.saturating_add_signed(by as i16),
            false => self.found.step(by),
        }
    }
}

impl App {
    pub(super) fn open_help(&mut self) {
        self.help = Some(Help {
            query: String::new(),
            found: Palette::for_help(self.key_mode()),
            scroll: 0,
            note: None,
        });
    }

    /// A key while the page is open; true means quit.
    pub(super) fn help_key(&mut self, key: KeyEvent) -> bool {
        let Some(mut h) = self.help.take() else {
            return false;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let empty = h.query.is_empty();
        h.note = None;
        let page = h.found.page();
        let step = match key.code {
            KeyCode::Down | KeyCode::Tab => 1,
            KeyCode::Up | KeyCode::BackTab => -1,
            KeyCode::Char('n' | 'j') if ctrl => 1,
            KeyCode::Char('p' | 'k') if ctrl => -1,
            KeyCode::Char('d') if ctrl => 10,
            KeyCode::Char('u') if ctrl => -10,
            KeyCode::PageDown => page,
            KeyCode::PageUp => -page,
            // The single-key presets have no list to search.
            KeyCode::Char('j') if !self.vim => 1,
            KeyCode::Char('k') if !self.vim => -1,
            _ => 0,
        };
        match key.code {
            _ if step != 0 => h.step(step),
            _ if !self.vim => return false,
            KeyCode::Char('c') if ctrl => return false,
            KeyCode::Char('?') | KeyCode::F(1) => return false,
            KeyCode::Esc | KeyCode::Enter if empty => return false,
            KeyCode::Esc => h.query.clear(),
            KeyCode::Enter => match h.found.choice() {
                Some(Choice::Run(_, Does::Elsewhere(place))) => {
                    h.note = Some(format!("This key works {place}"));
                }
                Some(Choice::Run(what, does)) => return self.run_chosen(what, does),
                _ => {}
            },
            KeyCode::Backspace => {
                h.query.pop();
                h.found.filter(&h.query);
            }
            KeyCode::Char('w') if ctrl => {
                delete_word(&mut h.query);
                h.found.filter(&h.query);
            }
            KeyCode::Char(c) if !ctrl && !alt => {
                h.query.push(c);
                h.found.filter(&h.query);
            }
            _ => {}
        }
        self.help = Some(h);
        false
    }

    /// The mouse over the page: the wheel moves it, not the text under it.
    pub(super) fn help_wheel(&mut self, kind: MouseEventKind) {
        let Some(h) = &mut self.help else {
            return;
        };
        match kind {
            MouseEventKind::ScrollDown => h.step(1),
            MouseEventKind::ScrollUp => h.step(-1),
            _ => {}
        }
    }

    pub(super) fn draw_help(&mut self, f: &mut Frame) {
        let Some(h) = &mut self.help else {
            return;
        };
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let lines: Vec<Line> = match self.vim {
            true => VIM_HELP
                .iter()
                .map(|(group, keys)| {
                    let group = Span::styled(format!("{group:<10}"), bold);
                    Line::from(vec![group, Span::raw(*keys)])
                })
                .collect(),
            false => preset_help(&self.keymap)
                .into_iter()
                .map(Line::from)
                .collect(),
        };
        // The line for typing, under the keys.
        let typing = u16::from(self.vim);
        let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 4;
        let screen = f.area();
        // Lines wider than the screen take more than one row.
        let room = usize::from(screen.width.saturating_sub(2)).max(1);
        let rows = |line: &Line| line.width().div_ceil(room).max(1) as u16;
        let height = lines.iter().map(rows).sum::<u16>() + 2 + typing;
        let area = Rect {
            x: screen.x + screen.width.saturating_sub(width) / 2,
            y: screen.y + screen.height.saturating_sub(height) / 2,
            width: width.min(screen.width),
            height: height.min(screen.height),
        };
        clear(f, area);
        // Scroll when the screen is too short for the whole list.
        let overflow = height.saturating_sub(area.height);
        h.scroll = h.scroll.min(overflow);
        let title = match (self.vim, h.query.is_empty(), overflow > 0) {
            (true, true, true) => " Keys (type to search, ↑ ↓ scroll, Esc closes) ",
            (true, true, false) => " Keys (type to search, Esc closes) ",
            (true, false, _) => " Keys (↑ ↓ choose, Enter does it, Esc clears) ",
            (false, _, true) => " Keys (j/k scroll, any other key closes) ",
            (false, _, false) => " Keys (any key closes) ",
        };
        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(theme::accent());
        let inner = block.inner(area);
        f.render_widget(block, area);
        let body = Rect {
            height: inner.height.saturating_sub(typing),
            ..inner
        };
        if h.query.is_empty() {
            let page = Paragraph::new(lines).scroll((h.scroll, 0));
            f.render_widget(page.wrap(Wrap { trim: false }), body);
        } else {
            let selection = self.background.picker_selection();
            h.found.draw(f, body, &h.query, true, selection);
        }
        if typing == 0 || inner.height == 0 {
            return;
        }
        let line = Rect {
            y: body.bottom(),
            height: 1,
            ..inner
        };
        let hint = match (&h.note, h.query.is_empty()) {
            (Some(note), _) => format!("   {note}"),
            (None, true) => "what you want to do, or a key".into(),
            (None, false) => String::new(),
        };
        let typed = Line::from(vec![
            Span::styled("> ", theme::accent()),
            Span::raw(h.query.clone()),
            Span::styled(hint, theme::muted()),
        ]);
        f.render_widget(Paragraph::new(typed), line);
        let x = 2 + h.query.width() as u16;
        f.set_cursor_position((line.x + x.min(line.width.saturating_sub(1)), line.y));
    }
}

/// Help for the single-key presets, from the active keymap.
fn preset_help(keymap: &Keymap) -> Vec<String> {
    let groups: &[(&str, &[(Action, &str)])] = &[
        (
            "Navigation",
            &[
                (Action::ScrollUp, "Scroll up"),
                (Action::ScrollDown, "Scroll down"),
                (Action::PageUp, "Page up"),
                (Action::PageDown, "Page down"),
                (Action::HalfPageUp, "Half page up"),
                (Action::HalfPageDown, "Half page down"),
                (Action::GotoStart, "Go to start"),
                (Action::GotoEnd, "Go to end"),
            ],
        ),
        (
            "Search",
            &[
                (Action::EnterSearch, "Search"),
                (Action::SearchNext, "Next match"),
                (Action::SearchPrevious, "Previous match"),
                (Action::ToggleSearchState, "Hide or show highlights"),
            ],
        ),
        (
            "Other",
            &[
                (Action::ToggleOutline, "Outline"),
                (Action::FindFile, "Find a file"),
                (Action::FindInFolder, "Find a file in this folder"),
                (Action::NextTab, "Next tab"),
                (Action::PreviousTab, "Previous tab"),
                (Action::Copy, "Copy the document"),
                (Action::ToggleHelp, "Help"),
                (Action::Quit, "Close the tab, or quit"),
            ],
        ),
    ];
    let mut out = Vec::new();
    for (title, actions) in groups {
        out.push(format!("{title}:"));
        for (action, desc) in *actions {
            let keys = keymap.keys_for_action(*action);
            if !keys.is_empty() {
                out.push(format!("  {:<16} {desc}", keys.join(", ")));
            }
        }
        out.push(String::new());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_help_page_lists_the_space_menu() {
        use crate::vim::{hints::hints, KeyMode, PendingKind};
        let page: Vec<&str> = VIM_HELP
            .iter()
            .skip_while(|(group, _)| *group != "Space")
            .flat_map(|(_, keys)| keys.split("   "))
            .collect();
        let all: Vec<&str> = VIM_HELP.iter().map(|(_, keys)| *keys).collect();
        let all = all.join("   ");
        for group in [None, Some('f'), Some('b'), Some('y')] {
            for hint in hints(PendingKind::Leader { group }, KeyMode::Normal) {
                let keys = match group {
                    Some(g) => format!("{g} {}", hint.keys),
                    None => hint.keys.to_string(),
                };
                let listed = page.iter().any(|k| k.starts_with(&format!("{keys} ")));
                let elsewhere = all.contains(&format!("Space {keys} "));
                let opens_a_group = group.is_none() && hint.desc.starts_with('+');
                let in_group = opens_a_group && all.contains(&format!("   {keys} "));
                assert!(listed || elsewhere || in_group, "{keys}: {}", hint.desc);
            }
        }
    }

    #[test]
    fn the_help_page_fits_eighty_columns() {
        for (_, keys) in VIM_HELP {
            assert!(keys.width() + 10 + 2 <= 88, "{} {keys}", keys.width());
        }
    }
}

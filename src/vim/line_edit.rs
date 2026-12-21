//! Line editing shared by the search prompt and the `:` command line.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// What a key did to the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// The text changed.
    Changed,
    /// The text is the same: an unbound key (Tab included) or an edit with no effect.
    Unchanged,
    /// Enter.
    Accept,
    /// Esc, Ctrl-c, or Backspace on an empty line.
    Cancel,
}

/// A line being typed, with Up/Down browsing a history.
#[derive(Debug, Clone, Default)]
pub struct LineEdit {
    pub text: String,
    /// Position in the history while browsing it with Up/Down.
    hist: Option<usize>,
}

impl LineEdit {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply one key, as the search prompt does: Esc and Ctrl-c cancel, Enter
    /// accepts, Backspace deletes a character (and cancels on an empty line),
    /// Ctrl-u clears, Ctrl-w deletes the previous word, Up/Down browse
    /// `history` (oldest first), and other characters without Ctrl or Alt are
    /// typed. Tab is left to the caller. Any edit restarts browsing from the
    /// newest entry.
    pub fn key(&mut self, key: KeyEvent, history: &[String]) -> Edit {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let len = self.text.len();
        match key.code {
            KeyCode::Esc => return Edit::Cancel,
            KeyCode::Char('c') if ctrl => return Edit::Cancel,
            KeyCode::Enter => return Edit::Accept,
            KeyCode::Backspace if self.text.is_empty() => return Edit::Cancel,
            KeyCode::Up | KeyCode::Down => return self.browse(key.code, history),
            KeyCode::Backspace => {
                self.text.pop();
            }
            KeyCode::Char('u') if ctrl => self.text.clear(),
            KeyCode::Char('w') if ctrl => delete_word(&mut self.text),
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.text.push(c);
            }
            _ => return Edit::Unchanged,
        }
        self.hist = None;
        // Every edit only truncates or appends, so the length tells.
        if self.text.len() == len {
            Edit::Unchanged
        } else {
            Edit::Changed
        }
    }

    /// Whether the line is one of the history.
    pub fn is_browsing(&self) -> bool {
        self.hist.is_some()
    }

    /// Up (older) or Down (newer) in `history`; past the newest entry the line is empty.
    fn browse(&mut self, code: KeyCode, history: &[String]) -> Edit {
        if history.is_empty() {
            return Edit::Unchanged;
        }
        // `min` keeps the position valid if the history got shorter.
        self.hist = match (code, self.hist) {
            (KeyCode::Up, None) => Some(history.len() - 1),
            (KeyCode::Up, Some(i)) => Some(i.min(history.len()).saturating_sub(1)),
            (KeyCode::Down, Some(i)) if i + 1 < history.len() => Some(i + 1),
            _ => None,
        };
        let text = self.hist.map(|i| history[i].clone()).unwrap_or_default();
        if text == self.text {
            Edit::Unchanged
        } else {
            self.text = text;
            Edit::Changed
        }
    }
}

/// Ctrl-w: drop trailing whitespace, then the word before it.
fn delete_word(text: &mut String) {
    let trimmed = text.trim_end().len();
    text.truncate(trimmed);
    let cut = text
        .char_indices()
        .rfind(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    text.truncate(cut);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: char) -> KeyEvent {
        let mods = if c.is_ascii_uppercase() {
            KeyModifiers::SHIFT
        } else {
            KeyModifiers::NONE
        };
        KeyEvent::new(KeyCode::Char(c), mods)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn special(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn with(text: &str) -> LineEdit {
        LineEdit {
            text: text.to_string(),
            ..LineEdit::new()
        }
    }

    fn history() -> Vec<String> {
        ["one", "two", "three"].map(String::from).to_vec()
    }

    /// Apply `key` to a line holding `text`; the result and the new text.
    fn after(text: &str, key: KeyEvent) -> (Edit, String) {
        let mut e = with(text);
        let edit = e.key(key, &[]);
        (edit, e.text)
    }

    #[test]
    fn typing() {
        let mut e = LineEdit::new();
        assert_eq!(e.key(ch('a'), &[]), Edit::Changed);
        assert_eq!(e.key(ch('B'), &[]), Edit::Changed);
        assert_eq!(e.key(ch(' '), &[]), Edit::Changed);
        assert_eq!(e.key(ch('é'), &[]), Edit::Changed);
        assert_eq!(e.text, "aB é");
    }

    #[test]
    fn other_keys_change_nothing() {
        let alt_x = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT);
        for key in [
            alt_x,
            ctrl('x'),
            special(KeyCode::Tab),
            special(KeyCode::BackTab),
            special(KeyCode::Left),
            special(KeyCode::F(1)),
        ] {
            assert_eq!(
                after("abc", key),
                (Edit::Unchanged, "abc".into()),
                "{key:?}"
            );
        }
    }

    #[test]
    fn accept_and_cancel() {
        assert_eq!(
            after("abc", special(KeyCode::Enter)),
            (Edit::Accept, "abc".into())
        );
        assert_eq!(after("", special(KeyCode::Enter)).0, Edit::Accept);
        assert_eq!(after("abc", special(KeyCode::Esc)).0, Edit::Cancel);
        assert_eq!(after("abc", ctrl('c')).0, Edit::Cancel);
    }

    #[test]
    fn backspace() {
        let bs = special(KeyCode::Backspace);
        assert_eq!(after("ab", bs), (Edit::Changed, "a".into()));
        assert_eq!(after("né", bs), (Edit::Changed, "n".into()));
        assert_eq!(after("", bs).0, Edit::Cancel);
    }

    #[test]
    fn ctrl_u_clears() {
        assert_eq!(after("abc def", ctrl('u')), (Edit::Changed, "".into()));
        assert_eq!(after("", ctrl('u')), (Edit::Unchanged, "".into()));
    }

    #[test]
    fn ctrl_w_deletes_the_previous_word() {
        for (text, left) in [
            ("foo bar", "foo "),
            ("foo bar  ", "foo "),
            ("foo", ""),
            ("foo ", ""),
            ("   ", ""),
            ("héllo wörld", "héllo "),
            ("a\u{3000}b", "a\u{3000}"),
            ("set so=5", "set "),
        ] {
            assert_eq!(
                after(text, ctrl('w')),
                (Edit::Changed, left.into()),
                "{text:?}"
            );
        }
        assert_eq!(after("", ctrl('w')), (Edit::Unchanged, "".into()));
    }

    #[test]
    fn up_and_down_browse_history() {
        let h = history();
        let up = special(KeyCode::Up);
        let down = special(KeyCode::Down);
        let mut e = LineEdit::new();
        let mut step = |key, edit: Edit, text: &str| {
            assert_eq!(e.key(key, &h), edit, "{key:?} to {text:?}");
            assert_eq!(e.text, text);
        };
        step(up, Edit::Changed, "three");
        step(up, Edit::Changed, "two");
        step(up, Edit::Changed, "one");
        step(up, Edit::Unchanged, "one");
        step(down, Edit::Changed, "two");
        step(down, Edit::Changed, "three");
        step(down, Edit::Changed, "");
        step(down, Edit::Unchanged, "");
        step(up, Edit::Changed, "three");
    }

    #[test]
    fn down_without_browsing_clears_like_the_search_prompt() {
        let mut e = with("typed");
        assert_eq!(e.key(special(KeyCode::Down), &history()), Edit::Changed);
        assert_eq!(e.text, "");
    }

    #[test]
    fn empty_history() {
        let mut e = with("abc");
        assert_eq!(e.key(special(KeyCode::Up), &[]), Edit::Unchanged);
        assert_eq!(e.key(special(KeyCode::Down), &[]), Edit::Unchanged);
        assert_eq!(e.text, "abc");
    }

    #[test]
    fn an_edit_restarts_history_from_the_newest() {
        let h = history();
        let up = special(KeyCode::Up);
        for edit in [ch('x'), special(KeyCode::Backspace), ctrl('w'), ctrl('u')] {
            let mut e = LineEdit::new();
            e.key(up, &h);
            e.key(up, &h);
            assert_eq!(e.text, "two");
            e.key(edit, &h);
            e.key(up, &h);
            assert_eq!(e.text, "three", "after {edit:?}");
        }
    }

    #[test]
    fn a_shorter_history_does_not_panic() {
        let h = history();
        let mut e = LineEdit::new();
        e.key(special(KeyCode::Up), &h);
        let short = vec!["only".to_string()];
        assert_eq!(e.key(special(KeyCode::Up), &short), Edit::Changed);
        assert_eq!(e.text, "only");
        e.key(special(KeyCode::Up), &h);
        e.key(special(KeyCode::Up), &h);
        assert_eq!(e.key(special(KeyCode::Down), &short), Edit::Changed);
        assert_eq!(e.text, "");
    }
}

//! Vim key handling: turns key events into reader commands.
//!
//! The parser knows nothing about the document or the terminal. It reads keys,
//! tracks counts and multi-key prefixes, and emits [`Command`]s that the reader
//! applies. See `docs/superpowers/specs/2026-12-15-reading-core-design.md`.

use crate::highlights::Ink;

pub mod commands;
pub mod ex;
pub mod hints;
pub mod line_edit;
mod parser;

pub use parser::{VimParser, Y_TIMEOUT};

/// `f`, `F`, `t`, `T`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindKind {
    /// `f`: forward, onto the character.
    F,
    /// `F`: backward, onto the character.
    BackF,
    /// `t`: forward, just before the character.
    T,
    /// `T`: backward, just after the character.
    BackT,
}

impl FindKind {
    pub fn reversed(self) -> Self {
        match self {
            FindKind::F => FindKind::BackF,
            FindKind::BackF => FindKind::F,
            FindKind::T => FindKind::BackT,
            FindKind::BackT => FindKind::T,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    /// `0`: first cell of the screen line.
    LineStart,
    /// `^`: first non-blank cell of the screen line.
    FirstNonBlank,
    /// `$`: last cell of the screen line.
    LineEnd,
    WordFwd {
        big: bool,
    },
    WordBack {
        big: bool,
    },
    WordEnd {
        big: bool,
    },
    /// `ge` / `gE`.
    WordEndBack {
        big: bool,
    },
    Find {
        kind: FindKind,
        c: char,
    },
    /// `;` (same direction) and `,` (reverse).
    RepeatFind {
        reverse: bool,
    },
    SentenceFwd,
    SentenceBack,
    ParaFwd,
    ParaBack,
    /// `]]`
    SectionFwd,
    /// `[[`
    SectionBack,
    /// `gg`; with a count, that line.
    FileStart,
    /// `G`; with a count, that line.
    FileEnd,
    /// `{n}%`
    Percent,
    /// `H`
    WindowTop,
    /// `M`
    WindowMiddle,
    /// `L`
    WindowBottom,
    /// `]c` `[c`, `]a` `[a`, `]r` `[r`, `]n` `[n`, `]v` `[v`: the next or
    /// previous review mark.
    Review {
        kind: ReviewKind,
        forward: bool,
    },
}

/// What `]x` / `[x` move between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewKind {
    /// A tracked change (`c`, as in vim's diff mode).
    Change,
    /// A comment (`a`, for annotation).
    Comment,
    /// A citation (`r`, for reference).
    Citation,
    /// A footnote or endnote reference (`n`).
    Note,
    /// A figure, or a figure caption (`f`).
    Figure,
    /// A table, or a table caption (`t`).
    Table,
    /// A display equation (`e`).
    Equation,
    /// A hyperlink (`u`, for URL).
    Link,
    /// A highlight of the reader's own.
    Own,
    /// A change, a comment or a note, whichever comes first (`v`, for review).
    Any,
}

/// The lists the leader menu's pickers show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickKind {
    Headings,
    Equations,
    Citations,
    Comments,
    Notes,
    /// Changes, comments and notes together (`Space f v`).
    Review,
    Links,
    /// Citations naming works the reference list lacks.
    Missing,
    /// Every paragraph, matched against what is typed (grep).
    Text,
    /// The marks set with `m`.
    Marks,
    /// Places jumped from, newest first (`Ctrl-o` walks them).
    Jumps,
    /// Figure and table captions together (`Space f g`).
    Captions,
}

/// Markup, Final or Original, as the leader menu sets them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewMode {
    Markup,
    Final,
    Original,
}

/// Settings the leader menu's `u` group switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiToggle {
    Images,
    Color,
    TextWidth,
    SmoothScroll,
    WhichKey,
    Highlight,
    /// Dark or light terminal background (LazyVim's `Space u b`).
    Background,
    /// Line numbers (`Space u l`, as in LazyVim).
    Number,
    /// Relative line numbers (`Space u L`).
    RelativeNumber,
    /// Equations as LaTeX (`Space u e`).
    Latex,
    /// Mermaid diagrams drawn (`Space u m`).
    Diagrams,
}

/// Commands only the leader menu (`Space`) reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaderCmd {
    Pick(PickKind),
    SetReview(ReviewMode),
    /// Open the review sidebar on the tab of this kind.
    SidebarTab(ReviewKind),
    Toggle(UiToggle),
    /// Copy the full references of the citation under the cursor.
    CopyReference,
    /// Open the document in the app the system opens it with (Word).
    OpenFile,
    /// `Space y y`: the Better BibTeX citekey of the cited work.
    CopyCitekey,
    /// `Space y h`: the highlights and notes as a reply.
    CopyReply,
    /// `Space p`: every option and its value.
    Settings,
    /// `Space r t`: light or dark background.
    ToggleTheme,
    /// The last list again, with what was typed in it.
    Resume,
    /// Grep for the word under the cursor.
    GrepWord,
    /// `K`: the next tab.
    NextTab,
    /// `J`: the previous tab.
    PreviousTab,
    /// `Space b j`: a letter on each tab; press one.
    PickTab,
    /// `Space ,`: the open tabs in a list.
    TabList,
    /// `Space b b`: the tab used before this one.
    LastTab,
    /// `Space b o`
    CloseOtherTabs,
    /// `Space b u`: open the tab closed last again.
    UndoClose,
    /// `Space f f`: find a file in the library folders.
    FindFile,
    /// `Space f b`: find a file in this document's folder.
    FindInFolder,
    /// `Space f i`: find a conversation with Claude Code.
    FindConversation,
    /// Search inside the library's files (`Space f s`), or this folder's
    /// (`Space f S`).
    SearchFiles,
    SearchFolder,
}

/// `Ctrl-w` and the key after it: focus between the text and the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCmd {
    /// `w` or `Ctrl-w`: the other window.
    Next,
    /// `h`: the window on the left (the text).
    Left,
    /// `l`: the window on the right (the sidebar).
    Right,
    /// `p`: the window used before.
    Previous,
    /// `c`, `q` or `o`: close the sidebar.
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    /// `Ctrl-e`
    LineDown,
    /// `Ctrl-y`
    LineUp,
    /// `Ctrl-d`, `d`
    HalfDown,
    /// `Ctrl-u`, `u`
    HalfUp,
    /// `Ctrl-f`, `Space`, PageDown
    PageDown,
    /// `Ctrl-b`, PageUp
    PageUp,
    /// `zz`
    CursorCenter,
    /// `zt`
    CursorTop,
    /// `zb`
    CursorBottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextObject {
    Word {
        around: bool,
        big: bool,
    },
    Sentence {
        around: bool,
    },
    Paragraph {
        around: bool,
    },
    /// `gi"` in visual mode: inside double quotes.
    Quote,
    /// `gi(`: inside parentheses.
    Paren,
    /// `gi[`: inside brackets.
    Bracket,
    /// `gi{`: inside braces.
    Brace,
}

/// Which key table the parser reads a key with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyMode {
    /// Reading: the page scrolls, no cursor shows (Zotero Vim Plus's normal mode).
    Normal,
    /// `c`: a cursor and Vim's motions.
    Cursor,
    /// `v`: a selection.
    Visual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YankTarget {
    Motion(Motion),
    /// `yy`
    Line,
    Object(TextObject),
    /// `y` in visual mode.
    Selection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualKind {
    Char,
    Line,
}

// `Command::CommandLine` names vim's command line; the lint fires only in the bin.
#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Move {
        motion: Motion,
        count: Option<usize>,
    },
    Scroll {
        scroll: Scroll,
        count: Option<usize>,
    },
    Yank {
        target: YankTarget,
        count: Option<usize>,
    },
    /// `i`/`a` + object in visual mode: select it.
    SelectObject(TextObject),
    /// `v` / `V`: enter, switch or leave visual mode.
    Visual(VisualKind),
    /// `o` in visual mode.
    SwapVisualEnds,
    /// `/` (forward) and `?` (backward).
    StartSearch {
        forward: bool,
    },
    /// `n` (reverse = false) and `N` (reverse = true).
    SearchNext {
        reverse: bool,
        count: Option<usize>,
    },
    /// `*` (forward) and `#` (backward).
    SearchWord {
        forward: bool,
        count: Option<usize>,
    },
    /// `m{a-z}`
    SetMark(char),
    /// `'x` (exact = false, line start) and `` `x `` (exact = true).
    /// `'` and `` ` `` as the mark mean the position before the last jump.
    JumpMark {
        mark: char,
        exact: bool,
    },
    /// `Ctrl-o`
    JumpOlder {
        count: Option<usize>,
    },
    /// `Ctrl-i` / Tab
    JumpNewer {
        count: Option<usize>,
    },
    /// Hide or show search highlights (legacy presets' `S`).
    ClearHighlight,
    Escape,
    Quit,
    ToggleOutline,
    ToggleHelp,
    /// Copy the whole document (legacy presets' `c`).
    CopyDocument,
    /// `zc`, `zo`, `za`, `zM`, ...
    Fold(Fold),
    /// `:`
    CommandLine,
    /// `Space r r`: Markup → Final → Original.
    CycleReview,
    /// `gr`: where the work under the cursor is cited, as LSP references.
    References,
    /// `R`: show or hide the review sidebar.
    ToggleSidebar,
    /// `K`: what is under the cursor, in a popup.
    Popup,
    /// `gx`: open the link (or the cited work) under the cursor.
    OpenLink,
    /// `gd`: from a citation to its bibliography entry, from a note
    /// reference to the note.
    GotoTarget,
    /// `gz`: show the cited work in Zotero.
    OpenInZotero,
    /// `Ctrl-w` commands.
    Window(WindowCmd),
    /// What the leader menu (`Space`) runs.
    Leader(LeaderCmd),
    /// `h` / `l`: the previous or next page.
    Page {
        forward: bool,
        count: Option<usize>,
    },
    /// `c`: show a cursor.
    EnterCursor,
    /// `C` / `V`: labels on the screen; the chosen spot starts cursor or
    /// visual mode.
    Flash {
        visual: bool,
    },
    /// `f`: labels on every visible link, citation, comment, note, figure
    /// and table.
    Hints,
    /// `Enter`: the selected item's default action.
    Activate,
    /// `y` (the selected item) and `yy` (a comment's text).
    YankItem {
        comment: bool,
    },
    /// `dm{x}`
    DeleteMark(char),
    /// `dM`
    DeleteAllMarks,
    /// `zy`, `zr`, ... on selected text or a selected highlight.
    Highlight(Ink),
    /// `za` in visual mode: highlight and write a note.
    HighlightWithNote,
    /// `dd`: remove the selected highlight.
    DeleteHighlight,
    /// `#` in visual mode: search for the selection.
    SearchSelection,
}

/// Fold commands. See `docs/superpowers/specs/2026-12-15-vim-plus-design.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    /// `zc`: close the innermost open section containing the cursor.
    Close,
    /// `zo`: open the closed fold under the cursor.
    Open,
    /// `za`
    Toggle,
    /// `zC`: close the section and every section inside it.
    CloseRecursive,
    /// `zO`
    OpenRecursive,
    /// `zA`
    ToggleRecursive,
    /// `zM`
    CloseAll,
    /// `zR`
    OpenAll,
    /// `zm`: close one more heading level.
    More,
    /// `zr`: open one more heading level.
    Less,
}

/// What the parser is waiting for, for the which-key panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingKind {
    G,
    Z,
    BigZ,
    Bracket {
        forward: bool,
    },
    /// `m`
    Mark,
    /// `'` or `` ` ``
    Quote {
        exact: bool,
    },
    /// `f` `F` `t` `T`: any character follows, no panel.
    Find,
    /// `i` / `a` after `y` or in visual mode.
    Object {
        around: bool,
    },
    /// `y` waiting for its target.
    Yank,
    /// `Ctrl-w` waiting for its window command.
    Window,
    /// `d` in normal mode: `dm{x}` or `dM`.
    Delete,
    /// `dm`: the mark to delete.
    DeleteMark,
    /// `gi` in visual mode: `w " ( [ {`.
    GInner,
    /// `Space` (group `None`), or `Space` and a group key.
    Leader {
        group: Option<char>,
    },
}

/// Result of feeding one key to the parser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Feed {
    /// More keys needed; the string is what has been typed so far (for the status row).
    Pending(String),
    Command(Command),
    /// The key (or sequence) means nothing; pending state was cleared.
    Ignored,
}

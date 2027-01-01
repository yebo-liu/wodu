# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Your own highlights and notes**, in Word, Markdown and text files and in conversations. Select text (`v`, `V` or the mouse) and press `zy` for yellow, `zr` `zg` `zb` `zp` `zm` `zo` `zs` for the other colours, or `za` to write a note as well: the keys of Zotero Vim Plus. `]a` selects the next one, `Enter` opens its note, `dd` removes it. They are in the review sidebar and the lists, and `:highlights` copies all as Markdown or saves them in a file. The document is never changed: wodu keeps them in its settings folder and finds their words again when the document is edited or moved.
- **Highlights and notes go back to Word**: `:w reviewed.docx` in a Word document saves a copy in which each highlight is a comment on its words, with your note, under your name. Your co-authors open it in Word as usual. The document itself is never changed, and the copy is checked before it is written: no character of its text may differ. A highlight in a text box or an equation, where Word takes no comment, stands at the top with its words quoted. `author` under `[comments]` in the settings sets the name.
- **A reply to Claude from your notes**: `Space y h` copies your highlights and notes as a reply that quotes each passage above its note, ready to paste. In a conversation they are those on the answer in front of you; elsewhere, all of the document's.
- **Search in all conversations with Claude Code**, and reach them from the finder that `wodu` opens: `Ctrl-t` in a list turns from documents to conversations and back, `Ctrl-f` from names to what is inside, and what you typed stays. Of a conversation, what a document shows is searched: your messages and the answers.
- **Headings fold in the outline**: `h` folds one and `l` opens it, `M` folds all and `R` opens all, as in Zotero Vim Plus; `zc` `zo` `za` `zM` `zR` work there too. A folded heading says how many it hides.
- **The help page is searched by typing**: after `?`, type what you want to do (`fold`, `mark`) or a key (`zM`), and it lists the keys and commands that do it, those of the outline, the lists and the cursor too. `↑` `↓` choose, `Enter` does it, `Esc` clears and then closes.
- **What links here**: `gr` in a Markdown note lists the notes that link to it. Words typed narrow the list, and `Enter` opens the note at the link.
- **Tags lead to your notes**: `Enter` (or `f` and its letter) on a `#tag`, in the text or in the properties, lists every note that has it.
- **Embedded notes are shown**: `![[note]]`, `![[note#heading]]` and `![[note#^block]]` show that text where it is named, and fold.
- **SVG pictures and PDFs** in a note are drawn: of a PDF, the first page. `Enter` on the name opens the file.
- **HTML tables** in Markdown are tables, with joined cells, instead of lines of text.
- `H~2~O`, `10^-3^` and `:tomato:` in Markdown are H₂O, 10⁻³ and 🍅, and Dataview's `key:: value` has its key in bold.

### Changed

- **The page you are on, in every document**: the status bar says `p. 3/12` in Markdown and text files and in conversations too, where it said `24%`. There a page is a screen, as `h` and `l` turn them, so each `l` adds one. A Word file keeps Word's own pages.
- **Bold lines that Claude writes as titles are headings** in its conversations: they are in the outline, fold, and `]s` stops at them.
- **A calmer look.** Headings, links and citations share one accent colour, and the rest is told apart by weight, space and shades of the terminal's own text and background colours: main headings have a thin rule or air above them, lesser ones stand on their text, and the `■ ▶ ◦` marks before headings are gone. Bullets, captions, table rules and borders step back; code stands on a soft panel. Terminals without 24-bit colour get fixed shades.
- **The status bar** is one quiet line, with the mode's name in colour, and the scrollbar a thin mark.
- **The text column is at most 100 columns wide** unless `max_width` says otherwise; `max_width = 0` fills the window as before.
- **`y` copies at once** instead of waiting to see whether `yy` was meant. A quick second `y` still makes it `yy`.
- **Lists of long items** have a blank line between the items.

### Fixed

- **Answers in conversations with Claude Code no longer go missing**: when a scheduled task, a loop or a hook made Claude go on by itself, what it did then took the place of the answer before it. Both are shown now, each with its time.
- `]u` into a closed callout selects the link inside it, not the callout's title.
- **Word's own lists are lists**: bullets by depth instead of `*`, long items indented under their text, and no blank line between short items. They are lists in the exports too.

## [0.6.0] - 2026-12-23

### Added

- **Paths are links** in Markdown and in Claude Code's sessions: `f` and its letter (or `]u`, then `Enter`) opens `file:///Users/me/x.html`, `/Users/me/x.md` or `~/x.md:10` as it stands in the text or in code. Files that wodu reads open in wodu, others in their own app.
- **Plain text files** (`.txt`) open as they are written, with their web addresses and paths as links. The finder and the search inside files leave them out until you type `.txt` with your words, except those you have read before; `txt = true` under `[library]` always lists them.
- `Space b u` brings back the tab you closed last, in its place and at the line where you were; again, the one closed before it.

### Changed

- In Markdown outside an Obsidian vault, lines stay apart unless the file was wrapped at a column by an editor: chats, addresses and lists of facts no longer run together.
- A wide table of short cells that does not fit shows each row under its headers, several columns to a line, rather than a line for each cell.

### Removed

- `Space b r`, which opened the tabs of last time. `wodu --last`, and `Ctrl-r` in the finder that `wodu` opens, still do.

### Fixed

- Text that a Word document keeps in form fields, in tables inside tables, in text boxes inside tables, and in all but one text box of a grouped drawing is shown. Before, it was left out without a word. Every picture of a group is shown too, and so are cover pages.
- Symbols put in with Word's Insert Symbol (°, ±, −, arrows, ticks), Greek letters set in the Symbol font and non-breaking hyphens are shown in Word documents. Before, `12°` could read `12`, `α` read `a`, and `-5` read `5`.
- Numbers and letters typed at the start of a paragraph in a Word document stay as typed. Before, a point `5.` standing alone became `1.`, and `P. A. Smith` in a reference list lost the `P.`. Exports keep them too, and the numbers and boxes of Markdown lists.
- Word tables whose cells span several columns or rows: headers stand over their own columns, on screen and in exports, and a second row of headers is shown as headers. Before, values could stand beside the wrong name.
- Whole paragraphs and long captions that a Word document keeps in a heading style are shown as text, and stay out of the outline.
- Equations that fill a table cell are drawn, not shown as LaTeX.
- Chinese and Japanese text fills its lines, and no line starts with a comma or a closing bracket.

## [0.5.0] - 2026-12-21

### Added

- **Search inside files.** `Space f s` finds the paragraphs that have every word you type, in all the Word and Markdown files of your library, and `Space f S` in those of this folder. `Enter` opens the document at that place; `Space f r` brings the list back.
- **Find a command by what it does.** `:` lists every command with its keys; type a few words (`:dark`, `:next comment`, `:export`) and press `Enter`. Lines such as `:42` and `:set tw=80` work as before.
- **Mermaid diagrams drawn** in Markdown: flowcharts, sequence, state, class and ER diagrams, Gantt and pie charts, and more. They are pictures, in calm colours that suit a light or dark page, where the terminal shows pictures and [merman-cli](https://github.com/Latias94/merman) is installed (`cargo install merman-cli --locked`); `Enter` on one opens it full size, in its author's colours. Elsewhere they are drawn with lines and letters, and one that is wider than the window, or that would lose words, stays code. A copied diagram is its code, and `Space u m` shows the code.
- **Last time's tabs.** `wodu --last`, `Ctrl-r` in the finder that `wodu` opens, or `Space b r` open the tabs that were open when wodu last ended with more than one, each where you left it.
- **Changes, comments and notes together.** The review sidebar (`R`) opens on all of them in the order of the text, each with its kind, author and date, as Word's reviewing pane does. `]v` and `[v` go to the next and previous one, whatever it is, and `Space f v` lists them. The tabs and keys for one kind are as they were.

### Changed
- Building from source needs Rust 1.92

### Fixed
- The place in each document is kept when the terminal window is closed with wodu in it, not only when wodu is quit (macOS and Linux)

## [0.4.0] - 2026-12-20

### Added
- `wodu claude` opens the last conversation with Claude Code in this folder: each message you sent is a heading with Claude's final answer below it, and the document grows while Claude works. `--list`, or `Space f i` while reading, chooses from all conversations, this folder's first; words of a title, the start of an id or a `.jsonl` file open another; `--pid` opens that of a running Claude Code. Works with `--export` too
- `l` (or the right arrow) in the outline moves the text to the heading chosen and stays in the outline, to look through a document heading by heading
- Pictures in the table cells of a Word document are shown: the panels of a figure beside each other with their captions, or symbols in a legend at their size on the page
- Equations are drawn, in Word documents and Markdown: `\alpha^2 + \beta^2` is α² + β², and fractions, sums, roots and matrices stand on lines of their own. Copying a drawn equation gives its LaTeX. `Space u e` or `:set latex` shows the LaTeX instead, as before

### Fixed
- In the outline, `h` no longer opens the help page, and `?` does
- Word equations with structures inside each other (a fraction in a fraction, a power of a power) are read right, and matrices, accents, vectors, square brackets and integrals are no longer lost or changed, on screen and in exports

## [0.3.1] - 2026-12-19

### Fixed
- Figures show in their true colours. Those made for print (CMYK) came out far too bright, and those saved with the colours of a wide-gamut screen, as Mac screenshots are, a little dull

## [0.3.0] - 2026-12-18

mauna is now **wodu** (我读, "I read"): another reader for Markdown already had the old name. The command is `wodu`; settings and saved reading positions are copied from mauna's folder on first run, and `MAUNA_OPENER` / `MAUNA_SOFFICE` still work beside `WODU_OPENER` / `WODU_SOFFICE`.

wodu reads Markdown now, opens documents in tabs, and finds any file by parts of its name.

### Added
- Tabs: `wodu a.docx b.docx` opens each document in a tab. `J` and `K` go to the previous and next tab, `Space b j` shows a letter on each, and a click works too. Each tab keeps its own place, folds and search. `Space ,` lists the open tabs, the last used first, and `Space b b` goes back to the last one
- A file finder: `Space f f` searches the folders listed under `[library]` in the config file, `Space f b` the document's own folder. It matches as fzf does, with the files you read often and lately first. `wodu` without a file, or with a folder, opens it
- Markdown: `.md` files open like Word documents, with what Obsidian adds: properties, callouts, `[[links]]`, block links, embedded pictures, highlights, tags and comments. Code is coloured by language
- Links to other documents open in the same tab, in Markdown and Word; `Ctrl-o` and `Ctrl-i` go back and forward between documents
- Citations by citekey in Markdown (`[@smith2020]`): their details and `gz` come from Better BibTeX in the running Zotero
- A file changed by another program is read again, and the reading position stays
- `:e path` opens a file, with `Tab` completion; `:qa` quits with every tab
- `wodu -` reads a document from a pipe, for example an answer from an AI agent: `claude -p "..." | wodu - --name "Title"`
- Actions `find_file`, `find_in_folder`, `next_tab` and `previous_tab` for `[keymap.custom]`

### Changed
- The outline (`o`, `Space e`) is a sidebar left of the text instead of a page of its own. It stays open and follows the reading; `Ctrl-h` and `Ctrl-l` move between it and the text, and a click goes to a heading
- Long table cells wrap inside their column instead of being cut off; when the window is too narrow for the columns, each row is shown as `Header: value` lines. Bold and italic on part of a cell show
- Long lines of code wrap
- Building from source needs Rust 1.89
- `q`, `Space q`, `ZZ` and `:q` close the tab, and quit on the last one
- The reading position, marks and folds are found again by their text, so they stay in place when the document is edited between readings

### Fixed
- Lines in the review sidebar no longer lose their last letter
- `]u`, `]r` and the other brackets reach an item at the very start of the document
- A document opened by a relative path and by its full path keeps one reading position, not two

## [0.2.0] - 2026-12-18

doxx is now **mauna** (मौन), with its own repository, releases and Homebrew tap. The command is `mauna`; settings and saved reading positions are copied from doxx's folder on first run, and `DOXX_OPENER` / `DOXX_SOFFICE` still work beside `MAUNA_OPENER` / `MAUNA_SOFFICE`. Everything below came after doxx 0.1.4.

### Fixed
- Documents with equations no longer lose or repeat paragraphs: equations were matched to paragraphs by counting them, which headings, tables and equation-only paragraphs threw off, so a paragraph could be replaced by another (with its comments, citations and formatting). Equations are now read where they stand, inline in their sentence or on their own line, and inside table cells too
- Comments on headings show in the sidebar and with `]a`

### Added
- Word 97-2003 `.doc` files open too: they are converted to `.docx` with LibreOffice when installed, else with macOS's `textutil` (text only); a `.docx` renamed `.doc` is read directly
- Vim-style reading: a cursor with word, sentence, paragraph and heading motions, counts, `f`/`t` finds, marks, a jump list, visual selection and yank to the clipboard (OSC 52 over SSH)
- Search with `/` and `?` highlights matches as you type, keeps a history, and `*`/`#` search for the word under the cursor
- mauna reopens each document where you left it, with its marks and search history (`[display] restore_position`)
- `[display] scrolloff` and `[display] smooth_scroll` options; page moves are animated
- Figures scroll smoothly: one cut by the window edge shows its visible part instead of jumping
- Mouse: click places the cursor, drag selects
- Fold sections with `zc`/`zo`/`za` (and `zC` `zO` `zA` `zM` `zR` `zm` `zr`); folds are remembered per document
- Jump labels: `s` plus a few characters labels every visible match, `S` labels every visible paragraph
- A which-key panel lists the keys that can follow a prefix such as `g`, `z` or `'` (`[display] which_key`, `which_key_delay`)
- `:` command line with `:N`, `:set`, `:marks`, `:delmarks`, `:noh`, `:foldclose`/`:foldopen`, `:w file` export, `:%y`, Tab completion and history
- Footnotes and endnotes: references show as superscript numbers and the notes follow the document under "Footnotes" and "Endnotes"; markdown export writes them as `[^1]` footnotes
- JSON export keeps Word's comments (with replies and resolved state), tracked changes (author and date), hyperlink targets, notes, and reference-manager citations (EndNote, Zotero, Mendeley) with each cited work's authors, title, year, journal and DOI
- Markdown export writes hyperlinks as `[text](url)`
- Review view: tracked changes show as markup (`Space r r` cycles Markup, Final and Original; `[display] review`, `:set review=`), with comments highlighted
- `R` (or `Space r n`) opens a review sidebar listing comments (with replies and resolved state), changes, citations and notes; it follows the reading, `Ctrl-w w` or `Ctrl-l` focuses it and `Ctrl-w c` closes it
- `]c`/`[c` (also `]h`/`[h`, as hunks), `]a`/`[a`, `]r`/`[r`, `]n`/`[n` jump between tracked changes, comments, citations and note references
- `]f`/`[f`, `]t`/`[t`, `]e`/`[e`, `]u`/`[u` jump between figures (or figure captions when the pictures are not in the file), tables, display equations and links
- `gd` jumps from a citation to its reference-list entry and from a note number to the note; `gr` lists every place the work under the cursor is cited, from a citation or a reference-list entry; `gz` shows the cited work in your local Zotero library (EndNote citations are matched by DOI and title)
- Citations typed as text, `(Smith et al., 2020)` or `Smith et al. (2020)`, are linked to the document's reference list, so `]r`, `Enter`, `gd`, `gz` and the sidebar work on manuscripts without reference-manager fields; works missing from the list are marked as such
- `?` opens the key cheat sheet (as `F1` does), which scrolls with `j`/`k` when the screen is short
- The `vim` preset reads with the keys of Zotero Vim Plus, so one set of keys works in Zotero's PDF reader and in mauna: no cursor while reading (`j`/`k` scroll, `h`/`l` turn Word's pages, `p. 8/38` in the status bar); `]s` `]f` `]t` `]a` `]r` and `f` (labels on everything on screen) select an item that `Enter` opens and `y` copies; `c` shows a cursor with Vim's motions, `v` selects, `C`/`V` jump by label; marks take digits and `dm`/`dM` delete them; the `Space` menu follows the plugin (`Space /` keys, `e` outline, `f h` headings, `f g` captions, `m` marks, `r r` view, `r n` sidebar, `r t` theme, `y y` Better BibTeX citekey, `o` open in Word, `p` settings, `q` quit), with doxx's own groups on `Space z` and `Space u`
- Line numbers beside the text, as in vim: `:set number`, `:set relativenumber`, `Space u l` / `Space u L`, or `[display] number` / `relative_number`. They count screen lines, as `42G`, `:42` and `5j` do
- The viewer starts in colour (`[display] color = false` or `NO_COLOR` turn it off) and works on light terminals: it asks the terminal for its background and chooses the status bar, selection, search-match and comment fills to suit (`[display] background`, `:set background=light`, `Space r t`)
- Lists along the bottom of the screen for headings, figure and table captions, equations, citations, comments, notes, links, marks, jumps, citations missing from the reference list, and paragraphs matching a grep: type to filter, the document previews the selected entry, `Enter` goes there; `Esc` stops typing, and then a letter picks a row
- Note numbers, citations and links inside table cells work with `]n`, `]r`, `Enter`, `gd` and the sidebar too
- In a citation's details (`Enter`), `j`/`k` choose a work, `Enter` opens its DOI, `z` shows it in Zotero, `d` jumps to its entry, `y` copies the reference
- `Enter` shows the selected item: a comment thread, who changed the text and when, the full references of a citation, a note, a link; `gx` opens a link or a cited work's DOI
- README now documents the config file, `mauna config` subcommand, keymap presets, and custom key bindings ([#78](https://github.com/bgreenwell/doxx/issues/78))
- The spacebar can now be bound in `config.toml` via a literal `" "` key or the `"space"` alias
- Declared minimum supported Rust version (MSRV) of 1.88 in `Cargo.toml` ([#87](https://github.com/bgreenwell/doxx/issues/87))

### Fixed
- Headings whose paragraph style is based on a Heading style, has an outline level, or is named "heading N" under another id (as Word writes in Chinese and other languages) were read as plain paragraphs, so the outline, folds and section jumps missed them
- Text added with tracked changes, text inside hyperlinks, and words in table cells split across runs were missing or broken; tracked deletions no longer show
- A tab between words no longer glues them together

### Changed
- Documents with many pictures open up to 10 times faster: pictures are no longer decoded and re-encoded while the file is read
- `vim` is the default keymap preset; `default` and `less` remain available. In it `?` is help rather than backward search (`/` then `N` searches backward)
- In the `vim` preset `Space` opens the leader menu instead of paging down; `Ctrl-f`, `PageDown` and `Ctrl-d` still scroll
- The viewer scrolls by screen line rather than by paragraph, and the border box is gone, leaving the full window for text, a status line and a message line
- Search runs in the document view instead of a separate results page
- README Rust version badge now reflects the actual 1.88+ MSRV instead of a stale 1.70+ ([#87](https://github.com/bgreenwell/doxx/issues/87))

### Fixed
- Custom key bindings for the spacebar were silently dropped due to whitespace trimming during config parsing
- TUI text wrapping now breaks at word boundaries instead of splitting words mid-character, matching the ANSI export ([#83](https://github.com/bgreenwell/doxx/issues/83))

## doxx

The releases below are doxx's, by [@bgreenwell](https://github.com/bgreenwell).

## [0.1.4] - 2026-05-26

### Added
- `SourceCode` paragraph style renders as a distinct code block in all export formats and the TUI ([#76](https://github.com/bgreenwell/doxx/issues/76))
- Text inside `wps:txbx` shape text boxes is now extracted and rendered with box-drawing borders instead of being silently dropped ([#76](https://github.com/bgreenwell/doxx/issues/76))

### Fixed
- Numbered list items sharing the same abstract numbering definition now count sequentially instead of both restarting at 1 ([#76](https://github.com/bgreenwell/doxx/issues/76))
- Bullet-format list levels (`numFmt="bullet"`) no longer render as lettered sequences ([#76](https://github.com/bgreenwell/doxx/issues/76))
- `w:br` line break elements inside a run are now preserved, fixing multi-line code blocks concatenated into a single line ([#76](https://github.com/bgreenwell/doxx/issues/76))

## [0.1.3] - 2026-05-24

### Added
- Configurable keymap presets (`default`, `vim`, `less`) with per-user TOML overrides in `~/.config/doxx/config.toml` ([#26](https://github.com/bgreenwell/doxx/issues/26))
- Search result highlighting: current match in yellow, other matches in gray
- `--restore-position` / `-r` flag to save and restore scroll position across sessions ([#66](https://github.com/bgreenwell/doxx/issues/66))
- Inline image display in TUI via Kitty, iTerm2, or half-block fallback ([#35](https://github.com/bgreenwell/doxx/issues/35))
- NetBSD package via `pkgin install doxx`

### Fixed
- `--terminal-width` / `-w` wraps headings and text correctly in ANSI export ([#45](https://github.com/bgreenwell/doxx/issues/45))
- List bullets and numbers no longer inherit formatting from the first run of their item
- ANSI formatting no longer bleeds into adjacent unformatted runs
- Strikethrough and underline render correctly in the TUI viewer and table cells

### Changed
- Refactored document rendering into a custom `DocumentWidget`
- Split `document.rs` into focused submodules under `document/parsing/`

## [0.1.2] - 2025-10-21

### Added
- Inline equation rendering within paragraph text using `$...$` LaTeX delimiters
- ANSI export (`--export ansi`) with `--terminal-width`/`-w` and `--color-depth` options ([#45](https://github.com/bgreenwell/doxx/issues/45))
- Strikethrough text rendering in TUI and all export formats ([#47](https://github.com/bgreenwell/doxx/issues/47))
- Search state toggle: press `S` to show/hide results ([#50](https://github.com/bgreenwell/doxx/pull/50)) by [@Jianchi-Chen](https://github.com/Jianchi-Chen)

### Fixed
- Integration tests use `CARGO_BIN_EXE` for compatibility with packaging environments ([#60](https://github.com/bgreenwell/doxx/issues/60))
- Text formatting (bold, italic, colors) no longer lost during inline equation processing
- Formatting preserved in Word automatic numbered lists
- Empty search queries no longer match the entire document ([#50](https://github.com/bgreenwell/doxx/pull/50))
- Non-`.docx` files now rejected with clear error messages ([#40](https://github.com/bgreenwell/doxx/issues/40), [#56](https://github.com/bgreenwell/doxx/issues/56))
- Display equations now appear at their correct paragraph position ([#58](https://github.com/bgreenwell/doxx/issues/58))

### Changed
- Updated `ratatui-image` from v1.0 to v8.0 for Debian packaging compatibility ([#59](https://github.com/bgreenwell/doxx/issues/59))

## [0.1.1] - 2025-08-22

### Added
- Release pipeline: cross-platform binaries, crates.io publishing, Homebrew formula, SHA256 checksums
- Release automation script (`scripts/release.sh`)

### Fixed
- Image picker initialization on Windows

### Changed
- README updated to use sentence case throughout

## [0.1.0] - Initial Release

### Added
- `.docx` document parsing and terminal viewer
- Navigation, search, and outline views
- Export formats: text, markdown, JSON, CSV
- Table parsing and rendering
- Document metadata extraction
- Equation support (OMML to LaTeX)
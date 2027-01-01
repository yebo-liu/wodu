# wodu

[![Release](https://img.shields.io/github/v/release/yebo-liu/wodu?style=for-the-badge)](https://github.com/yebo-liu/wodu/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-%232196F3.svg?style=for-the-badge)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.92%2B-%23D34516.svg?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)

**A quiet reader for Word documents and Markdown notes, in the terminal.**

*我读 (wǒ dú): I read.* Open a manuscript and read it: tracked changes, comments, figures and citations included, without opening Word. Open a note and follow its links to the next one. Every document has the same keys, those of Vim and of [Zotero Vim Plus](https://github.com/ZorroStardust/zotero-vim-plus).

<div align="center">
  <img src="assets/demo.webp" alt="A tour of wodu: finding a manuscript by a few letters, its changes, comments, citations and figures, then a Markdown note in a second tab, and a conversation with Claude Code read through its outline" width="900">
</div>

## Why wodu

- **It reads what a manuscript holds.** Tracked changes as markup, final or original; comment threads; footnotes; equations; figures drawn in the terminal; tables whose long cells wrap.
- **Citations lead somewhere.** `Enter` on a citation shows the full reference, `gd` finds it in the reference list, and `gz` shows the work in your own Zotero library. Citations typed as plain text work too, and those missing from the reference list are found for you.
- **Notes read as they do in Obsidian.** Properties, callouts, checkboxes, `[[links]]`, coloured code and `[@citekeys]`.
- **The next document is a few letters away.** `Space f f` finds any file in your folders, the ones you use most first. Documents open in tabs, and wodu remembers your place in each.
- **It answers back.** Your highlights and notes go to your co-authors as comments in a copy of the Word document, and to Claude as a reply that quotes each passage.
- **It stays out of the way.** No cursor while reading, nothing that moves by itself, nothing fetched from the web, and no file of yours is ever changed.

## Install

**macOS and Linux**, with Homebrew:

```bash
brew install yebo-liu/tap/wodu
```

or with the installer script:

```bash
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/yebo-liu/wodu/releases/latest/download/wodu-installer.sh | sh
```

**Windows**, in PowerShell:

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/yebo-liu/wodu/releases/latest/download/wodu-installer.ps1 | iex"
```

**From source**, with Rust 1.92 or later:

```bash
cargo install wodu --locked
```

Ready-made binaries are on the [releases page](https://github.com/yebo-liu/wodu/releases). On Linux you also need `libxcb`, for the clipboard.

Three programs are used when you have them: [Zotero](https://www.zotero.org) 7 or later, to look up cited works, and [LibreOffice](https://www.libreoffice.org), to read old `.doc` files with their tables and pictures; and merman-cli (`cargo install merman-cli --locked`), to draw Mermaid diagrams as pictures.

Coming from mauna, as wodu was called for a day, or from doxx? wodu copies your settings and reading positions the first time it runs.

## Start reading

```bash
wodu manuscript.docx            # one document
wodu draft.docx notes.md        # each in a tab
wodu                            # find one by name
wodu --last                     # the tabs open last time
```

| Press | To |
|-------|----|
| `j` `k`, `h` `l` | Scroll, turn the page |
| `o` | Open the outline beside the text, and choose a heading |
| `]v`, `]r` | Go to the next tracked change, comment or note, or to the next citation; `Enter` shows its details |
| `f` | Put a letter on every link, citation and figure on screen; press one to open it |
| `/` | Search |
| `Ctrl-o` | Go back to where you were, across documents too |
| `Space f f` | Find another file |
| `Space` | See the menu: wait a moment and it lists every key |
| `?` | See all the keys on one page; type what you want to do (`fold`, `mark`) or a key (`zM`) to find it |
| `q` | Close. Next time the document opens where you left it |

**Answers from AI agents.** They write Markdown, often more of it than is pleasant to read as it scrolls by. `wodu claude` opens your conversation with Claude Code as a document, with an outline, folds, search and tables that fit the window:

```bash
wodu claude                  # the last conversation in this folder
wodu claude --list           # choose from all of them, this folder's first
wodu claude figure colours   # the one with these words in its title
```

<div align="center">
  <img src="assets/claude.png" alt="A conversation with Claude Code: every question and the parts of each answer in the outline on the left, the table in the first answer on the right" width="800">
</div>

Each message you sent is a heading, with the answer Claude ended on below it; the tools it used and their output are left out, and so are messages you went back on and sent again. It opens at your newest message and grows while Claude works. `Space f i` finds another conversation from inside wodu. `wodu claude --pid PID` opens the conversation of a running Claude Code, to bind to a key in your terminal.

For any other agent, pipe the answer in:

```bash
claude -p "Explain how this project is organised" | wodu - --name "How it is organised"
```

`-` reads from a pipe, Word documents too. `--search TERM` opens at a place in the text. If an agent writes to a file instead, open that: wodu reads it again whenever it changes, and stays where you are.

## Word manuscripts

<div align="center">
  <img src="assets/review.png" alt="A manuscript in wodu: the outline on the left, the text with tracked changes, a commented citation in the middle, and the review sidebar with a comment thread on the right" width="900">
</div>

Documents with tracked changes open in Markup: insertions in green, deletions in red, commented text on yellow. `Space r r` switches to the final text and the original. `R` opens the review sidebar, which follows your reading: comments, changes and notes together in the order of the text, as in Word's reviewing pane, then each kind and the citations on tabs of their own (`Ctrl-l`, then `h` `l`). `]v` goes to the next of them, whatever it is.

<table>
  <tr>
    <td width="50%"><img src="assets/citation.png" alt="Enter on a citation of two works lists their full references, with keys to open the DOI, show them in Zotero or copy them"></td>
    <td width="50%"><img src="assets/figure.png" alt="A satellite picture of a sand spit, drawn in the text above its caption"></td>
  </tr>
  <tr>
    <td align="center"><em><code>Enter</code> on a citation: the full references</em></td>
    <td align="center"><em><code>]f</code>: figures in place, as sharp as the file has them in Kitty, iTerm2 and WezTerm</em></td>
  </tr>
</table>

**Citations** made with EndNote, Zotero and Mendeley are read from the document.

| Keys | Action |
|------|--------|
| `]r` `[r` | Select the next / previous citation |
| `Enter` | The full references. With several works, `j`/`k` choose one, `Enter` opens its DOI, `z` shows it in Zotero, `d` jumps to its reference-list entry, `y` copies the reference |
| `gd` | The citation's entry in the reference list (`Ctrl-o` back) |
| `gr` | Every place the work is cited, from a citation or from its reference-list entry (with several works, any of them). Elsewhere in a Markdown note: the notes that link to it |
| `gx` | Open the cited work's DOI or link in the browser |
| `gz` | Show the cited work in Zotero |
| `Space y y` | Copy the Better BibTeX citekey |
| `Space z m` | Citations whose work is missing from the reference list |

`gz` asks the Zotero on your computer, so nothing leaves it. Switch on *Settings → Advanced → Allow other applications on this computer to communicate with Zotero*. Zotero citations open their own item; EndNote ones are looked up by DOI, title, or first author and year. Citekeys come from [Better BibTeX](https://retorque.re/zotero-better-bibtex/).

In a manuscript whose citations were flattened to text, `(Smith et al., 2020; Jones and Lee, 2019a)` is linked to the list under a heading such as "References", and a work the list lacks is marked as not found.

**Old `.doc` files** are converted in a temporary folder by LibreOffice. Without it, macOS's `textutil` is used, which keeps the text, headings and lists but not tables or pictures, and wodu says so. Set `WODU_SOFFICE` if `soffice` is somewhere unusual.

## Markdown notes

<div align="center">
  <img src="assets/note.png" alt="An Obsidian note in wodu: closed properties, links, a citekey, a warning callout, a closed callout, checkboxes, a highlight, coloured Python and a table with a wrapped cell" width="720">
</div>

wodu reads standard Markdown with tables, footnotes and task lists, and what Obsidian adds to it:

| In the file | In wodu |
|-------------|----------|
| Properties (front matter) | One closed line at the top; `Enter` or `zo` opens it |
| `> [!note] Title`, `> [!tip]-` | A callout in its colour; with `-` it starts closed. `<details>` too |
| `[[note]]`, `[[note#heading]]`, `[[note#^block]]`, `[words](other.md)` | A link: `]u` or `f`, then `Enter`. It opens in the same tab and `Ctrl-o` comes back. A link to a note that does not exist is grey. `gr` lists the notes that link to the one you read |
| `#tag`, and `tags:` in the properties | A link to the list of your notes with that tag, or with one below it (`#tag/part`) |
| `![[note]]`, `![[note#heading]]`, `![[note#^block]]` | The note's text, or that part of it, beside a line; its name opens the note, and `za` folds it |
| `file:///x.html`, `/Users/me/x.md`, `~/x.md:10`, in text or `code` | A link too, if the file is there. What wodu does not read opens in its own app |
| `![[picture.png]]`, `![words](picture.png)`, `\|300` | The picture, no larger than it is. SVG files too, and the first page of a PDF; `Enter` on the name below opens the file. Pictures on the web are links: wodu fetches nothing |
| `[@smith2020, p. 4]`, `@smith2020` | A citation: `]r`, `Enter` and `gz` ask Better BibTeX in the running Zotero for the work, `Space y y` copies the key |
| ```` ```python ```` | Code in colour, long lines wrapped with `↪` |
| ```` ```mermaid ```` | The diagram: a picture where the terminal shows pictures and [merman-cli](https://github.com/Latias94/merman) is installed (in colours that suit the page; `Enter` opens it full size in its author's), else drawn with lines and letters. Copying it gives its code, and `Space u m` shows the code |
| `<table>` | A table, with its joined cells |
| `H~2~O`, `10^-3^`, `:tomato:` | H₂O, 10⁻³, 🍅 |
| `status:: growing`, `[due:: Friday]` | A field, its key in bold |
| `$x^2$`, `$$…$$` | Maths, drawn as Word's equations are: `\alpha^2` as α², fractions and matrices on lines of their own |

Notes are looked up as Obsidian does: from the vault's root (the nearest folder above with a `.obsidian`, else the git repository), then by name, the nearest first. In a vault a single line break stays a break, unless its settings ask for strict line breaks; elsewhere it stays one too, except in files wrapped at a column by an editor, whose lines are joined.

The lists of `gr` and of a tag look in your library folders and in the vault the note is in. Words you type narrow them, and `Enter` opens the note at that place.

A file that another program changes, Markdown or Word, is read again within about two seconds, and you stay where you were.

## Your own highlights and notes

Select text with `v`, `V` or the mouse, then press `zy` to highlight it, or `za` to write a note too. It works in everything wodu opens, and never changes the document.

| Keys | Action |
|------|--------|
| `zy` `zr` `zg` `zb` `zp` `zm` `zo` `zs` | Highlight in yellow, red, green, blue, purple, magenta, orange or grey, as in Zotero Vim Plus |
| `za` | Highlight in yellow and write a note: `Enter` starts a new line, `Esc` keeps the note, `Ctrl-c` leaves it as it was |
| `]a` `[a`, or `f` and its letter | Select the next / previous highlight (or comment). Then `Enter` opens its note, a colour's keys change the colour, `y` copies the text, `yy` the note, `dd` removes it (twice when it has a note) |
| `R`, `Space f a` | See them in the review sidebar, or in a list |
| `:highlights`, `:highlights review.md` | Copy all of them as Markdown under the document's headings, or save them in a file |
| `:w reviewed.docx` | In a Word document: save a copy in which each highlight is a comment on its words, with your note, under your name |
| `Space y h` | Copy them as a reply that quotes each passage above its note. In a conversation with Claude Code they are those on the answer in front of you |

A highlight with a note is underlined. They are kept in `highlights.json`, beside wodu's settings, on this computer only. When the document is edited, wodu finds each one again by its words and the text around them; one whose text is gone is not shown, but stays in `:highlights`.

The copy for Word is the document as it is, with your comments added to those it has: before it is written, wodu checks that no character of the text differs, and it never writes over the document itself. A name without a folder is a file beside the document. A highlight without a note is a comment that says "Highlighted". One in a text box or an equation, where Word takes no comment, stands at the top of the document with its words quoted, and one that runs into an equation is marked as far as its words go. The name on the comments is yours on this computer, or `author` under `[comments]` in the settings.

## Find and switch

<table>
  <tr>
    <td width="50%"><img src="assets/finder.png" alt="The file finder: kes let finds cover-letter.docx in Papers/Kestrel"></td>
    <td width="50%"><img src="assets/tabs.png" alt="The list of open tabs, with the folder and the section being read in each, above it the document selected"></td>
  </tr>
  <tr>
    <td align="center"><em><code>Space f f</code>: letters of the name or the folder, in any order of words</em></td>
    <td align="center"><em><code>Space ,</code>: the open tabs, last used first, shown as you choose</em></td>
  </tr>
</table>

| Keys | Action |
|------|--------|
| `Space f f`, `Space Space` | Find a file in your library folders |
| `Space f b` | Find a file in this document's folder and below |
| `Space f s`, `Space f S` | Search inside the files of your library, or of this folder |
| `Space f i` | Find a conversation with Claude Code, by its title or folder |
| `Ctrl-f`, `Ctrl-t` in these lists | Turn from names to what is inside, and from documents to conversations with Claude Code, or back; what you typed stays |
| `Space ,` | The open tabs in a list, the last used first: type to filter, `Enter` goes there, `Ctrl-x` closes one, `Esc` `Esc` returns. The document above shows the one selected |
| `Space b b` | Back to the tab used before this one |
| `J` `K`, `Space b j` | Previous / next tab; a letter on every tab to go to one (a click works too) |
| `Space b o` | Close the other tabs |
| `Space b u` | Bring back the tab you closed last, where it was; again for the one before it |
| `wodu --last`, or `Ctrl-r` in the finder that `wodu` opens | The tabs of last time, each where you left it |
| `:e paper.docx` | Open a path (`Tab` completes it); a folder opens the finder there |
| `q`, `Space q`, `Space b d`, `:q` | Close the tab; on the last one, quit |
| `:qa` | Quit with every tab |

The finder matches as [fzf](https://github.com/junegunn/fzf) does: type letters of the name in order (`geodyn plu` finds `geodynamics-of-plumes.docx`), words in any order, or a folder's name. `'word` must match exactly, `!word` must not match, `^` and `$` mark the start and end (`.docx$`). Files you read often and lately come first: each opening counts, and counts half as much after a week. `wodu` without a file opens it, and `wodu folder` opens it on that folder.

**Inside the files.** `Space f s` lists the paragraphs, in Word and Markdown files alike, that have every word you type, in any order. `Enter` opens the document there with the words lit, `n` goes on to the next place, and `Space f r` brings the list back. Footnotes and comments are searched too. Nothing is indexed: the files are read as you type, 12,000 of them in about a second on an M2 Mac, longer the first time. Old `.doc` files are left out.

Tell it where your documents are in the [settings file](#settings):

```toml
[library]
folders = ["~/Papers", "~/Projects"]   # searched with every folder inside
ignore = ["old", "backup"]             # names of folders and files to leave out
```

Plain text files (`.txt`) are often data or logs, so the list and the search leave them out, except those you have read before. Type `.txt` with your words to look among them, or set `txt = true` to have them always.

Without `[library]` it searches the folder you started wodu in. Hidden folders, `node_modules` and `target` are left out, and so is what a `.ignore` file lists; `.gitignore` is not followed.

## Keys

wodu reads with the keys of [Zotero Vim Plus](https://github.com/ZorroStardust/zotero-vim-plus), the plugin that gives Zotero's PDF reader Vim keys, so one set works in both. What only wodu does sits on keys the plugin leaves free, after [LazyVim](https://www.lazyvim.org) where it has a key for the job. Most keys take a count: `5j`, `3l`, `2]a`.

<div align="center">
  <img src="assets/help.png" alt="The page of every key, opened with ?" width="720">
  <br><em><code>?</code>: every key on one page, and typing searches them</em>
</div>

<details>
<summary><b>Reading</b></summary>

There is no cursor while reading: the page scrolls.

| Keys | Action |
|------|--------|
| `j` `k`, arrows | Scroll a line |
| `h` `l` | Previous / next page: Word's pages when the file records them, else a screen. The status bar says which one you are on, as `p. 3/12` |
| `Ctrl-d` `Ctrl-u`, `Ctrl-f` `Ctrl-b` | Half a screen, a screen |
| `gg` `G` | Start, end |
| `{` `}` | Bring the previous / next paragraph to the top |
| `]s` `[s` (or `]]` `[[`) | Next / previous heading |
| `]f` `[f`, `]t` `[t`, `]e` `[e` | Figure, table, display equation. Without pictures in the file, `]f` stops at figure captions |
| `]a` `[a`, `]r` `[r`, `]n` `[n`, `]c` `[c`, `]u` `[u` | Comment, citation, note, tracked change, link |
| `]v` `[v` | The next / previous change, comment or note, whichever comes first |
| `f` | A letter on every visible link, citation, comment, note, figure and table: press one to select and open it |
| `/` `n` `N`, `*` `#` | Search, next / previous match, search the word at the selection |
| `ma`, `` `a ``, `dma`, `dM` | Set a mark (`a`-`z`, `0`-`9`), go to it, delete it, delete all |
| `Ctrl-o` `Ctrl-i` | Back / forward through jumps, and through the documents that links led to |
| `zt` `zz` `zb` | The selection (or the top line) to the top, middle, bottom |
| `zc` `zo` `za`, `zM` `zR`, `zm` `zr` | Fold the section at the top, all sections, one level more / less |
| `o`, `R` | Outline in a sidebar on the left; review sidebar on the right |
| `:` | Every command, found by typing what it does (`:dark`, `:next comment`), with its keys beside it; also the command line (`:42`, `:w notes.md`) |
| `J` `K` | Previous / next tab |
| `q` | Close the tab; on the last one, quit |

</details>

<details>
<summary><b>The selected item</b></summary>

`]a`, `]r`, `]f`, `]s` and the other brackets, and `f`, select what they reach; it is drawn reversed. Scrolling it off the screen or `Esc` clears it.

| Keys | Action |
|------|--------|
| `Enter` | Open it: a link opens in the browser, or here when it leads to a document; a citation, comment, change or note shows its details (the full references, the comment thread, who changed what and when); a figure or table comes to the top |
| `y`, `yy` | Copy it (a comment with its author, a citation's references, a link's address, a caption); `yy` copies a comment's text alone. Nothing selected: the paragraph at the top |
| `gd`, `gr` | Its entry in the reference list (or a note's text); every place its work is cited (elsewhere in a note, what links to it) |
| `gz`, `gx` | Show the cited work in Zotero; open the link or DOI |

</details>

<details>
<summary><b>Cursor and selection</b></summary>

| Keys | Action |
|------|--------|
| `c` | Show a cursor (at the selection, or the top of the screen). Then `h` `j` `k` `l`, `w` `b` `e`, `0` `^` `$`, `f` `t` + char, `(` `)` `{` `}`, `H` `M` `L` move it, `y` + motion or object copies (`yiw`, `yap`), `Esc` hides it |
| `v` | Select text from the selection or the top of the screen; `y` copies it, `yy` copies the whole paragraph |
| `C`, `V` | Type a few characters, then a label: the cursor (`C`) or a selection (`V`) starts there |
| `giw`, `gi(`, `gi[`, `gi{`, `gi"` | In a selection: a word, or the text inside brackets or quotes |
| `#` | In a selection: search for it |

Yanked text goes to the system clipboard, or through the terminal (OSC 52) over SSH. The mouse wheel scrolls, a click places the cursor and a drag selects. A closed section shows its heading and `⋯ N lines`. After a prefix key such as `Space`, `g`, `z`, `[`, `m` or `d`, a short pause lists what can follow.

</details>

<details>
<summary><b>The <code>Space</code> menu</b></summary>

| Keys | Action |
|------|--------|
| `Space /`, `?` | All keys. Type to search them, by what they do or by the key: `↑` `↓` choose, `Enter` does it, `Esc` clears and then closes |
| `Space e` | Outline: `j` `k` choose a heading, `l` shows it and stays in the outline, `Enter` goes there, `h` folds it (`l` opens it), `M` folds all and `R` opens all (or `zc` `zo` `za` `zM` `zR` as in the text), `Esc` back to the text, `o` or `q` closes it |
| `Space m` | Marks |
| `Space f` + key | Files: `f` in the library, `b` in this folder, `s` `S` search inside them, `i` conversations with Claude Code. Lists: `h` headings, `g` figure and table captions, `c` citations, `a` comments, `n` notes, `v` changes, comments and notes together, `l` links, `e` equations, `j` jumps, `/` grep the text, `w` grep the word, `r` the last list again |
| `Space r` + key | Reading view: `r` Markup → Final → Original, `m` `f` `o` choose one, `n` review sidebar, `c` `a` `v` sidebar on changes, comments, or both with the notes, `t` light or dark theme |
| `Space y` + key | Copy: `y` the citation's Better BibTeX citekey (several works: `key1,key2`), `r` its full references, `d` the whole document, `h` your highlights and notes as a reply |
| `Space z` + key | Zotero and citations: `z` show in Zotero, `o` open the DOI, `d` reference-list entry, `r` where cited, `k` details, `y` copy references, `m` citations missing from the reference list |
| `Space u` + key | Toggles: `w` text width, `c` colour, `i` pictures, `e` equations as LaTeX, `m` Mermaid diagrams drawn, `l` line numbers, `L` relative numbers, `h` search highlights, `S` smooth scrolling, `k` which-key panel |
| `Space w` + key | Windows: `h` left (outline), `l` right (review sidebar), `w` the other |
| `Space ,` | Open tabs |
| `Space b` + key | Tabs: `j` go by letter, `b` the last one, `d` close, `o` close the others, `u` bring back the one closed last |
| `Space o`, `Space p`, `Space q` | Open the document in Word (the system's app for it), settings, close the tab |

</details>

<details>
<summary><b>Lists</b></summary>

The lists (`Space f …`, `Space m`, `Space z m`, `gr`) open along the bottom of the screen on the entry nearest the reading position.

| Keys | Action |
|------|--------|
| Typing | Filter: every word must match, in any case; matches are highlighted |
| `Backspace`, `Ctrl-w` | Delete a character, a word |
| `Ctrl-j` `Ctrl-k`, `Ctrl-n` `Ctrl-p`, `Up` `Down`, `Tab` | Move; the document above shows the selected entry |
| `Ctrl-d` `Ctrl-u`, `PageDown` `PageUp` | Half a page, a page |
| `Enter` | Go there (`Ctrl-o` comes back) |
| `Esc` | Stop typing: then each row shows a letter that picks it, `j` `k` `gg` `G` move, `/` types again |
| `Esc` again, `q`, `Ctrl-c` | Close and return to where you were |

</details>

<details>
<summary><b>Review</b></summary>

| Keys | Action |
|------|--------|
| `Space r r` | Markup (both sides) → Final → Original (`Space r m`, `f`, `o` choose one) |
| `]c` `[c` (or `]h` `[h`), `]a` `[a`, `]n` `[n` | Select the next / previous tracked change, comment or highlight of yours, note reference |
| `Enter` | Details of the selected item: the comment thread, the change's author and date, the note |
| `R`, `Space r n` | Review sidebar: comments, changes, citations and notes, following the reading. `Ctrl-w w` (or `Ctrl-l`) focuses it; then `j`/`k`, `Enter`, `h`/`l` for tabs, `K`, `Esc`; `Ctrl-w c` closes it |

Footnotes and endnotes appear as superscript numbers and are listed at the end of the document; `gd` on a note number jumps to the note.

</details>

<details>
<summary><b>The <code>:</code> command line</b></summary>

`:` takes vim's commands where they make sense for reading; `Tab` completes and `Up`/`Down` recall earlier commands.

| Command | Effect |
|---------|--------|
| `:42`, `:$` | Go to line 42, to the last line |
| `:noh` | Hide search highlights |
| `:set so=3`, `:set tw=80`, `:set nu`, `:set rnu`, `:set color!`, `:set so?`, `:set` | Change, toggle or show an option for this session: `scrolloff`, `textwidth` (the column cap, 0 = full width), `number`, `relativenumber`, `smoothscroll`, `images`, `color`, `background`, `whichkey`, `foldlevel`, `review` (`:set rv=final`) |
| `:marks`, `:delm a`, `:delm!` | List marks, delete marks |
| `:foldclose`, `:foldopen` (`!` for every level) | Like `zc` / `zo` |
| `:highlights`, `:highlights review.md` | Copy your highlights and notes as Markdown, or save them in a file (`!` overwrites) |
| `:w notes.md` | Export the document (final text): `.md`, `.txt`, `.json`, `.csv` or `.ansi` by extension (`:w!` overwrites) |
| `:w reviewed.docx` | In a Word document: a copy with your highlights and notes as comments |
| `:%y`, `:y` | Copy the document, copy the cursor line |
| `:e paper.docx` | Open a file in a tab |
| `:toc`, `:help`, `:q`, `:qa` | Outline, help, close the tab, quit |

</details>

## Settings

wodu works without any settings. To change something, make a config file here:

| Platform | Path |
|----------|------|
| macOS | `~/Library/Application Support/wodu/config.toml` |
| Linux | `~/.config/wodu/config.toml` (or `$XDG_CONFIG_HOME/wodu/config.toml`) |
| Windows | `%APPDATA%\wodu\config.toml` |

`wodu config init` writes a default file and prints its path.

```toml
[keymap]
preset = "vim"          # "vim", "default" or "less"

[display]
max_width = 100         # widest text column, centred (default 100; 0 = the whole window)
images = true           # show figures without passing --images
scrolloff = 5           # lines kept visible above and below the cursor
smooth_scroll = true    # animate page moves (about 100 ms; any key finishes it)
restore_position = true # reopen each document where you left it
which_key = true        # after a prefix key (Space, g, z, [, ', y...), list what can follow
which_key_delay = 400   # milliseconds before that list opens
review = "markup"       # tracked changes at start: "markup", "final" or "original"
color = true            # colour markup, citations, links and headings (default true)
background = "auto"     # "auto" asks the terminal; "light" or "dark" to choose
number = false          # line numbers beside the text (:set number, Space u l)
relative_number = false # numbers counted from the cursor (:set relativenumber, Space u L)
latex = false           # equations as LaTeX, not drawn (:set latex, Space u e)
diagrams = true         # Mermaid diagrams drawn, not as code (:set diagrams, Space u m)

[library]
folders = []            # where Space f f looks, e.g. ["~/Papers"]; empty: the folder wodu started in
ignore = []             # names of folders and files it leaves out
txt = false             # list plain text files without being asked for .txt

[comments]
author = "Ada Lovelace" # the name on the comments of :w reviewed.docx (default: yours on this computer)
```

wodu remembers, per document, the cursor position, the marks `a`-`z`, closed folds, and recent searches and commands. It finds them again by their text, so they stay in place when you edit the document elsewhere.

<details>
<summary><b>Custom key bindings</b></summary>

Add a `[keymap.custom]` table to override or add bindings on top of the active preset:

```toml
[keymap.custom]
n = "scroll_up"
m = "scroll_down"
```

Each entry maps a **key string** to an **action name**. A custom binding always wins over the preset. With the `vim` preset it applies when no key sequence is pending, so `x = "quit"` makes `x` quit while `gx` still waits for its second key.

- Key strings: a character (`"n"`, `"/"`), a modifier combo (`"ctrl-d"`, `"shift-h"`), or a named key (`"enter"`, `"esc"`, `"backspace"`, `"tab"`, `"up"`, `"down"`, `"left"`, `"right"`, `"pageup"`, `"pagedown"`, `"home"`, `"end"`, `"f1"`, `"f2"`, `"space"`).
- Actions: `scroll_up`, `scroll_down`, `page_up`, `page_down`, `half_page_up`, `half_page_down`, `goto_start`, `goto_end`, `toggle_outline`, `find_file`, `find_in_folder`, `next_tab`, `previous_tab`, `search`, `search_next`, `search_previous`, `toggle_search_state`, `toggle_help`, `copy`, `outline_select`, `escape`, `search_delete_char`, `search_submit`.

A key or action that can't be parsed is skipped with a warning on stderr (`wodu file.docx 2>/tmp/wodu-config-errors.log` to see it). `wodu config set keymap.preset vim` and `wodu config get keymap.preset` manage the preset from the shell.

</details>

<details>
<summary><b>The <code>default</code> and <code>less</code> presets</b></summary>

For single-key reading without a cursor, run `wodu config set keymap.preset default` (or `less`).

| Key | `default` | `less` changes |
|-----|-----------|----------------|
| `↑`/`k`, `↓`/`j` | Scroll up / down | |
| `PageUp` / `PageDown` | Page up / down | also `b` / `Space` |
| `Home` / `End` | Start / end | also `g` / `G` |
| `u`, `d` | | Half page up / down (also `Ctrl-u` / `Ctrl-d`) |
| `o` | Outline | |
| `s` | Search | `/` |
| `S` | Toggle search highlighting | |
| `n` / `p` | Next / previous match | `n` / `N` |
| `c`, `F2` | Copy the view, copy search results with context | |
| `h` / `F1` | Help | |
| `q` | Quit | |

</details>

wodu asks the terminal whether its background is light or dark and picks its colours to suit: shades between the terminal's own text and background, and its blue for headings and links. If it guesses wrong, set `background`, or press `Space r t`. Colours are on unless `NO_COLOR` is set.

## Command line

```bash
wodu [OPTIONS] [FILE]...
wodu claude [--list | --pid PID | WHICH]    # a conversation with Claude Code
```

| Option | Description |
|--------|-------------|
| `-o, --outline` | Start with the outline open |
| `-p, --page <PAGE>` | Start at a page |
| `--name <TITLE>` | What to call the document read from a pipe (`wodu -`) |
| `-s, --search <TERM>` | Search and highlight a term at start |
| `-r, --restore-position` | Reopen at the last position even if `restore_position = false` |
| `--color` | Colour on, whatever the config or `NO_COLOR` says |
| `--images`, `--no-images` | Show figures inline (Kitty, iTerm2, WezTerm, Sixel, half-blocks elsewhere), or never |
| `--image-width <COLS>`, `--image-height <ROWS>`, `--image-scale <S>` | Limit or scale figures |
| `--extract-images <DIR>` | Save the document's pictures to a folder |
| `--export <FORMAT>` | Print `markdown` (a Markdown file as it is), `text`, `csv` (tables only), `json` or `ansi` instead of opening the viewer |
| `-w, --terminal-width <COLS>`, `--color-depth <auto\|1\|4\|8\|24>` | Width and colours for `--export ansi` |
| `--force-ui` | Open the viewer even when output is not a terminal |
| `--debug-terminal` | Print the terminal's image support and exit |

```bash
wodu report.docx --export markdown > report.md      # Markdown
wodu data.docx --export csv > tables.csv            # every table, as CSV
wodu paper.docx --export json | jq '.citations'     # citations, comments, changes and notes, as data
wodu paper.docx --export ansi | less -R             # coloured text in a pager
```

## Limits

- Word's own table of contents is left out: the outline has the same headings. So are page headers and footers, and the text in charts and SmartArt.
- An equation on its own line inside a table cell is shown in the cell's text, on one line.
- Pictures and embedded notes in the table cells of a Markdown file are shown by name only.
- Only the first page of a PDF is shown among a note's pictures; `![[paper.pdf#page=3]]` is a link.
- Captions numbered by Word list numbering, and captions not in English, are not found by `]f` and `]t`.
- The AGU template's caption style carries an outline level, so its captions appear as headings.
- An equation with LaTeX in it that wodu does not know is shown as LaTeX. Dataview queries are shown as code.
- Without merman-cli, a Mermaid diagram is shown as code when it is wider than the window, or when words on its arrows would be lost.

## Development

```bash
cargo build --release
cargo test
./scripts/check.sh               # format, lint, tests, release build
./scripts/readme_shots.sh        # take the pictures above again
```

The documents in the pictures are invented: [`demo-manuscript.docx`](assets/demo-manuscript.docx), made by [`make_demo_docx.py`](scripts/make_demo_docx.py), the notes in [`demo-notes`](assets/demo-notes) and the conversation in [`demo-claude`](assets/demo-claude). Only the satellite image in the manuscript is real: Farewell Spit, by NASA/GSFC/METI/ERSDAC/JAROS and the U.S./Japan ASTER Science Team, in the public domain. See [CONTRIBUTING.md](CONTRIBUTING.md) to help, and [FORK.md](FORK.md) for what changed since doxx.

## Credits

wodu began as a fork of [doxx](https://github.com/bgreenwell/doxx) by [@bgreenwell](https://github.com/bgreenwell), itself inspired by Charm's [Glow](https://github.com/charmbracelet/glow). Thank you both. It is built with [ratatui](https://ratatui.rs), [docx-rs](https://crates.io/crates/docx-rs), [comrak](https://crates.io/crates/comrak), [syntect](https://crates.io/crates/syntect), [nucleo](https://crates.io/crates/nucleo-matcher), [ratatui-image](https://crates.io/crates/ratatui-image), [resvg](https://crates.io/crates/resvg) and [hayro](https://crates.io/crates/hayro).

[MIT License](LICENSE).

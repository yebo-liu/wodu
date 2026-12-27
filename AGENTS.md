# wodu: guide for coding agents

wodu is a terminal reader for Word documents (.docx), Markdown and plain text, written in Rust. This file holds only what the code doesn't show.

## Checks

- While working, run the tests for what you changed: `cargo test NAME`, or `cargo test --test integration_test`.
- Before pushing, run `./scripts/check.sh` once: formatting, clippy with warnings as errors, all tests, the release build. CI runs the same on Linux and Windows, plus `nix build`, so code for one system needs a `cfg`, and a test must not expect `/` in a path. CI checks macOS only when started by hand (`gh workflow run CI`).
- Check more than that when a bug is hard to reproduce or a change is risky, such as one to saved state or settings, which hold people's reading positions.
- Tests don't show how the screen looks. After a change to the interface, take a picture and look at it. `--home` keeps your own settings and reading positions out of it:

  ```bash
  uv run -q --with pyte --with pillow python3 scripts/screenshot.py \
      --out /tmp/wodu.png --home "$(mktemp -d)" target/release/wodu tests/fixtures/comprehensive.docx j j
  ```

  The words after the document are keys to press; `--help` lists them.

## Scope

Do what was asked. List other work worth doing at the end of your reply, and leave it alone: a key or setting nobody asked for still has to be learned, documented and kept.

## Conventions

- **Keys** follow [Zotero Vim Plus](https://github.com/ZorroStardust/zotero-vim-plus), so that Zotero's PDF reader and wodu share one set. Use LazyVim's key only where the plugin has none. A new key also goes in the help page (`?`), the command list (`:`) and the README.
- **Both parsers build the same `Document`** (`src/document/models.rs`), so a feature that works on the document serves Word and Markdown alike. docx-rs doesn't read equations; they come from the file's XML directly.
- **Examples are invented.** The repository is public: no text, names or paths from anyone's real documents or conversations in tests, fixtures, docs or commit messages.
- **`CHANGELOG.md`** gets a line under `[Unreleased]` for each change a user would notice. Internal changes belong in the commit message only.
- **Commit messages** say in one plain line what changes for the reader. No signature blocks, except a `Co-Authored-By: Claude …` line where Claude helped.
- **Releases** happen only when the maintainer asks for one, because a version on crates.io can't be taken back. Follow [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md).

## Known limits

- Complex Word numbering schemes are only partly supported.
- Startup should stay under 100 ms and memory under 50 MB for an ordinary document.

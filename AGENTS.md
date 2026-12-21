# wodu: AI Agent Development Guide

@../CLAUDE.md

wodu is a terminal reader for Word documents (.docx) and Markdown, built with Rust. It provides rich text rendering, equations (drawn, or as LaTeX), tables, search, navigation, and multiple export formats (Markdown, CSV, JSON, ANSI, text).

## Quick Start

```bash
cargo build --release
cargo test
cargo run -- tests/fixtures/minimal.docx
cargo run -- tests/fixtures/comprehensive.docx --export ansi
```

## Project Structure

```
src/
├── main.rs              # CLI entry point (clap)
├── lib.rs               # Library root
├── config.rs            # Config file loading (~/.config/wodu/config.toml)
├── state.rs             # App state
├── claude/              # `wodu claude`: Claude Code's transcripts as Markdown
├── ui/                  # TUI (ratatui): app and event loop, tabs, opening files, finder, pickers
├── finder/              # Reading folders, ranking files, searching inside them (no drawing)
├── export.rs            # Export formats: markdown, JSON, CSV, text
├── ansi.rs              # ANSI color export
├── equation.rs          # OMML to Unicode text (library only)
├── maths/               # LaTeX maths drawn as symbols, on one line or on several
├── mermaid.rs           # Mermaid diagrams drawn with lines (mermaid-text); mermaid/picture.rs: as pictures (merman-cli); mermaid/tint.rs: their colours
├── image_extractor.rs   # Image extraction from DOCX
├── terminal_image.rs    # Terminal image rendering
├── keymap/              # Keymap presets (default, vim, less) and bindings
├── widgets/             # Custom ratatui widgets
└── document/            # Document parsing
    ├── models.rs        # Core types (Document, DocumentElement)
    ├── loader.rs        # Parsing orchestrator (Word)
    ├── markdown/        # Markdown (comrak) to the same Document; links and vaults
    ├── highlight.rs     # What source code is, for its colours (syntect)
    ├── formats.rs       # The extensions wodu opens
    ├── query.rs         # Search and outline
    └── parsing/         # Specialized parsers (headings, lists, tables, equations, formatting, numbering)
```

## Key Dependencies

- docx-rs (0.4): .docx parsing — no built-in OMML support; we parse equation XML directly
- comrak (1.4): Markdown, with Obsidian's extensions; syntect + two-face: code grammars
- nucleo-matcher + ignore: the file finder
- ratatui (0.29) + crossterm (0.29): TUI
- ratatui-image (9.0): Kitty/iTerm2/half-block image rendering
- tokio (1.0): Async runtime
- clap (4.4): CLI

## Known Issues

- Advanced numbering (#24): Complex Word numbering schemes not fully supported

## Testing

```bash
cargo test --all-features
cargo test --test integration_test
cargo test test_name -- --nocapture
```

Fixtures live in `tests/fixtures/`. Run `./scripts/regenerate-fixtures.sh` to rebuild them.

## Performance Targets

Startup < 100ms | Memory < 50MB | Rendering < 500ms | Binary ~3MB

## Development Workflow

Always run before pushing:

```bash
./scripts/quick-check.sh  # fmt, clippy, tests
./scripts/check.sh        # full: fmt --check, clippy, tests, release build
```

## Git Commit Guidelines

- No signature blocks in commit messages, except a `Co-Authored-By: Claude …` line where Claude helped

## Changelog Guidelines

User-facing changes only — internal refactors belong in commit messages.

## CI/CD

`.github/workflows/ci.yml` — Linux, macOS, Windows:
1. `cargo fmt --all -- --check` (Unix)
2. `cargo clippy --all-targets -- -D warnings` (zero warnings)
3. `cargo test --all-features`
4. `cargo build --release`
5. `nix build` (Unix)

## Resources

See `.agents/` for detailed docs: `known-issues.md`, `workflows.md`, `performance.md`, `release.md`, `ci-troubleshooting.md`, `development/`.

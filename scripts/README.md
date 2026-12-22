# Scripts

| Script | Purpose |
|--------|---------|
| `quick-check.sh` | Auto-format, clippy, tests — use during development |
| `check.sh` | Full CI mirror (fmt check, clippy, tests, release build) — use before pushing |
| `pre-push.hook` | Git hook wrapper around `check.sh` |
| `release.sh` | Bump version, validate, commit, tag, and push |
| `regenerate-fixtures.sh` | Rebuild test fixtures via pandoc and `generate_test_docs` |
| `make_demo_docx.py` | Write `assets/demo-manuscript.docx`, the invented manuscript in the README screenshots (standard library only) |
| `screenshot.py` | Drive wodu in a pseudo-terminal and render the screen as a PNG (`uv run --with pyte --with pillow python3 scripts/screenshot.py --help`) |
| `demo.py` | Play a tour of wodu and save it as `assets/demo.webp`; edit `TOUR` in it to change what it shows |
| `readme_shots.sh` | Take every README picture and the tour again |

## Setup

```bash
# Optional: auto-run full checks before every push
cp scripts/pre-push.hook .git/hooks/pre-push
chmod +x .git/hooks/pre-push
```

## Release workflow

Follow [RELEASE_CHECKLIST.md](../RELEASE_CHECKLIST.md). Once `CHANGELOG.md` is ready,
`./scripts/release.sh [major|minor|patch]` can do the version, commit and tag steps: it
bumps `Cargo.toml`, runs fmt/clippy/tests, commits, tags, and pushes. GitHub Actions then
builds the binaries; the Homebrew tap and crates.io are done by hand.

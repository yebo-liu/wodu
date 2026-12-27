# Release Checklist

## Before

- [ ] `./scripts/check.sh` passes (fmt, clippy, tests, release build)
- [ ] `CHANGELOG.md`: move `[Unreleased]` into a new `[X.Y.Z] - YYYY-MM-DD` section
- [ ] Version bumped in `Cargo.toml` (and `Cargo.lock` with `cargo check`)
- [ ] `gh workflow run CI` passes: only this run checks macOS
- [ ] `cargo run --release -- tests/fixtures/comprehensive.docx` looks right

## Release

- [ ] `git commit -am "Release X.Y.Z"` and `git push`
- [ ] `git tag vX.Y.Z && git push origin vX.Y.Z`
- [ ] The **Release** workflow (cargo-dist) builds the binaries and creates
      https://github.com/yebo-liu/wodu/releases/tag/vX.Y.Z with:
  - macOS, Linux and Windows archives and SHA256 sums
  - shell and PowerShell installers
  - `wodu.rb`, the Homebrew formula
- [ ] Homebrew: the formula is pushed to
      [yebo-liu/homebrew-tap](https://github.com/yebo-liu/homebrew-tap) by the
      release job when the repository has a `HOMEBREW_TAP_TOKEN` secret; without
      it, copy `wodu.rb` from the release into the tap's `Formula/` folder.
- [ ] crates.io: `cargo publish` (needs `cargo login` once)

## Check

- [ ] `brew update && brew upgrade wodu && wodu --version`
- [ ] `cargo install wodu && wodu --version`
- [ ] The shell installer from the release page

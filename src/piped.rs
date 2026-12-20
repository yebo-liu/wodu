//! A document read from a pipe, `wodu -`. It is kept in a file of this run,
//! so that everything else finds it as it would any other document.

use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Longer names are cut: file systems stop at 255 bytes.
const LONGEST_NAME: usize = 80;

fn dir() -> PathBuf {
    crate::image_extractor::run_dir().join("piped")
}

/// Whether `path` came from a pipe: it is gone after this run, so nothing is
/// remembered about it.
pub fn is_piped(path: &Path) -> bool {
    path.starts_with(dir())
}

/// Read standard input to its end and keep it under `name`.
pub fn read(name: &str) -> Result<PathBuf> {
    let mut stdin = std::io::stdin().lock();
    if stdin.is_terminal() {
        anyhow::bail!("`wodu -` reads a document from a pipe, as in `cat notes.md | wodu -`");
    }
    let mut bytes = Vec::new();
    stdin
        .read_to_end(&mut bytes)
        .context("Standard input could not be read")?;
    if bytes.is_empty() {
        anyhow::bail!("Nothing came through the pipe");
    }
    keep(name, &bytes)
}

/// Keep a document for this run under `name`.
fn keep(name: &str, bytes: &[u8]) -> Result<PathBuf> {
    keep_in("", name, bytes)
}

/// The same, in a folder of its own: others may have its name.
pub fn keep_in(folder: &str, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let dir = dir().join(folder);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.{}", file_stem(name), extension(bytes)));
    replace(&path, bytes)?;
    Ok(path)
}

/// Write `path` in one step, so that nobody reads half of it.
pub fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let new = path.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    // What is piped may be private, and temporary folders can be shared.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&new)?.write_all(bytes)?;
    std::fs::rename(new, path)?;
    Ok(())
}

/// Word's two formats are told by their first bytes; the rest is Markdown.
fn extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"PK\x03\x04") {
        "docx"
    } else if bytes.starts_with(b"\xD0\xCF\x11\xE0") {
        "doc"
    } else {
        "md"
    }
}

/// `name` as a file name on every system.
fn file_stem(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let mut stem = String::new();
    for c in safe.trim_matches([' ', '.']).chars() {
        if stem.len() + c.len_utf8() > LONGEST_NAME {
            break;
        }
        stem.push(c);
    }
    if stem.is_empty() {
        "piped".into()
    } else {
        stem.trim_end().into()
    }
}

/// The pipe is used up: take the keys from the terminal again. Windows reads
/// them from the console whatever standard input is.
pub fn keys_from_terminal() -> Result<()> {
    #[cfg(unix)]
    {
        // The terminal by its own name: macOS cannot wait for input on /dev/tty.
        let name = rustix::termios::ttyname(std::io::stdout(), Vec::new())
            .or_else(|_| rustix::termios::ttyname(std::io::stderr(), Vec::new()))
            .context("No terminal to show the document in")?;
        let terminal = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(name.to_string_lossy().as_ref())
            .context("The terminal could not be opened")?;
        rustix::stdio::dup2_stdin(&terminal)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit_every_file_system() {
        assert_eq!(file_stem("18 Dec 15:01 · a/b?"), "18 Dec 15-01 · a-b-");
        assert_eq!(file_stem("../.."), "-");
        assert_eq!(file_stem(" \n"), "piped");
        assert!(file_stem(&"字".repeat(200)).len() <= LONGEST_NAME);
    }

    #[test]
    fn the_first_bytes_tell_the_format() {
        assert_eq!(extension(b"PK\x03\x04rest"), "docx");
        assert_eq!(extension(b"\xD0\xCF\x11\xE0rest"), "doc");
        assert_eq!(extension(b"# Title"), "md");
    }

    #[test]
    fn kept_files_are_known_as_piped() {
        let path = keep("a title", b"# Hello").unwrap();
        assert_eq!(path.file_name().unwrap(), "a title.md");
        assert!(is_piped(&path));
        assert!(!is_piped(Path::new("/notes/a title.md")));
        std::fs::remove_dir_all(dir()).unwrap();
    }
}

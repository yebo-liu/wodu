//! Plain text files: every line as it is written, with nothing in it a mark.
//! Web addresses and paths are links.

use std::borrow::Cow;
use std::path::Path;

use anyhow::{Context, Result};
use encoding_rs::{Encoding, GBK, WINDOWS_1252};
use once_cell::sync::Lazy;
use regex::Regex;

use super::loader::{build_metadata, extract_title};
use super::markdown::links::Vault;
use super::models::*;

/// Columns from one tab stop to the next.
const TAB: usize = 8;

static ADDRESS: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"\b(?:https?://|mailto:)[^\s<>"“”`，。；、]+"#).unwrap());

/// Read the plain text file at `path`.
pub fn load(path: &Path, image_options: ImageOptions) -> Result<Document> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Could not read {}", path.display()))?;
    let mut document = parse(&decoded(&bytes), path);
    document.metadata.file_size = bytes.len() as u64;
    document.image_options = image_options;
    Ok(document)
}

/// The text of a file, whatever wrote it: Unicode, else what Windows used
/// before it, in Chinese or in the West.
pub fn decoded(bytes: &[u8]) -> Cow<'_, str> {
    if let Some((encoding, mark)) = Encoding::for_bom(bytes) {
        return encoding.decode_without_bom_handling(&bytes[mark..]).0;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Cow::Borrowed(text);
    }
    let encoding = if is_chinese(bytes) { GBK } else { WINDOWS_1252 };
    encoding.decode_without_bom_handling(bytes).0
}

/// Whether the bytes that are not ASCII go in pairs as GBK's common
/// characters do. In Western text they mostly stand alone: `°`, `µ`, `é`.
fn is_chinese(bytes: &[u8]) -> bool {
    let (mut pairs, mut others) = (0, 0);
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], bytes.get(i + 1)) {
            (0..=0x7F, _) => i += 1,
            (0xA1..=0xF7, Some(0xA1..=0xFE)) => {
                pairs += 1;
                i += 2;
            }
            _ => {
                others += 1;
                i += 1;
            }
        }
    }
    pairs > 1 && pairs > others * 9
}

/// The paragraphs of `text`: lines with no empty line between them. Empty
/// lines after the first of several stay at the end of the paragraph before.
pub fn paragraphs(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut empty = 0;
    let mut open = false;
    for line in text.lines() {
        let line = shown(line);
        if line.is_empty() {
            empty += 1;
            open = false;
            continue;
        }
        match all.last_mut() {
            Some(last) if open => {
                last.push('\n');
                last.push_str(&line);
            }
            last => {
                if let Some(last) = last.filter(|_| empty > 1) {
                    last.extend(std::iter::repeat_n('\n', empty));
                }
                all.push(line);
            }
        }
        empty = 0;
        open = true;
    }
    all
}

/// A line as a terminal can show it: tabs as spaces up to the next stop,
/// without control characters and what stands at its end.
fn shown(line: &str) -> String {
    use unicode_width::UnicodeWidthChar;
    let mut out = String::with_capacity(line.len());
    let mut column = 0;
    for c in line.trim_end().chars() {
        if c == '\t' {
            let to = TAB - column % TAB;
            out.extend(std::iter::repeat_n(' ', to));
            column += to;
        } else if !c.is_control() {
            out.push(c);
            column += c.width().unwrap_or(0);
        }
    }
    out
}

/// `text`, the contents of the file at `path`.
fn parse(text: &str, path: &Path) -> Document {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let vault = Vault::of(&path);
    let elements = paragraphs(text)
        .iter()
        .map(|p| DocumentElement::Paragraph {
            runs: runs(p, &vault),
        })
        .collect();
    let words = text.split_whitespace().count();
    Document {
        title: extract_title(&path),
        metadata: build_metadata(&path, text.len() as u64, words),
        elements,
        image_options: ImageOptions::default(),
        comments: Vec::new(),
        notes: Vec::new(),
        citations: Vec::new(),
        extra: Extra::default(),
    }
}

/// `text` with its addresses and paths as links.
fn runs(text: &str, vault: &Vault) -> Vec<FormattedRun> {
    let mut links: Vec<(usize, usize, String)> = ADDRESS
        .find_iter(text)
        .map(|m| {
            let mut address = m
                .as_str()
                .trim_end_matches(['.', ',', ';', ':', '!', '?', '\'']);
            // A bracket that opened before the address closes after it.
            while address.ends_with(')') && !address.contains('(') {
                address = address[..address.len() - 1].trim_end_matches(['.', ',']);
            }
            (m.start(), m.start() + address.len(), address.to_string())
        })
        .collect();
    let addresses = links.len();
    for path in vault.paths_in(text) {
        let taken = links[..addresses]
            .iter()
            .any(|l| l.0 < path.1 && path.0 < l.1);
        if !taken {
            links.push(path);
        }
    }
    links.sort_unstable_by_key(|l| l.0);

    let run = |text: &str, link: Option<String>| FormattedRun {
        text: text.to_string(),
        meta: RunMeta {
            link,
            ..RunMeta::default()
        },
        ..FormattedRun::default()
    };
    let mut runs = Vec::new();
    let mut at = 0;
    for (start, end, link) in links {
        if at < start {
            runs.push(run(&text[at..start], None));
        }
        runs.push(run(&text[start..end], Some(link)));
        at = end;
    }
    if at < text.len() {
        runs.push(run(&text[at..], None));
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::test_util::line_text;
    use crate::layout::{DocLayout, LayoutOptions};

    fn drawn(text: &str) -> Vec<String> {
        let d = parse(text, Path::new("/nowhere/a.txt"));
        let l = DocLayout::build(&d, 60, &LayoutOptions::default());
        l.lines
            .iter()
            .map(|v| line_text(v).trim_end().to_string())
            .collect()
    }

    #[test]
    fn lines_stand_as_they_are_written() {
        let text = "# not a heading\n* a  b\n    1. *c* _d_\n\nx\n\n\n\ny <b>z</b>\r\n";
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(drawn(text)[..lines.len()], lines);
    }

    #[test]
    fn tabs_reach_their_stops() {
        assert_eq!(shown("a\tbc\td"), "a       bc      d");
        assert_eq!(shown("板块\tx\t"), "板块    x");
        assert_eq!(shown("a\x1b[31m\x0c\0b "), "a[31mb");
    }

    #[test]
    fn addresses_are_links() {
        let d = parse(
            "(see https://x.org/a_(b)?c=1#d, or https://y.org/usr/bin).",
            Path::new("/nowhere/a.txt"),
        );
        let DocumentElement::Paragraph { runs } = &d.elements[0] else {
            panic!()
        };
        let links: Vec<_> = runs.iter().filter_map(|r| r.meta.link.clone()).collect();
        assert_eq!(
            links,
            ["https://x.org/a_(b)?c=1#d", "https://y.org/usr/bin"]
        );
    }

    #[test]
    fn older_encodings_are_read() {
        let gbk = GBK.encode("板块重建，2020 年").0;
        assert_eq!(decoded(&gbk), "板块重建，2020 年");
        assert_eq!(
            decoded(b"148\xb0C, 63 \xb5m, caf\xe9"),
            "148°C, 63 µm, café"
        );
        assert_eq!(decoded(b"\xff\xfea\0\xb0\0"), "a°");
        assert_eq!(decoded("\u{feff}板".as_bytes()), "板");
        assert_eq!(decoded(b""), "");
    }

    #[test]
    fn an_empty_file_is_a_document() {
        assert!(parse("", Path::new("/nowhere/a.txt")).elements.is_empty());
        assert!(parse("\n \n", Path::new("/nowhere/a.txt"))
            .elements
            .is_empty());
    }
}

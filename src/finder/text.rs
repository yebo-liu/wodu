//! Searching inside files, on threads of its own: the paragraphs that hold
//! every word typed, in any order and any case. Word files are read from
//! their XML alone, which is much faster than opening them.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use quick_xml::events::Event;
use regex::{Regex, RegexBuilder};

use crate::document::formats::{is_markdown, is_plain};
use crate::document::plain;

/// Paragraphs kept of one file; the rest are only counted.
const KEPT: usize = 50;
/// Characters of a paragraph kept around the first match, and before it.
const SNIPPET: usize = 300;
const BEFORE: usize = 40;
/// A part of a Word file larger than this, unpacked, is not read.
const LARGEST: u64 = 256 << 20;

/// A paragraph that matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Its text on one line, from a little before the first match.
    pub text: String,
    /// Which of the file's matching paragraphs it is, from 0.
    pub nth: usize,
}

/// What one file holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHits {
    /// The file's index in the list searched.
    pub file: usize,
    pub hits: Vec<Hit>,
    /// All the paragraphs that match, those not in `hits` too.
    pub total: usize,
}

/// A search under way. Dropping it stops it.
pub struct Search {
    receive: Receiver<FileHits>,
    stop: Arc<AtomicBool>,
    done: bool,
}

/// Where something is in the text of a file, as bytes from its start.
pub type Places = Arc<dyn Fn(&Path, &str) -> Vec<usize> + Send + Sync>;

/// What is looked for: paragraphs with all of the words, with one of the
/// places, or with both.
#[derive(Clone)]
pub struct Sought {
    pub words: Option<Words>,
    pub places: Option<Places>,
}

impl Sought {
    fn search(&self, path: &Path, text: &str) -> (Vec<Hit>, usize) {
        let Some(places) = &self.places else {
            let words = self.words.as_ref();
            return words.map_or_else(Default::default, |words| words.search(text));
        };
        let (mut hits, mut total) = (Vec::new(), 0);
        let mut from = 0;
        for at in places(path, text) {
            if at < from {
                continue;
            }
            let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
            let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
            from = end;
            let line = &text[start..end];
            if self.words.as_ref().is_some_and(|w| !w.all_in(line)) {
                continue;
            }
            if hits.len() < KEPT {
                hits.push(Hit {
                    text: snippet(line, at - start),
                    nth: total,
                });
            }
            total += 1;
        }
        (hits, total)
    }
}

/// The words of a query. All must be in one paragraph.
#[derive(Debug, Clone)]
pub struct Words(Vec<Regex>);

impl Words {
    /// None when there is nothing to look for.
    pub fn new(query: &str) -> Option<Self> {
        let mut words: Vec<&str> = query.split_whitespace().collect();
        // The longest is the rarest, as a rule: it is looked for first.
        words.sort_by_key(|w| std::cmp::Reverse(w.len()));
        let regexes: Result<Vec<Regex>, _> = words
            .iter()
            .map(|w| {
                RegexBuilder::new(&regex::escape(w))
                    .case_insensitive(true)
                    .build()
            })
            .collect();
        regexes.ok().filter(|r| !r.is_empty()).map(Words)
    }

    /// Where the words are in `text`, as bytes, in order.
    pub fn places(&self, text: &str) -> Vec<(usize, usize)> {
        let mut at: Vec<(usize, usize)> = self
            .0
            .iter()
            .flat_map(|w| w.find_iter(text).map(|m| (m.start(), m.end())))
            .collect();
        at.sort_unstable();
        at
    }

    /// Whether every word is in `text`.
    pub fn all_in(&self, text: &str) -> bool {
        self.0.iter().all(|w| w.is_match(text))
    }

    /// The paragraphs of `text`, one to a line, that hold every word.
    fn search(&self, text: &str) -> (Vec<Hit>, usize) {
        let (mut hits, mut total) = (Vec::new(), 0);
        let (first, others) = match self.0.split_first() {
            Some(split) if self.all_in(text) => split,
            _ => return (hits, total),
        };
        let mut from = 0;
        while let Some(m) = first.find_at(text, from) {
            let start = text[..m.start()].rfind('\n').map_or(0, |i| i + 1);
            let end = text[m.end()..]
                .find('\n')
                .map_or(text.len(), |i| m.end() + i);
            let line = &text[start..end];
            if others.iter().all(|w| w.is_match(line)) {
                if hits.len() < KEPT {
                    hits.push(Hit {
                        text: snippet(line, self.places(line).first().map_or(0, |p| p.0)),
                        nth: total,
                    });
                }
                total += 1;
            }
            if end >= text.len() {
                break;
            }
            from = end + 1;
        }
        (hits, total)
    }
}

/// `line` on one line, from a little before the byte `at`.
fn snippet(line: &str, at: usize) -> String {
    let joined = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let before = joined(&line[..at]);
    let spaced = !before.is_empty() && line[..at].ends_with(char::is_whitespace);
    let first = before.len() + usize::from(spaced);
    let line = joined(line);
    let skip = line[..first].chars().count().saturating_sub(BEFORE);
    let cut = if skip == 0 {
        0
    } else {
        // From the start of a word, when there is one before the match.
        let at = line.char_indices().nth(skip).map_or(0, |(i, _)| i);
        line[at..first].find(' ').map_or(at, |i| at + i + 1)
    };
    let lead = if cut > 0 { "…" } else { "" };
    let rest: String = line[cut..].chars().take(SNIPPET).collect();
    format!("{lead}{rest}")
}

/// Reads the text of a file, one paragraph to a line.
pub type Reader = fn(&Path) -> Option<Arc<str>>;

/// Look for what is `sought` in `files`, the first ones first, on every processor.
pub fn start(
    files: Arc<Vec<PathBuf>>,
    among: Option<Vec<usize>>,
    sought: Sought,
    read: Reader,
) -> Search {
    let (send, receive) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let next = Arc::new(AtomicUsize::new(0));
    let among = Arc::new(among.unwrap_or_else(|| (0..files.len()).collect()));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    for _ in 0..threads {
        let (send, stop, next) = (send.clone(), stop.clone(), next.clone());
        let (files, among, sought) = (files.clone(), among.clone(), sought.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let Some(&file) = among.get(next.fetch_add(1, Ordering::Relaxed)) else {
                    break;
                };
                // A damaged file must not end the search.
                let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    read(&files[file]).map(|text| sought.search(&files[file], &text))
                }));
                let Ok(Some((hits, total))) = found else {
                    continue;
                };
                if total > 0 && send.send(FileHits { file, hits, total }).is_err() {
                    break;
                }
            }
        });
    }
    Search {
        receive,
        stop,
        done: false,
    }
}

impl Search {
    /// What was found since the last call.
    pub fn poll(&mut self) -> Vec<FileHits> {
        let mut found = Vec::new();
        loop {
            match self.receive.try_recv() {
                Ok(f) => found.push(f),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.done = true;
                    break;
                }
            }
        }
        found
    }

    /// Every file was read, and everything given out.
    pub fn done(&self) -> bool {
        self.done
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Whether the text of `path` can be searched: old `.doc` files would have
/// to be converted one by one.
pub fn is_searchable(path: &Path) -> bool {
    !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("doc"))
}

/// A file that a cloud service keeps elsewhere until it is opened. Reading
/// it here would fetch it.
#[cfg(target_os = "macos")]
pub fn is_elsewhere(path: &Path) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    path.metadata()
        .is_ok_and(|m| m.st_flags() & SF_DATALESS != 0)
}

#[cfg(not(target_os = "macos"))]
pub fn is_elsewhere(_: &Path) -> bool {
    false
}

/// [`text_of`] as a [`Reader`].
pub fn shared_text_of(path: &Path) -> Option<Arc<str>> {
    text_of(path).map(Arc::from)
}

/// The text of a file, one paragraph to a line. None when it cannot be read.
pub fn text_of(path: &Path) -> Option<String> {
    if is_elsewhere(path) {
        return None;
    }
    if is_markdown(path) {
        let bytes = std::fs::read(path).ok()?;
        return Some(match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        });
    }
    if is_plain(path) {
        let bytes = std::fs::read(path).ok()?;
        let paragraphs = plain::paragraphs(&plain::decoded(&bytes));
        let lines = paragraphs.iter().map(|p| p.replace('\n', " "));
        return Some(lines.collect::<Vec<_>>().join("\n"));
    }
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).ok()?;
    let mut text = String::new();
    for part in ["document", "footnotes", "endnotes", "comments"] {
        let Ok(part) = zip.by_name(&format!("word/{part}.xml")) else {
            continue;
        };
        if part.size() > LARGEST {
            continue;
        }
        let mut xml = Vec::with_capacity(part.size() as usize);
        if part.take(LARGEST).read_to_end(&mut xml).is_ok() {
            paragraphs(&xml, &mut text);
        }
    }
    Some(text)
}

/// Append the paragraphs in a part of a Word file, without what tracked
/// changes deleted.
fn paragraphs(xml: &[u8], out: &mut String) {
    let mut reader = quick_xml::Reader::from_reader(xml);
    let mut in_text = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.name().as_ref() {
                b"w:t" | b"m:t" => in_text = true,
                // The same text again, for older programs.
                b"mc:Fallback" if reader.read_to_end(e.name()).is_err() => break,
                _ => {}
            },
            Ok(Event::End(e)) => match e.name().as_ref() {
                b"w:t" | b"m:t" => in_text = false,
                b"w:p" if !out.ends_with('\n') => out.push('\n'),
                _ => {}
            },
            Ok(Event::Empty(e)) => match e.name().as_ref() {
                b"w:tab" | b"w:br" | b"w:cr" => out.push(' '),
                b"w:noBreakHyphen" => out.push('-'),
                _ => {}
            },
            Ok(Event::Text(t)) if in_text => match t.unescape() {
                Ok(s) => out.extend(s.chars().map(|c| if c == '\n' { ' ' } else { c })),
                Err(_) => out.push_str(&String::from_utf8_lossy(&t)),
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(query: &str, text: &str) -> (Vec<Hit>, usize) {
        Words::new(query).unwrap().search(text)
    }

    #[test]
    fn every_word_must_be_in_one_paragraph() {
        let text = "Mantle plumes rise.\nA PLUME in the mantle\nplume\n\nmantle only";
        let (hits, total) = search("plume mantle", text);
        assert_eq!(total, 2);
        assert_eq!(hits[0].text, "Mantle plumes rise.");
        assert_eq!(
            hits[1],
            Hit {
                text: "A PLUME in the mantle".into(),
                nth: 1
            }
        );
        assert_eq!(search("plume crust", text).1, 0);
        assert!(Words::new("  ").is_none());
    }

    #[test]
    fn signs_are_letters_like_others() {
        assert_eq!(search("a.b", "axb\na.b").1, 1);
        assert_eq!(search("(2020", "Smith (2020)").1, 1);
        assert_eq!(search("板块 重建", "全球板块重建模型").1, 1);
        assert_eq!(search("émile", "Émile\n").1, 1);
    }

    #[test]
    fn a_long_paragraph_is_shown_from_near_the_match() {
        let text = format!("{}needle {}", "before ".repeat(50), "after ".repeat(200));
        let hit = &search("needle", &text).0[0];
        assert!(hit.text.starts_with("…before before"), "{}", hit.text);
        let at = hit.text.find("needle").unwrap();
        assert!(at < BEFORE + 4, "{at}");
        assert!(hit.text.chars().count() <= SNIPPET + 1);
        // One without spaces is cut in the middle.
        let text = format!("{}针", "海".repeat(90));
        assert!(search("针", &text).0[0].text.ends_with("海针"));
    }

    #[test]
    fn places_may_need_words_too() {
        let places: Places = Arc::new(|_, text| text.match_indices('#').map(|m| m.0).collect());
        let sought = |words| Sought {
            words: Words::new(words),
            places: Some(places.clone()),
        };
        let text = "  one   #a and #b\ntwo\nthree #c";
        let (hits, total) = sought("").search(Path::new(""), text);
        assert_eq!(total, 2, "one for a paragraph");
        assert_eq!(hits[0].text, "one #a and #b");
        let (hits, _) = sought("THREE").search(Path::new(""), text);
        assert_eq!((hits[0].text.as_str(), hits[0].nth), ("three #c", 0));
    }

    #[test]
    fn paragraphs_beyond_the_kept_ones_are_counted() {
        let (hits, total) = search("x", &"x\n".repeat(KEPT + 7));
        assert_eq!((hits.len(), total), (KEPT, KEPT + 7));
    }

    #[test]
    fn word_paragraphs_come_out_one_to_a_line() {
        let xml = r#"<w:document><w:body>
            <w:p><w:r><w:t>One &amp; </w:t></w:r><w:del><w:r><w:delText>gone</w:delText></w:r></w:del><w:ins><w:r><w:t>two</w:t></w:r></w:ins><w:r><w:tab/><w:t>three</w:t></w:r></w:p>
            <w:p/>
            <w:p><mc:AlternateContent><mc:Choice><w:p><w:r><w:t>box</w:t></w:r></w:p></mc:Choice><mc:Fallback><w:p><w:r><w:t>box</w:t></w:r></w:p></mc:Fallback></mc:AlternateContent></w:p>
            <w:p><m:oMath><m:r><m:t>E=m</m:t></m:r></m:oMath></w:p>
        </w:body></w:document>"#;
        let mut out = String::new();
        paragraphs(xml.as_bytes(), &mut out);
        assert_eq!(out, "One & two three\nbox\nE=m\n");
    }

    #[test]
    fn files_are_searched_and_damaged_ones_passed_over() {
        let dir = std::env::temp_dir().join(format!("wodu_text_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/minimal.docx");
        let files = vec![
            file("a.md", b"# Title\n\nsome text"),
            file("broken.docx", b"not a zip"),
            PathBuf::from(fixture),
            dir.join("gone.md"),
            file("odd.md", b"caf\xe9 text"),
        ];
        let sought = Sought {
            words: Words::new("te"),
            places: None,
        };
        let mut search = start(Arc::new(files), None, sought, shared_text_of);
        let mut found = Vec::new();
        while !search.done() {
            found.extend(search.poll());
            std::thread::yield_now();
        }
        let _ = std::fs::remove_dir_all(&dir);
        let mut at: Vec<usize> = found.iter().map(|f| f.file).collect();
        at.sort_unstable();
        assert_eq!(at, [0, 2, 4]);
    }

    /// `WODU_LIBRARY=~/Notes cargo test --release --lib how_long -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn how_long_a_library_takes() {
        let Some(roots) = std::env::var_os("WODU_LIBRARY") else {
            return;
        };
        let roots = std::env::split_paths(&roots).collect();
        let began = std::time::Instant::now();
        let mut scan = super::super::scan::start(roots, Vec::new());
        let mut files = Vec::new();
        while !scan.done() {
            files.extend(scan.poll().into_iter().map(|f| f.path));
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        files.retain(|p| is_searchable(p));
        println!("{} files listed in {:?}", files.len(), began.elapsed());
        let files = Arc::new(files);
        for query in ["zzqx", "subduction", "mantle plume", "the"] {
            let began = std::time::Instant::now();
            let mut search = start(
                files.clone(),
                None,
                Sought {
                    words: Words::new(query),
                    places: None,
                },
                shared_text_of,
            );
            let (mut n, mut total) = (0, 0);
            while !search.done() {
                for f in search.poll() {
                    n += 1;
                    total += f.total;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            println!("{query}: {total} in {n} files, {:?}", began.elapsed());
        }
    }
}

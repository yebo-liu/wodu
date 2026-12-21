//! Choosing files by what is typed, as fzf does: the letters of each word in
//! order, words in any order; `'word` exact, `!word` without, `^` start and
//! `$` end.

use std::path::PathBuf;
use std::time::SystemTime;

use nucleo_matcher::pattern::{Atom, CaseMatching, Normalization};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use unicode_normalization::UnicodeNormalization;

/// Lists longer than this are matched on several threads.
const SHARED: usize = 4000;
/// What a match in the file name is worth over one in the folder.
const IN_NAME: u32 = 40;
/// What a file used all the time is worth over one never read.
const USED: f32 = 30.0;

/// A file to choose.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    /// The folder as shown, without a slash at the end.
    pub folder: String,
    /// How much it is read in wodu, often and lately together: about 1 for
    /// once today, 0 for never (see `state::Use`).
    pub used: f32,
    /// When it was last changed.
    pub modified: Option<SystemTime>,
    /// `folder/name`, to match against.
    whole: String,
}

impl Entry {
    pub fn new(path: PathBuf, name: &str, folder: &str) -> Self {
        // macOS may store `ü` as `u` and a mark; people type one character.
        let (name, folder): (String, String) = (name.nfc().collect(), folder.nfc().collect());
        Entry {
            whole: format!("{folder}/{name}"),
            path,
            name,
            folder,
            used: 0.0,
            modified: None,
        }
    }
}

pub struct Ranker {
    /// For file names, and for whole paths.
    name: Matcher,
    path: Matcher,
    chars: Vec<char>,
}

impl Default for Ranker {
    fn default() -> Self {
        Ranker {
            name: Matcher::new(Config::DEFAULT),
            path: Matcher::new(Config::DEFAULT.match_paths()),
            chars: Vec::new(),
        }
    }
}

/// The words of a query. Case counts only in words with a capital.
fn atoms(query: &str) -> Vec<Atom> {
    query
        .nfc()
        .collect::<String>()
        .split_whitespace()
        .map(|w| Atom::parse(w, CaseMatching::Smart, Normalization::Smart))
        .filter(|a| !a.needle_text().is_empty())
        .collect()
}

/// Whether `query` asks for plain text files: `.txt`, `sites.txt`.
pub fn asks_for_plain(query: &str) -> bool {
    query.split_whitespace().any(|w| {
        let w = w.trim_end_matches('$').to_lowercase();
        w.ends_with(".txt") && !w.starts_with('!')
    })
}

impl Ranker {
    /// The entries that match, best first, as indices. With nothing typed:
    /// those read most, then those changed lately.
    pub fn rank(&mut self, entries: &[Entry], query: &str) -> Vec<usize> {
        let atoms = atoms(query);
        let mut scored = if entries.len() <= SHARED || atoms.is_empty() {
            self.scores(entries, 0, &atoms)
        } else {
            let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
            let size = entries.len().div_ceil(threads);
            let atoms = &atoms;
            std::thread::scope(|s| {
                let parts: Vec<_> = entries
                    .chunks(size)
                    .enumerate()
                    .map(|(n, part)| {
                        s.spawn(move || Ranker::default().scores(part, n * size, atoms))
                    })
                    .collect();
                let done = parts.into_iter().map(|p| p.join().unwrap_or_default());
                done.flatten().collect()
            })
        };
        scored.sort_by(|&(s, i), &(t, j)| {
            let (a, b) = (&entries[i], &entries[j]);
            t.cmp(&s)
                .then_with(|| b.used.total_cmp(&a.used))
                .then_with(|| b.modified.cmp(&a.modified))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.path.cmp(&b.path))
        });
        scored.into_iter().map(|(_, i)| i).collect()
    }

    /// The score and index of each of `entries` that matches; the first is
    /// number `first`.
    fn scores(&mut self, entries: &[Entry], first: usize, atoms: &[Atom]) -> Vec<(u32, usize)> {
        let each = entries.iter().enumerate();
        each.filter_map(|(i, e)| {
            let mut score = 0;
            for atom in atoms {
                score += self.score(atom, e)?;
            }
            if !atoms.is_empty() {
                score += bonus(e.used);
            }
            Some((score, first + i))
        })
        .collect()
    }

    fn score(&mut self, atom: &Atom, e: &Entry) -> Option<u32> {
        let in_path = atom.score(Utf32Str::new(&e.whole, &mut self.chars), &mut self.path);
        if atom.negative {
            // Without the word anywhere, folder included.
            return in_path.map(u32::from);
        }
        let in_name = atom
            .score(Utf32Str::new(&e.name, &mut self.chars), &mut self.name)
            .map(|s| u32::from(s) + IN_NAME);
        in_name.max(in_path.map(u32::from))
    }

    /// The characters the query matches in an entry's name and folder.
    pub fn hits(&mut self, e: &Entry, query: &str) -> (Vec<usize>, Vec<usize>) {
        let (mut name, mut folder) = (Vec::new(), Vec::new());
        let folder_len = e.folder.chars().count();
        for atom in atoms(query).iter().filter(|a| !a.negative) {
            let mut at = Vec::new();
            let text = Utf32Str::new(&e.name, &mut self.chars);
            if atom.indices(text, &mut self.name, &mut at).is_some() {
                name.extend(at.iter().map(|&i| i as usize));
                continue;
            }
            at.clear();
            let text = Utf32Str::new(&e.whole, &mut self.chars);
            if atom.indices(text, &mut self.path, &mut at).is_some() {
                for i in at.iter().map(|&i| i as usize) {
                    if i < folder_len {
                        folder.push(i);
                    } else if i > folder_len {
                        name.push(i - folder_len - 1);
                    }
                }
            }
        }
        for v in [&mut name, &mut folder] {
            v.sort_unstable();
            v.dedup();
        }
        (name, folder)
    }
}

/// The bonus for a file used this much: half of [`USED`] for once today,
/// closer to all of it the more it is read.
fn bonus(used: f32) -> u32 {
    (USED * (1.0 - 0.5_f32.powf(used.max(0.0)))).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn entry(path: &str) -> Entry {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        Entry::new(path.into(), name, folder)
    }

    fn days_ago(n: u64) -> Option<SystemTime> {
        Some(SystemTime::now() - Duration::from_secs(n * 24 * 60 * 60))
    }

    fn ranked(entries: &[Entry], query: &str) -> Vec<String> {
        let order = Ranker::default().rank(entries, query);
        let paths = order.into_iter().map(|i| &entries[i].path);
        paths.map(|p| p.to_string_lossy().to_string()).collect()
    }

    fn of(paths: &[&str], query: &str) -> Vec<String> {
        ranked(&paths.iter().map(|p| entry(p)).collect::<Vec<_>>(), query)
    }

    #[test]
    fn letters_in_order_and_words_in_any() {
        let all = ["n/geodynamics-of-plumes.docx", "n/subduction.docx"];
        assert_eq!(of(&all, "geodyn plu"), all[..1]);
        assert_eq!(of(&all, "plume gdn"), all[..1]);
        assert_eq!(of(&all, "xyz"), [""; 0]);
        assert_eq!(
            of(&["n/板块重建.docx", "n/a.docx"], "板重"),
            ["n/板块重建.docx"]
        );
    }

    #[test]
    fn accents_match_however_they_are_stored() {
        let all = ["n/Mu\u{308}ller.docx"];
        for query in ["müller", "mu\u{308}ller", "muller"] {
            assert_eq!(of(&all, query).len(), 1, "{query}");
        }
    }

    #[test]
    fn long_lists_rank_as_short_ones() {
        let all: Vec<Entry> = (0..SHARED + 10)
            .map(|i| entry(&format!("n/plume-{i}.docx")))
            .collect();
        let order = Ranker::default().rank(&all, "'plume-4007.");
        assert_eq!(order, [4007]);
        assert_eq!(Ranker::default().rank(&all, "plume").len(), all.len());
    }

    #[test]
    fn a_capital_makes_case_count() {
        let all = ["n/Plume.docx", "n/plume.docx"];
        assert_eq!(of(&all, "plume").len(), 2);
        assert_eq!(of(&all, "Plume"), all[..1]);
    }

    #[test]
    fn fzf_marks() {
        let all = ["old/plume.docx", "new/p-l-u-m-e.docx", "new/plume.doc"];
        assert_eq!(of(&all, "'plume").len(), 2);
        assert_eq!(of(&all, "!old").len(), 2);
        assert_eq!(of(&all, ".docx$").len(), 2);
        assert_eq!(of(&all, "'plume .doc$"), ["new/plume.doc"]);
        assert_eq!(of(&all, "^p .doc$"), ["new/plume.doc"]);
        // A mark alone, still being typed, hides nothing.
        assert_eq!(of(&all, "!").len(), 3);
    }

    #[test]
    fn the_name_counts_more_than_the_folder() {
        assert_eq!(
            of(&["plume/notes.docx", "notes/a-plume-b.docx"], "plume"),
            ["notes/a-plume-b.docx", "plume/notes.docx"]
        );
        // Words may match the two parts.
        assert_eq!(of(&["mantle/plume.docx"], "plume mantle").len(), 1);
    }

    #[test]
    fn files_in_use_come_first() {
        let mut all = vec![
            entry("a/r.docx"),
            entry("b/r.docx"),
            entry("c/r.docx"),
            entry("d/r.docx"),
        ];
        all[0].modified = days_ago(9);
        all[1].used = 1.0;
        all[2].modified = days_ago(2);
        all[3].used = 6.0;
        for query in ["", "r.docx"] {
            let order = ranked(&all, query);
            assert_eq!(order, ["d/r.docx", "b/r.docx", "c/r.docx", "a/r.docx"]);
        }
        // A better match still wins over habit.
        let mut all = [entry("n/plumes.docx"), entry("n/people-human-mess.docx")];
        all[1].used = 50.0;
        assert_eq!(ranked(&all, "plumes")[0], "n/plumes.docx");
        assert_eq!((bonus(0.0), bonus(1.0), bonus(100.0)), (0, 15, 30));
    }

    #[test]
    fn hits_light_up_the_name_first() {
        let e = entry("mantle/plume.docx");
        let mut r = Ranker::default();
        assert_eq!(r.hits(&e, "plu"), (vec![0, 1, 2], vec![]));
        assert_eq!(r.hits(&e, "man !x"), (vec![], vec![0, 1, 2]));
    }

    /// `cargo test --release -- --ignored ranks_fifty --nocapture`
    #[test]
    #[ignore]
    fn ranks_fifty_thousand_files_quickly() {
        let all: Vec<Entry> = (0..50_000)
            .map(|i| {
                entry(&format!(
                    "~/Projects/plates {}/drafts/mantle-flow-and-plume-{i}.docx",
                    i % 700
                ))
            })
            .collect();
        let mut r = Ranker::default();
        for query in [
            "p",
            "mantle plu",
            "plates 12 flow 99",
            "man flow plu pla docx",
        ] {
            let start = std::time::Instant::now();
            let n = r.rank(&all, query).len();
            let took = start.elapsed();
            println!("{query:?}: {n} in {took:?}");
            assert!(took < Duration::from_millis(50), "{query:?} took {took:?}");
        }
    }
}

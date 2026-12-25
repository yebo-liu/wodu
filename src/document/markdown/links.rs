//! Where the links of a Markdown file lead: the vault it is in, and the
//! files that names in it mean, as Obsidian looks them up.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use once_cell::sync::Lazy;
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::document::formats::is_markdown;
use crate::layout::wrap::MISSING;

/// `https:`, `mailto:`, `zotero:`, but not `C:`.
static SCHEME: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(?i)[a-z][a-z0-9+.-]+:").unwrap());

/// Where a path may stand in running text: `file:///x`, `/x/y`, `~/x`, but
/// not the end of `and/or`, `a//b` or `https://x`.
static PATH: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"(?:^|[^A-Za-z0-9_./~:\\-]|:\s?)((?:file://|~?/)[^\s<>"“”`|，。；、]+)"#).unwrap()
});
/// A line in a file, as compilers and Claude Code write it: `a.rs:10:3`.
static LINE: Lazy<Regex> = Lazy::new(|| Regex::new(r":\d+(?:[:-]\d+)?$").unwrap());

/// A list of the vault's files is good for this long: long enough to follow
/// a few links, short enough to see a new note.
const FRESH: Duration = Duration::from_secs(10);
/// Files listed at most, for a note in a very large folder.
const MOST: usize = 100_000;

/// The files of a folder by name, in lower case.
type Names = HashMap<String, Vec<PathBuf>>;

/// What a single line break in a paragraph does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breaks {
    /// It ends the line, as in Obsidian.
    Keep,
    /// It joins the lines, as in standard Markdown, and in Obsidian when its
    /// settings say so.
    Join,
    /// It joins them where the text was wrapped (see `breaks`).
    Meant,
}

/// The notes a file belongs with.
pub struct Vault {
    pub root: PathBuf,
    /// The file itself, and its folder.
    file: PathBuf,
    folder: PathBuf,
    /// The file is shown inside another: links within it name it too.
    pub inside: bool,
    pub breaks: Breaks,
    names: OnceLock<Arc<Names>>,
    /// What is in the folders looked into.
    folders: Mutex<HashMap<PathBuf, Vec<OsString>>>,
}

impl Vault {
    /// The vault `file` is in: the nearest folder above with a `.obsidian`,
    /// else the git repository, else the file's own folder.
    pub fn of(file: &Path) -> Self {
        let folder = file.parent().unwrap_or(Path::new("")).to_path_buf();
        let above = |mark: &str| folder.ancestors().find(|f| f.join(mark).exists());
        let obsidian = above(".obsidian");
        let breaks = match obsidian {
            None => Breaks::Meant,
            Some(vault) if strict_line_breaks(vault) => Breaks::Join,
            Some(_) => Breaks::Keep,
        };
        let root = obsidian.or_else(|| above(".git")).unwrap_or(&folder);
        Vault {
            root: root.to_path_buf(),
            breaks,
            names: OnceLock::new(),
            folders: Mutex::default(),
            file: file.to_path_buf(),
            folder,
            inside: false,
        }
    }

    /// The file a wikilink means: a path from the vault's root, then from
    /// the note's folder, then a name anywhere in the vault, the nearest
    /// first. `.md` may be left out.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        let name = name.trim().trim_start_matches('/');
        if name.is_empty() {
            return None;
        }
        let with_md = format!("{name}.md");
        for folder in [&self.root, &self.folder] {
            for name in [&with_md, name] {
                let path = clean(&folder.join(name));
                if path.is_file() {
                    return Some(self.as_on_disk(path));
                }
            }
        }
        let names = self.names.get_or_init(|| names_in(&self.root));
        [&with_md, name].iter().find_map(|name| {
            let wanted = fold(name);
            let last = wanted.rsplit('/').next()?;
            names
                .get(last)?
                .iter()
                .filter(|path| {
                    let path = fold(&path.to_string_lossy()).replace('\\', "/");
                    path.ends_with(&format!("/{wanted}"))
                })
                .min_by_key(|path| (self.distance(path), path.as_os_str().len()))
                .cloned()
        })
    }

    /// `path` as its folders spell it: macOS and Windows find `plume.md`
    /// when the file is `Plume.md`, and one file should have one name.
    fn as_on_disk(&self, path: PathBuf) -> PathBuf {
        let Ok(below) = path.strip_prefix(&self.root) else {
            return path;
        };
        let mut out = self.root.clone();
        for part in below.components() {
            let wanted = part.as_os_str();
            let mut folders = match self.folders.lock() {
                Ok(folders) => folders,
                Err(_) => return path,
            };
            let names = folders.entry(out.clone()).or_insert_with(|| {
                let entries = std::fs::read_dir(&out).into_iter().flatten().flatten();
                entries.map(|e| e.file_name()).collect()
            });
            let name = match names.iter().any(|n| n == wanted) {
                true => wanted.to_os_string(),
                false => {
                    let folded = fold(&wanted.to_string_lossy());
                    let same = |n: &&OsString| fold(&n.to_string_lossy()) == folded;
                    names
                        .iter()
                        .find(same)
                        .cloned()
                        .unwrap_or_else(|| wanted.to_os_string())
                }
            };
            drop(folders);
            out.push(name);
        }
        out
    }

    /// Folders to climb and go down from the note to `path`.
    fn distance(&self, path: &Path) -> usize {
        let to = path.parent().unwrap_or(path);
        let same = self
            .folder
            .components()
            .zip(to.components())
            .take_while(|(a, b)| a == b)
            .count();
        self.folder.components().count() + to.components().count() - 2 * same
    }

    /// The target of `[[target]]` as `RunMeta::link` keeps it.
    pub fn wikilink(&self, target: &str) -> String {
        let (name, place) = split_place(target);
        if name.is_empty() {
            return self.here(place);
        }
        match self.find(name) {
            Some(path) => format!("{}{place}", path.display()),
            None => format!("{MISSING}{name}"),
        }
    }

    /// `#place` in the file itself.
    fn here(&self, place: String) -> String {
        match self.inside {
            true => format!("{}{place}", self.file.display()),
            false => place,
        }
    }

    /// The note that `![[target]]`, or `![](target)`, shows the text of, and
    /// which part of it.
    pub fn note(&self, target: &str, wikilink: bool) -> Option<(PathBuf, String)> {
        let (name, place) = split_place(target);
        let path = match (name, wikilink) {
            ("", _) if place.len() > 1 => self.file.clone(),
            (name, true) => self.find(name)?,
            (name, false) => self.file(&decode(name))?,
        };
        let place = match wikilink {
            true => place,
            false => decode(&place),
        };
        (is_markdown(&path) && path.is_file()).then_some((path, place))
    }

    /// The target of `[words](target)` as `RunMeta::link` keeps it.
    pub fn link(&self, target: &str) -> String {
        if target.starts_with('#') {
            return self.here(decode(target));
        }
        let target = match target.strip_prefix("file://") {
            Some(path) => path,
            None if is_address(target) => return target.to_string(),
            None => target,
        };
        // A `#` in a name is written %23: split first.
        let (name, place) = split_place(target);
        let (name, place) = (decode(name), decode(&place));
        match self.file(&name) {
            Some(path) => format!("{}{place}", path.display()),
            None => format!("{MISSING}{name}"),
        }
    }

    /// The target of a path written as itself, without a link's brackets:
    /// `file:///x.html`, `/x/y.md`, `~/x.md:10`. A plain path has to be
    /// there: `/help` and `/usr` are words.
    pub fn written(&self, path: &str) -> Option<String> {
        if path.starts_with("file://") {
            return Some(self.link(path));
        }
        let below = path.strip_prefix("~/").or_else(|| {
            let below = path.strip_prefix('/')?;
            below.trim_end_matches('/').contains('/').then_some(below)
        })?;
        if below.is_empty() || path.contains('\n') {
            return None;
        }
        let there = |path: &str| {
            let path = crate::config::expand_home(path);
            path.exists().then(|| path.display().to_string())
        };
        there(path).or_else(|| there(&LINE.replace(path, "")))
    }

    /// The paths in running `text`: where each starts and ends, and its
    /// target. Punctuation after one is the sentence's, unless a file's name
    /// has it.
    pub fn paths_in(&self, text: &str) -> Vec<(usize, usize, String)> {
        if !text.contains('/') {
            return Vec::new();
        }
        let ends = |c: char| ".,;:!?)]}'’*…！？：）】」".contains(c);
        let found = PATH.captures_iter(text).filter_map(|c| c.get(1));
        found
            .filter_map(|m| {
                let whole = m.as_str();
                let bare = whole.trim_end_matches(ends);
                let mut path = whole;
                loop {
                    let target = self.written(path).filter(|t| !t.starts_with(MISSING));
                    if let Some(target) = target {
                        return Some((m.start(), m.start() + path.len(), target));
                    }
                    if path.len() <= bare.len() {
                        break;
                    }
                    path = &path[..path.len() - path.chars().next_back()?.len_utf8()];
                }
                // An address is meant as one: say that its file is gone.
                let target = self.written(bare)?;
                Some((m.start(), m.start() + bare.len(), target))
            })
            .collect()
    }

    /// The file or folder at `name`, seen from the note.
    pub fn file(&self, name: &str) -> Option<PathBuf> {
        let beside = clean(&self.folder.join(name));
        if beside.exists() {
            return Some(self.as_on_disk(beside));
        }
        self.find(name)
    }
}

/// An address for another program: `https://…`, `mailto:…`, `zotero://…`.
pub fn is_address(target: &str) -> bool {
    SCHEME.is_match(target) || target.starts_with("//")
}

/// Letters and digits in lower case, white space and dashes as one dash:
/// how both Obsidian's and GitHub's links to headings compare.
pub fn slug(text: &str) -> String {
    let words = text
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '_'))
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        })
        .filter(|w| !w.is_empty());
    words.collect::<Vec<_>>().join("-")
}

/// `name` and `#place`, if any.
fn split_place(target: &str) -> (&str, String) {
    match target.split_once('#') {
        Some((name, place)) => (name.trim(), format!("#{}", place.trim())),
        None => (target.trim(), String::new()),
    }
}

/// Whether the vault's settings say `strictLineBreaks`.
fn strict_line_breaks(root: &Path) -> bool {
    std::fs::read(root.join(".obsidian").join("app.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|settings| settings.get("strictLineBreaks")?.as_bool())
        .unwrap_or(false)
}

/// For comparing names: composed characters, lower case.
pub fn fold(name: &str) -> String {
    name.nfc().flat_map(char::to_lowercase).collect()
}

/// `path` without `.` and `..`.
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// `%20` and its like as characters. What is not valid stays as it is.
pub fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .filter(|_| bytes[i] == b'%')
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// The files under `root` by name, listed again after a while. Of several
/// threads that ask, one lists them and the others wait for it.
fn names_in(root: &Path) -> Arc<Names> {
    type Lists = HashMap<PathBuf, (Instant, Arc<Names>)>;
    static LISTS: Lazy<Mutex<Lists>> = Lazy::new(Default::default);
    let mut lists = LISTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, names)) = lists.get(root) {
        if at.elapsed() < FRESH {
            return names.clone();
        }
    }
    let mut names = Names::new();
    let walk = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .hidden(true)
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some("node_modules" | "target")))
        .build();
    let files = walk
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| !t.is_dir()));
    for entry in files.take(MOST) {
        let name = fold(&entry.file_name().to_string_lossy());
        names.entry(name).or_default().push(entry.into_path());
    }
    let names = Arc::new(names);
    lists.insert(root.to_path_buf(), (Instant::now(), names.clone()));
    names
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::fs;

    /// A folder of files, removed with this value.
    pub struct Folder(pub PathBuf);

    impl Folder {
        pub fn new(name: &str, files: &[&str]) -> Self {
            let dir = std::env::temp_dir().join(format!("wodu_{name}_{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            for file in files {
                let path = dir.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, "").unwrap();
            }
            Folder(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn notes_are_found_as_obsidian_does() {
        let dir = Folder::new(
            "vault",
            &[
                ".obsidian/app.json",
                "Plume.md",
                "a/note.md",
                "a/near/Dune.md",
                "b/Dune.md",
                "b/deep/Only here.md",
                "b/Mu\u{308}ller.md",
                "inner/.obsidian/app.json",
                "inner/Dune.md",
                "inner/note.md",
            ],
        );
        let at = |f: &str| dir.0.join(f);
        let v = Vault::of(&at("a/note.md"));
        assert_eq!(v.breaks, Breaks::Keep);
        assert_eq!(v.find("Plume"), Some(at("Plume.md")));
        assert_eq!(v.find("only HERE"), Some(at("b/deep/Only here.md")));
        // One file has one name, however a link spells it.
        assert_eq!(v.find("plume"), Some(at("Plume.md")));
        assert_eq!(v.file("NEAR/dune.md"), Some(at("a/near/Dune.md")));
        // The nearest of two, unless the link says which.
        assert_eq!(v.find("Dune"), Some(at("a/near/Dune.md")));
        assert_eq!(v.find("b/Dune"), Some(at("b/Dune.md")));
        assert_eq!(v.find("deep/Only here.md"), Some(at("b/deep/Only here.md")));
        assert_eq!(v.find("Müller"), Some(at("b/Mu\u{308}ller.md")));
        assert_eq!(v.find("Nowhere"), None);
        assert_eq!(v.find(""), None);
        // A vault in a vault is its own.
        let v = Vault::of(&at("inner/note.md"));
        assert_eq!(v.find("Dune"), Some(at("inner/Dune.md")));
        assert_eq!(v.find("Plume"), None);
    }

    #[test]
    fn targets_as_they_are_kept() {
        let dir = Folder::new("targets", &["a/note.md", "my note.md", "a/x#1.md"]);
        let v = Vault::of(&dir.0.join("a/note.md"));
        assert_eq!(v.breaks, Breaks::Meant, "no vault");
        let note = dir.0.join("my note.md").display().to_string();
        assert_eq!(
            v.link("../my%20note.md#Some%20part"),
            format!("{note}#Some part")
        );
        assert_eq!(v.link("#part"), "#part");
        assert_eq!(v.link("https://x.org/a#b"), "https://x.org/a#b");
        assert_eq!(v.link("mailto:a@b.c"), "mailto:a@b.c");
        assert_eq!(v.link("gone.md#x"), "missing:gone.md");
        let odd = dir.0.join("a").join("x#1.md").display().to_string();
        assert_eq!(v.link("x%231.md"), odd);
        assert_eq!(v.wikilink("#Heading"), "#Heading");
        assert_eq!(v.wikilink("gone"), "missing:gone");
    }

    #[test]
    fn settings_decide_line_breaks() {
        let dir = Folder::new("breaks", &[".obsidian/app.json", "n.md"]);
        let strict = r#"{"strictLineBreaks": true}"#;
        fs::write(dir.0.join(".obsidian/app.json"), strict).unwrap();
        assert_eq!(Vault::of(&dir.0.join("n.md")).breaks, Breaks::Join);
    }

    #[test]
    fn headings_as_links_write_them() {
        assert_eq!(slug("Some Part: 2.1"), slug("some-part-21"));
        assert_eq!(slug("Some Part: 2.1"), slug("Some Part 2.1"));
        assert_eq!(slug("方法 与 材料"), "方法-与-材料");
        assert_ne!(slug("One"), slug("Two"));
    }

    #[test]
    fn percent_signs() {
        assert_eq!(decode("a%20b%E6%9D%BF"), "a b板");
        assert_eq!(decode("100% sure %zz %"), "100% sure %zz %");
        assert_eq!(decode("%ff"), "%ff");
    }
}

//! `wodu claude`: a conversation with Claude Code as a document, which grows
//! while Claude works.

mod transcript;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use anyhow::{bail, Context, Result};
use jiff::tz::TimeZone;

use crate::finder::scan::{Found, Scan};
use transcript::Transcript;

/// How often an open conversation is looked at for more.
const LOOK_EVERY: Duration = Duration::from_millis(1500);

/// Conversations `--list` shows.
const LISTED: usize = 20;

/// Claude Code's own folder.
fn home() -> Result<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => Ok(dir.into()),
        None => Ok(dirs::home_dir().context("No home folder")?.join(".claude")),
    }
}

/// What Claude Code calls the folder it keeps the conversations of `folder` in.
fn kept_as(folder: &Path) -> String {
    let mut name = String::new();
    for c in folder.to_string_lossy().chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c);
        } else {
            name.extend(std::iter::repeat_n('-', c.len_utf16()));
        }
    }
    name
}

/// The conversations kept in `dir`, the last written first.
fn kept_in(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, path)| path).collect()
}

/// Where the conversations held in `folder` are kept, or those of the
/// nearest folder above it that has some.
fn place_of(home: &Path, folder: &Path) -> Option<PathBuf> {
    folder
        .ancestors()
        .map(|f| home.join("projects").join(kept_as(f)))
        .find(|dir| !kept_in(dir).is_empty())
}

fn held_in(home: &Path, folder: &Path) -> Vec<PathBuf> {
    place_of(home, folder).map_or(Vec::new(), |dir| kept_in(&dir))
}

/// Where the conversations of the folder wodu started in are kept.
pub fn kept_here() -> Option<PathBuf> {
    place_of(&home().ok()?, &std::env::current_dir().ok()?)
}

/// Look through all conversations, on threads of its own.
pub fn scan() -> Scan {
    look_through(home().unwrap_or_default(), kept_here())
}

/// The conversations in `home`. Those a program had with Claude, of which
/// there may be thousands, count only when kept in `here`.
fn look_through(home: PathBuf, here: Option<PathBuf>) -> Scan {
    let (send, receive) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::spawn(move || {
        let folders = std::fs::read_dir(home.join("projects"));
        let folders = folders.into_iter().flatten().flatten();
        let files: Vec<PathBuf> = folders.flat_map(|f| kept_in(&f.path())).collect();
        let next = AtomicUsize::new(0);
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        std::thread::scope(|s| {
            for _ in 0..threads.min(files.len()) {
                let (send, next, files) = (send.clone(), &next, &files);
                let (here, stopped) = (here.as_deref(), &stopped);
                s.spawn(move || {
                    while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let ours = path.parent() == here;
                        let Ok(t) = Transcript::glance(path) else {
                            continue;
                        };
                        if !t.is_held() || (t.by_program() && !ours) {
                            continue;
                        }
                        let found = Found {
                            path: path.clone(),
                            modified: path.metadata().and_then(|m| m.modified()).ok(),
                            shown_as: Some((t.title(), t.folder())),
                        };
                        if stopped.load(Ordering::Relaxed) || send.send(found).is_err() {
                            return;
                        }
                    }
                });
            }
        });
    });
    Scan::of(receive, stop)
}

/// The conversations' texts, as documents show them, by where they are kept,
/// and how long each file was: reading them all takes seconds, once.
static TEXTS: Mutex<Option<Texts>> = Mutex::new(None);
type Texts = HashMap<PathBuf, (u64, Arc<str>)>;

/// What was said in the conversation kept at `path`, a paragraph to a line.
pub fn text_of(path: &Path) -> Option<Arc<str>> {
    let length = path.metadata().ok()?.len();
    let known = |texts: &Option<Texts>| texts.as_ref()?.get(path).cloned();
    match TEXTS.lock().ok().and_then(|t| known(&t)) {
        Some((then, text)) if then == length => return Some(text),
        _ => {}
    }
    let transcript = Transcript::read(path).ok()?;
    let text: Arc<str> = transcript.markdown(&TimeZone::system()).into();
    if let Ok(mut texts) = TEXTS.lock() {
        let texts = texts.get_or_insert_default();
        texts.insert(path.to_path_buf(), (length, text.clone()));
    }
    Some(text)
}

/// A time as the list shows it.
pub fn clock(when: SystemTime) -> String {
    let when = jiff::Timestamp::try_from(when).ok();
    transcript::clock(when, &TimeZone::system())
}

/// The documents made of conversations in this run, by what they were made of.
static OPEN: Mutex<Option<HashMap<PathBuf, PathBuf>>> = Mutex::new(None);

/// The conversation kept at `path` as a document that grows with it, and the
/// heading of its newest message.
pub fn open(path: &Path) -> Result<(PathBuf, Option<String>)> {
    let made = OPEN
        .lock()
        .ok()
        .and_then(|o| o.as_ref()?.get(path).cloned());
    if let Some(document) = made {
        return Ok((document, None));
    }
    let conversation = Conversation::of(Transcript::read(path)?)?;
    let opened = (conversation.document.clone(), conversation.newest());
    conversation.follow();
    Ok(opened)
}

/// Whether `document` was made of a conversation in this run.
pub fn is_conversation(document: &Path) -> bool {
    let made = |open: &HashMap<PathBuf, PathBuf>| open.values().any(|d| d == document);
    OPEN.lock()
        .is_ok_and(|open| open.as_ref().is_some_and(made))
}

/// The conversation whose id begins with `id`, in any folder: the last written.
fn by_id(home: &Path, id: &str) -> Option<PathBuf> {
    if id.len() < 4 || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    let folders = std::fs::read_dir(home.join("projects")).ok()?;
    let mut found: Vec<PathBuf> = folders
        .flatten()
        .flat_map(|f| kept_in(&f.path()))
        .filter(|p| id_of(p).starts_with(id))
        .collect();
    found.sort_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
    found.pop()
}

fn id_of(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}

/// The conversation `which` names: a file, the start of an id, or words of
/// a title in this folder; with none, the last one held in this folder.
fn find(home: &Path, folder: &Path, which: &str) -> Result<Transcript> {
    let read = |path: &Path| {
        Transcript::read(path).with_context(|| format!("Cannot read {}", path.display()))
    };
    if which.ends_with(".jsonl") {
        return read(Path::new(which));
    }
    if let Some(path) = by_id(home, which) {
        return read(&path);
    }
    let wanted: Vec<String> = which.split_whitespace().map(str::to_lowercase).collect();
    held_in(home, folder)
        .iter()
        .filter_map(|path| Transcript::read(path).ok())
        .find(|t| {
            let title = t.title().to_lowercase();
            t.prompts() > 0 && wanted.iter().all(|w| title.contains(w))
        })
        .with_context(|| match which {
            "" => format!("No conversation with Claude Code in {}", folder.display()),
            _ => {
                format!("No conversation “{which}” in this folder; `wodu claude --list` shows them")
            }
        })
}

/// The conversation the Claude Code with this process number is in.
fn of_process(home: &Path, pid: u32) -> Result<Transcript> {
    let session = std::fs::read(home.join("sessions").join(format!("{pid}.json")))
        .with_context(|| format!("No Claude Code with process number {pid}"))?;
    let session: serde_json::Value = serde_json::from_slice(&session)?;
    let id = session["sessionId"].as_str().unwrap_or_default();
    let path = by_id(home, id).context("Nothing was said in this conversation yet")?;
    Ok(Transcript::read(&path)?)
}

/// A conversation to show.
pub struct Conversation {
    transcript: Transcript,
    document: PathBuf,
    written: String,
}

impl Conversation {
    pub fn open(which: &str, pid: Option<u32>) -> Result<Self> {
        let home = home()?;
        let transcript = match pid {
            Some(pid) => of_process(&home, pid)?,
            None => find(&home, &std::env::current_dir()?, which)?,
        };
        Conversation::of(transcript)
    }

    fn of(transcript: Transcript) -> Result<Self> {
        if transcript.prompts() == 0 {
            bail!("Nothing was said in this conversation yet");
        }
        let written = transcript.markdown(&TimeZone::system());
        let document = crate::piped::keep_in(
            &id_of(transcript.path()),
            &transcript.title(),
            written.as_bytes(),
        )?;
        Ok(Conversation {
            transcript,
            document,
            written,
        })
    }

    /// The conversation as a Markdown file of this run.
    pub fn document(&self) -> &Path {
        &self.document
    }

    /// The heading of the newest message.
    pub fn newest(&self) -> Option<String> {
        self.transcript.newest(&TimeZone::system())
    }

    /// Keep the file in step with the conversation until wodu ends.
    pub fn follow(mut self) {
        if let Ok(mut open) = OPEN.lock() {
            let made = (self.transcript.path().to_path_buf(), self.document.clone());
            open.get_or_insert_default().extend([made]);
        }
        std::thread::spawn(move || loop {
            std::thread::sleep(LOOK_EVERY);
            // Most that Claude Code adds changes nothing here.
            if matches!(self.transcript.read_on(), Ok(true)) {
                let now = self.transcript.markdown(&TimeZone::system());
                if now != self.written
                    && crate::piped::replace(&self.document, now.as_bytes()).is_ok()
                {
                    self.written = now;
                }
            }
        });
    }
}

/// Print the last conversations held in this folder.
pub fn list() -> Result<()> {
    let folder = std::env::current_dir()?;
    let zone = TimeZone::system();
    let mut left = 0;
    let mut shown = 0;
    for path in held_in(&home()?, &folder) {
        if shown == LISTED {
            left += 1;
            continue;
        }
        let Ok(t) = Transcript::read(&path) else {
            continue;
        };
        if t.prompts() == 0 {
            continue;
        }
        shown += 1;
        let id: String = id_of(t.path()).chars().take(8).collect();
        let (when, count) = (t.last_sent(&zone), t.prompts());
        println!("{id:8}  {when:>12}  {count:>4}  {}", t.title());
    }
    if shown == 0 {
        bail!("No conversation with Claude Code in {}", folder.display());
    }
    if left > 0 {
        println!("and {left} older");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Claude Code's folder with conversations (folder, id, title), the last
    /// one the newest.
    fn claude_home(name: &str, held: &[(&str, &str, &str)]) -> PathBuf {
        let home = std::env::temp_dir().join(format!("wodu-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for (i, (folder, id, title)) in held.iter().enumerate() {
            let dir = home.join("projects").join(kept_as(Path::new(folder)));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("{id}.jsonl"));
            let prompt = r#"{"type":"user","message":{"content":"Hello"}}"#;
            let title = format!(r#"{{"type":"custom-title","customTitle":"{title}"}}"#);
            std::fs::write(&path, format!("{prompt}\n{title}\n")).unwrap();
            let when = SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + i as u64);
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(when).unwrap();
        }
        home
    }

    #[test]
    fn folders_are_named_as_claude_code_names_them() {
        assert_eq!(
            kept_as(Path::new("/Users/me/My_notes/板 1.0")),
            "-Users-me-My-notes---1-0"
        );
    }

    #[test]
    fn all_conversations_are_looked_through() {
        let home = claude_home(
            "all",
            &[
                ("/work/app", "aaaa1111", "Fix the figures"),
                ("/other", "bbbb2222", "Elsewhere"),
                ("/other", "cccc3333", "Run by a program"),
                ("/other", "dddd4444", "A long one"),
            ],
        );
        let other = home.join("projects").join(kept_as(Path::new("/other")));
        let program = r#"{"type":"user","entrypoint":"sdk-cli","message":{"content":"Go"}}"#;
        std::fs::write(other.join("cccc3333.jsonl"), format!("{program}\n")).unwrap();
        let said = r#"{"type":"user","cwd":"/other","message":{"content":"Long ago"}}"#;
        let filling = "x".repeat(1 << 20);
        let title = r#"{"type":"custom-title","customTitle":"A long one"}"#;
        let long = format!("{said}\n{filling}\n{title}\n");
        std::fs::write(other.join("dddd4444.jsonl"), long).unwrap();
        std::fs::write(other.join("eeee5555.jsonl"), "").unwrap();

        let titles = |here: Option<PathBuf>| {
            let mut scan = look_through(home.clone(), here);
            let mut found = Vec::new();
            while !scan.done() {
                found.extend(scan.poll());
                std::thread::sleep(Duration::from_millis(1));
            }
            let mut shown: Vec<_> = found.into_iter().filter_map(|f| f.shown_as).collect();
            shown.sort();
            shown
        };
        let told = |title: &str, folder: &str| (title.to_string(), folder.to_string());
        assert_eq!(
            titles(None),
            [
                told("A long one", "/other"),
                told("Elsewhere", ""),
                told("Fix the figures", ""),
            ]
        );
        assert!(titles(Some(other)).contains(&told("Go", "")));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn what_was_said_is_searched_and_grows() {
        let home = claude_home("said", &[("/work", "aaaa1111", "Sowing")]);
        let path = kept_in(&home.join("projects").join("-work")).remove(0);
        let add = |line: &str| {
            use std::io::Write;
            let mut file = std::fs::File::options().append(true).open(&path).unwrap();
            writeln!(file, "{line}").unwrap();
        };
        let has = |words: &str| text_of(&path).unwrap().contains(words);
        assert!(has("Hello"));
        assert!(!has("Sow the peas"));
        add(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Sow the peas."}]}}"#,
        );
        assert!(has("Sow the peas"));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn conversations_are_found() {
        let home = claude_home(
            "found",
            &[
                ("/work/app", "aaaa1111", "Fix the figures"),
                ("/work/app", "bbbb2222", "A new name"),
                ("/other", "cccc3333", "Elsewhere"),
            ],
        );
        let title = |folder: &str, which: &str| {
            find(&home, Path::new(folder), which)
                .map(|t| t.title())
                .ok()
        };
        assert_eq!(title("/work/app", "").as_deref(), Some("A new name"));
        assert_eq!(title("/work/app/src/ui", "").as_deref(), Some("A new name"));
        assert_eq!(
            title("/work/app", "FIGURES fix").as_deref(),
            Some("Fix the figures")
        );
        assert_eq!(title("/work/app", "cccc").as_deref(), Some("Elsewhere"));
        assert_eq!(title("/work/app", "nothing"), None);
        assert_eq!(title("/nowhere", ""), None);
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        std::fs::write(home.join("sessions/7.json"), r#"{"sessionId":"aaaa1111"}"#).unwrap();
        assert_eq!(of_process(&home, 7).unwrap().title(), "Fix the figures");
        assert!(of_process(&home, 8).is_err());
        std::fs::remove_dir_all(home).unwrap();
    }
}

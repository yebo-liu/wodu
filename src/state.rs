//! Document state persistence
//!
//! This module handles saving and loading document state (scroll position, search, view mode)
//! across sessions. State is stored in a platform-specific config directory.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime},
};

use crate::layout::TextPos;

/// State for a single document
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentState {
    /// Element index of the reading position (older versions saved only this)
    pub scroll_offset: usize,
    /// Last search query
    pub last_search: String,
    /// When this document was last accessed
    #[serde(default = "SystemTime::now")]
    pub last_accessed: SystemTime,
    /// Cursor position in the text
    #[serde(default)]
    pub pos: Option<TextPos>,
    /// Text at the top of the window
    #[serde(default)]
    pub top_pos: Option<TextPos>,
    /// Marks a-z
    #[serde(default)]
    pub marks: HashMap<char, TextPos>,
    /// Recent searches, oldest first
    #[serde(default)]
    pub search_history: Vec<String>,
    /// Element indices of folded headings
    #[serde(default)]
    pub folds: Vec<usize>,
    /// Recent `:` commands, oldest first
    #[serde(default)]
    pub command_history: Vec<String>,
    /// The start of the text at `pos` and `top_pos`, at each mark and at
    /// each of `folds`: places are found again by it when the file was
    /// edited (see `reader::place`).
    #[serde(default)]
    pub pos_text: String,
    /// The review mode those texts were read in: Final leaves deleted words
    /// out. Empty in older files.
    #[serde(default)]
    pub review: String,
    #[serde(default)]
    pub top_text: String,
    #[serde(default)]
    pub mark_texts: HashMap<char, String>,
    #[serde(default)]
    pub fold_texts: Vec<String>,
}

impl Default for DocumentState {
    fn default() -> Self {
        Self {
            scroll_offset: 0,
            last_search: String::new(),
            last_accessed: SystemTime::now(),
            pos: None,
            top_pos: None,
            marks: HashMap::new(),
            search_history: Vec::new(),
            folds: Vec::new(),
            command_history: Vec::new(),
            pos_text: String::new(),
            review: String::new(),
            top_text: String::new(),
            mark_texts: HashMap::new(),
            fold_texts: Vec::new(),
        }
    }
}

/// The name a document's state is saved under: its absolute path, so that
/// `paper.docx` and `~/work/paper.docx` share one entry.
fn key(path: &Path) -> String {
    absolute(path).to_string_lossy().to_string()
}

/// `path` from the root, without `..`. Links are left as they are, except
/// those a `..` comes after: only the disk knows where it leads.
pub fn absolute(path: &Path) -> PathBuf {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let parts: Vec<Component> = full.components().collect();
    let Some(last) = parts.iter().rposition(|c| *c == Component::ParentDir) else {
        return full;
    };
    let above: PathBuf = parts[..=last].iter().collect();
    match above.canonicalize() {
        Ok(above) => above.join(parts[last + 1..].iter().collect::<PathBuf>()),
        Err(_) => full,
    }
}

/// How much a document is used: 1 for each opening, halved for every
/// [`HALVES`] since. Often and lately are one number this way.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Use {
    /// The sum at `at`.
    sum: f32,
    at: SystemTime,
}

const HALVES: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Opening a document again this soon is the same reading.
const SAME_READING: Duration = Duration::from_secs(60 * 60);
/// Less than this is as good as never.
const FORGOTTEN: f32 = 0.001;

impl Use {
    fn once(at: SystemTime) -> Self {
        Use { sum: 1.0, at }
    }

    /// What it comes to at `now`.
    pub fn now(self, now: SystemTime) -> f32 {
        let age = now.duration_since(self.at).unwrap_or_default();
        self.sum * 0.5_f32.powf(age.as_secs_f32() / HALVES.as_secs_f32())
    }

    fn again(self, now: SystemTime) -> Self {
        let age = now.duration_since(self.at).unwrap_or_default();
        let more = if age < SAME_READING { 0.0 } else { 1.0 };
        Use {
            sum: self.now(now) + more,
            at: now,
        }
    }
}

/// Documents open in tabs, in their order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tabs {
    pub files: Vec<PathBuf>,
    /// Which of them was in front.
    pub front: usize,
}

/// Global state manager for all documents
#[derive(Debug, Serialize, Deserialize)]
pub struct StateManager {
    /// Map of absolute file paths to their state
    documents: HashMap<String, DocumentState>,
    /// How much each document is used, by absolute path.
    #[serde(default)]
    uses: HashMap<String, Use>,
    /// The tabs open in the windows that ended last, the newest at the end.
    #[serde(default)]
    pub windows: Vec<Tabs>,
    /// What 0.5.0 kept of them: those of one window.
    #[serde(default, skip_serializing)]
    last_tabs: Tabs,
}

/// Windows whose tabs are kept.
const WINDOWS: usize = 10;

impl StateManager {
    /// Create a new empty state manager
    pub fn new() -> Self {
        Self {
            documents: HashMap::new(),
            uses: HashMap::new(),
            windows: Vec::new(),
            last_tabs: Tabs::default(),
        }
    }

    /// Load state from disk, or create new if doesn't exist
    pub fn load() -> Result<Self> {
        let state_path = Self::state_file_path()?;

        if !state_path.exists() {
            return Ok(Self::new());
        }

        let contents = fs::read_to_string(&state_path).context("Failed to read state file")?;

        let mut manager: StateManager =
            serde_json::from_str(&contents).context("Failed to parse state file")?;

        if manager.windows.is_empty() {
            let old = std::mem::take(&mut manager.last_tabs);
            manager.window_ended(old);
        }

        // Clean up old entries (older than 90 days)
        manager.cleanup_old_entries(Duration::from_secs(90 * 24 * 60 * 60));

        Ok(manager)
    }

    /// A window ended with these tabs open.
    pub fn window_ended(&mut self, tabs: Tabs) {
        if tabs.files.is_empty() {
            return;
        }
        self.windows.retain(|w| w.files != tabs.files);
        self.windows.push(tabs);
        let over = self.windows.len().saturating_sub(WINDOWS);
        self.windows.drain(..over);
    }

    /// Save state to disk
    pub fn save(&self) -> Result<()> {
        let state_path = Self::state_file_path()?;

        // Create parent directory if it doesn't exist
        if let Some(parent) = state_path.parent() {
            fs::create_dir_all(parent).context("Failed to create state directory")?;
        }

        let contents = serde_json::to_string_pretty(self).context("Failed to serialize state")?;

        // Written beside and moved into place: another wodu never reads half
        // a file.
        let beside = state_path.with_extension(format!("json.{}", std::process::id()));
        fs::write(&beside, contents).context("Failed to write state file")?;
        fs::rename(&beside, &state_path).context("Failed to write state file")?;

        Ok(())
    }

    /// Get state for a document
    pub fn get_state(&self, file_path: &Path) -> Option<DocumentState> {
        self.documents
            .get(&key(file_path))
            // Older versions saved under the path as it was typed.
            .or_else(|| self.documents.get(&*file_path.to_string_lossy()))
            .cloned()
    }

    /// The documents read before and how much they are used now, in no order.
    pub fn read_before(&self, now: SystemTime) -> HashMap<PathBuf, f32> {
        // Read before openings were counted: once, when it was last read.
        let uncounted = self.documents.iter().map(|(path, state)| {
            let once = Use::once(state.last_accessed);
            (path, once)
        });
        uncounted
            .chain(self.uses.iter().map(|(path, used)| (path, *used)))
            .map(|(path, used)| (PathBuf::from(path), used.now(now)))
            .collect()
    }

    /// Count an opening of a document.
    pub fn count_opening(&mut self, file_path: &Path, now: SystemTime) {
        let key = key(file_path);
        let before = self.uses.get(&key).copied().or_else(|| {
            let state = self.documents.get(&key)?;
            Some(Use::once(state.last_accessed))
        });
        let used = before.map_or(Use::once(now), |used| used.again(now));
        self.uses.insert(key, used);
    }

    /// Update state for a document
    pub fn set_state(&mut self, file_path: &Path, state: DocumentState) {
        self.documents.remove(&*file_path.to_string_lossy());
        self.documents.insert(key(file_path), state);
    }

    /// Remove old entries that haven't been accessed recently
    fn cleanup_old_entries(&mut self, max_age: Duration) {
        let now = SystemTime::now();
        self.documents.retain(|_, state| {
            now.duration_since(state.last_accessed)
                .map(|age| age < max_age)
                .unwrap_or(false)
        });
        self.uses.retain(|_, used| used.now(now) > FORGOTTEN);
    }

    /// Get the platform-specific state file path
    ///
    /// Returns:
    /// - macOS: ~/Library/Application Support/wodu/state.json
    /// - Linux: ~/.config/wodu/state.json
    /// - Windows: %APPDATA%\wodu\state.json
    fn state_file_path() -> Result<PathBuf> {
        let config_dir = dirs::config_dir().context("Failed to determine config directory")?;

        Ok(crate::config::app_dir(&config_dir).join("state.json"))
    }
}

impl Default for StateManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_state_manager_new() {
        let manager = StateManager::new();
        assert_eq!(manager.documents.len(), 0);
    }

    #[test]
    fn a_relative_path_is_the_same_document() {
        let mut manager = StateManager::new();
        manager.set_state(Path::new("a b.docx"), DocumentState::default());
        let absolute = std::env::current_dir().unwrap().join("a b.docx");
        assert!(manager.get_state(&absolute).is_some());
    }

    #[test]
    fn use_is_often_and_lately_in_one() {
        let day = Duration::from_secs(24 * 60 * 60);
        let now = SystemTime::now();
        let mut m = StateManager::new();
        for ago in (1..=10).rev() {
            m.count_opening(Path::new("/daily.md"), now - day * ago);
        }
        m.count_opening(Path::new("/today.md"), now - day / 4);
        m.count_opening(Path::new("/yesterday.md"), now - day);
        // Looked into ten times in an hour: one reading.
        for minute in 0..10u32 {
            let at = now - day * 2 + Duration::from_secs(60) * minute;
            m.count_opening(Path::new("/once.md"), at);
        }
        let used = m.read_before(now);
        let of = |p: &str| used[&absolute(Path::new(p))];
        assert!(of("/daily.md") > 4.0);
        assert!(of("/daily.md") > of("/today.md"));
        assert!(of("/today.md") > of("/yesterday.md"));
        assert!(of("/yesterday.md") > of("/once.md"));
        // Left alone for long, what was used daily is passed by what is new.
        let later = now + day * 30;
        m.count_opening(Path::new("/new.md"), later);
        let used = m.read_before(later);
        assert!(used[&absolute(Path::new("/new.md"))] > used[&absolute(Path::new("/daily.md"))]);
        // A clock set back does no harm.
        assert!(Use::once(later).now(now) <= 1.0);
    }

    #[test]
    fn documents_read_before_openings_were_counted() {
        let now = SystemTime::now();
        let week = Duration::from_secs(7 * 24 * 60 * 60);
        let mut m = StateManager::new();
        let state = DocumentState {
            last_accessed: now - week,
            ..DocumentState::default()
        };
        m.set_state(Path::new("/old.docx"), state);
        let path = PathBuf::from("/old.docx");
        #[cfg(not(windows))]
        {
            assert!((m.read_before(now)[&path] - 0.5).abs() < 0.01);
            m.count_opening(&path, now);
            assert!((m.read_before(now)[&path] - 1.5).abs() < 0.01);
        }
        let _ = path;
    }

    #[test]
    fn a_path_with_parent_folders_is_the_same_document() {
        let here = std::env::current_dir().unwrap();
        // Windows resolves `..` by itself, and has another way to write
        // canonical paths.
        #[cfg(not(windows))]
        let here = here.canonicalize().unwrap();
        assert_eq!(absolute(Path::new("src/../a.docx")), here.join("a.docx"));
        let gone = Path::new("no such folder/../a.docx");
        assert!(absolute(gone).ends_with("a.docx"));
    }

    #[test]
    fn the_windows_that_ended_last_are_kept() {
        let tabs = |names: &[&str]| Tabs {
            files: names.iter().map(PathBuf::from).collect(),
            front: 0,
        };
        let mut manager = StateManager::new();
        manager.window_ended(tabs(&["/a", "/b"]));
        manager.window_ended(tabs(&["/c"]));
        manager.window_ended(tabs(&[]));
        manager.window_ended(tabs(&["/a", "/b"]));
        assert_eq!(manager.windows, [tabs(&["/c"]), tabs(&["/a", "/b"])]);
        for n in 0..20 {
            manager.window_ended(tabs(&[&format!("/{n}")]));
        }
        assert_eq!(manager.windows.len(), WINDOWS);
        assert_eq!(manager.windows[WINDOWS - 1], tabs(&["/19"]));
    }

    #[test]
    fn a_relative_path_saved_by_an_older_version_is_found_and_renamed() {
        let mut manager = StateManager::new();
        let old = DocumentState {
            scroll_offset: 7,
            ..DocumentState::default()
        };
        manager.documents.insert("a.docx".into(), old);
        let path = Path::new("a.docx");
        let state = manager.get_state(path).unwrap();
        assert_eq!(state.scroll_offset, 7);
        manager.set_state(path, state);
        assert_eq!(manager.documents.len(), 1);
        assert!(!manager.documents.contains_key("a.docx"));
    }

    #[test]
    fn state_saved_by_an_older_version_loads() {
        let old = r#"{"documents":{"/a.docx":{"scroll_offset":3,"last_search":"x",
            "marks":{"a":{"block":2,"ch":0}},"folds":[4]}}}"#;
        let manager: StateManager = serde_json::from_str(old).unwrap();
        let state = manager.get_state(Path::new("/a.docx"));
        #[cfg(not(windows))]
        assert_eq!(state.unwrap().folds, vec![4]);
        #[cfg(windows)]
        let _ = state;
    }

    #[test]
    fn test_set_and_get_state() {
        let mut manager = StateManager::new();
        let path = PathBuf::from("/test/document.docx");

        let state = DocumentState {
            scroll_offset: 42,
            last_search: "test".to_string(),
            ..DocumentState::default()
        };

        manager.set_state(&path, state.clone());

        let retrieved = manager.get_state(&path).unwrap();
        assert_eq!(retrieved.scroll_offset, 42);
        assert_eq!(retrieved.last_search, "test");
    }

    #[test]
    fn test_cleanup_old_entries() {
        let mut manager = StateManager::new();
        let path = PathBuf::from("/test/old.docx");

        // Create a state with an old timestamp
        let old_time = SystemTime::now() - Duration::from_secs(100 * 24 * 60 * 60); // 100 days ago
        let state = DocumentState {
            last_accessed: old_time,
            ..DocumentState::default()
        };

        manager.set_state(&path, state);
        assert_eq!(manager.documents.len(), 1);

        // Clean up entries older than 90 days
        manager.cleanup_old_entries(Duration::from_secs(90 * 24 * 60 * 60));

        // Old entry should be removed
        assert_eq!(manager.documents.len(), 0);
    }

    #[test]
    fn reading_position_round_trips() {
        let mut state = DocumentState {
            pos: Some(TextPos { block: 7, ch: 12 }),
            top_pos: Some(TextPos { block: 6, ch: 0 }),
            search_history: vec!["pole".into()],
            folds: vec![4, 9],
            command_history: vec!["set so=2".into()],
            ..DocumentState::default()
        };
        state.marks.insert('a', TextPos { block: 3, ch: 1 });
        let json = serde_json::to_string(&state).unwrap();
        let back: DocumentState = serde_json::from_str(&json).unwrap();
        assert_eq!(back.pos, state.pos);
        assert_eq!(back.top_pos, state.top_pos);
        assert_eq!(back.marks, state.marks);
        assert_eq!(back.search_history, state.search_history);
        assert_eq!(back.folds, state.folds);
        assert_eq!(back.command_history, state.command_history);
    }

    #[test]
    fn old_state_without_position_loads() {
        let json = r#"{"scroll_offset": 9, "last_search": "x"}"#;
        let state: DocumentState = serde_json::from_str(json).unwrap();
        assert_eq!(state.scroll_offset, 9);
        assert!(state.pos.is_none());
        assert!(state.marks.is_empty());
    }

    #[test]
    fn test_state_file_path_returns_path() {
        let path = StateManager::state_file_path();
        assert!(path.is_ok());
        let path = path.unwrap();
        assert!(path.ends_with("wodu/state.json") || path.ends_with("wodu\\state.json"));
    }
}

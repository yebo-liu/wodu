use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

use crate::keymap::{Action, KeyBinding, Keymap, KeymapPreset};

/// What wodu was called before, the latest name first.
const FORMER_NAMES: [&str; 2] = ["mauna", "doxx"];

/// wodu's folder in `config_dir`. The first time, the folder it had under its
/// last name (settings, saved reading positions) is copied across.
pub fn app_dir(config_dir: &std::path::Path) -> PathBuf {
    let dir = config_dir.join("wodu");
    if dir.exists() {
        return dir;
    }
    let old = FORMER_NAMES
        .iter()
        .map(|name| config_dir.join(name))
        .find(|old| old.is_dir());
    if let Some(old) = old.filter(|_| std::fs::create_dir_all(&dir).is_ok()) {
        if let Ok(entries) = std::fs::read_dir(&old) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    let _ = std::fs::copy(&path, dir.join(entry.file_name()));
                }
            }
        }
    }
    dir
}

/// The environment variable `WODU_{name}`, or the same under a former name.
pub fn env_var(name: &str) -> Option<std::ffi::OsString> {
    ["WODU", "MAUNA", "DOXX"]
        .iter()
        .find_map(|app| std::env::var_os(format!("{app}_{name}")))
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub keymap: KeymapConfig,
    #[serde(default)]
    pub display: DisplayConfig,
    #[serde(default, skip_serializing_if = "LibraryConfig::is_empty")]
    pub library: LibraryConfig,
    #[serde(default, skip_serializing_if = "CommentsConfig::is_empty")]
    pub comments: CommentsConfig,
}

/// [comments]: what `:w copy.docx` writes into the copy.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CommentsConfig {
    /// author = "Ada Lovelace": the name on your comments. Not set: your
    /// name on this computer.
    #[serde(default)]
    pub author: Option<String>,
}

impl CommentsConfig {
    fn is_empty(&self) -> bool {
        self.author.is_none()
    }

    /// The name comments are written under.
    pub fn author(&self) -> String {
        let set = self
            .author
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty());
        set.map_or_else(own_name, String::from)
    }
}

/// The name of whoever is logged in: the full one where the system tells
/// it, else the one they log in with.
fn own_name() -> String {
    let login = ["USER", "LOGNAME", "USERNAME"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .filter(|name| !name.is_empty());
    let full = full_name(login.as_deref());
    full.or(login).unwrap_or_else(|| "Reader".to_string())
}

#[cfg(target_os = "macos")]
fn full_name(_login: Option<&str>) -> Option<String> {
    let out = std::process::Command::new("id").arg("-F").output().ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !name.is_empty()).then_some(name)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn full_name(login: Option<&str>) -> Option<String> {
    let users = std::fs::read_to_string("/etc/passwd").ok()?;
    let line = users.lines().find(|l| l.split(':').next() == login)?;
    let name = line.split(':').nth(4)?.split(',').next()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(not(unix))]
fn full_name(_login: Option<&str>) -> Option<String> {
    None
}

/// [library]: where `Space f f` looks for files.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LibraryConfig {
    /// folders = ["~/Notes", "~/Papers"]: read with every folder below them.
    #[serde(default)]
    pub folders: Vec<String>,
    /// ignore = ["old", "backup"]: names of files and folders to pass over.
    #[serde(default)]
    pub ignore: Vec<String>,
    /// txt = true: list and search plain text files like the others, not
    /// only when `.txt` is typed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub txt: bool,
}

impl LibraryConfig {
    fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.ignore.is_empty() && !self.txt
    }

    /// The folders, with `~` as the home folder.
    pub fn roots(&self) -> Vec<PathBuf> {
        self.folders.iter().map(|f| expand_home(f)).collect()
    }
}

/// `~` and `~/x` to the home folder.
pub fn expand_home(path: &str) -> PathBuf {
    let rest = match path {
        "~" => Some(""),
        _ => path.strip_prefix("~/"),
    };
    match (rest, dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// [display] max_width = 100: keep the text column at most this many columns wide,
/// centred in the window (unset: 100; 0: use the whole window).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DisplayConfig {
    #[serde(default)]
    pub max_width: Option<u16>,
    /// [display] images = true: show figures inline in the viewer without
    /// passing --images (--no-images still turns them off).
    #[serde(default)]
    pub images: bool,
    /// [display] scrolloff = 5: lines kept visible above and below the cursor.
    #[serde(default)]
    pub scrolloff: Option<u16>,
    /// [display] smooth_scroll = true: animate page moves.
    #[serde(default)]
    pub smooth_scroll: Option<bool>,
    /// [display] restore_position = true: reopen a document where you left it.
    #[serde(default)]
    pub restore_position: Option<bool>,
    /// [display] which_key = true: list the keys that can follow a prefix.
    #[serde(default)]
    pub which_key: Option<bool>,
    /// [display] which_key_delay = 400: milliseconds before that list opens.
    #[serde(default)]
    pub which_key_delay: Option<u64>,
    /// [display] review = "markup": how tracked changes show at start
    /// ("markup", "final" or "original").
    #[serde(default)]
    pub review: Option<String>,
    /// `dark`, `light`, or `auto` (ask the terminal): which fills suit the
    /// terminal's background.
    #[serde(default)]
    pub background: Option<String>,
    /// Colour markup, citations, links and headings in the viewer (default
    /// on; `NO_COLOR` turns it off, `--color` on).
    #[serde(default)]
    pub color: Option<bool>,
    /// Line numbers beside the text (`:set number`).
    #[serde(default)]
    pub number: bool,
    /// Line numbers counted from the cursor (`:set relativenumber`).
    #[serde(default)]
    pub relative_number: bool,
    /// Equations as LaTeX, not as they are read (`:set latex`).
    #[serde(default)]
    pub latex: bool,
    /// Mermaid diagrams drawn (`:set diagrams`). On when not set.
    #[serde(default)]
    pub diagrams: Option<bool>,
}

impl DisplayConfig {
    /// Whether the viewer starts with colour, unless `--color` says so.
    pub fn color(&self) -> bool {
        self.color
            .unwrap_or_else(|| std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()))
    }

    pub fn scrolloff(&self) -> u16 {
        self.scrolloff.unwrap_or(5)
    }

    pub fn smooth_scroll(&self) -> bool {
        self.smooth_scroll.unwrap_or(true)
    }

    pub fn diagrams(&self) -> bool {
        self.diagrams.unwrap_or(true)
    }

    pub fn restore_position(&self) -> bool {
        self.restore_position.unwrap_or(true)
    }

    pub fn which_key(&self) -> bool {
        self.which_key.unwrap_or(true)
    }

    pub fn which_key_delay(&self) -> u64 {
        self.which_key_delay.unwrap_or(400)
    }

    pub fn review(&self) -> crate::document::view::ViewMode {
        use crate::document::view::ViewMode;
        match self
            .review
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("final") => ViewMode::Final,
            Some("original") => ViewMode::Original,
            _ => ViewMode::Markup,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeymapConfig {
    /// Preset name: "default", "vim", "less"
    #[serde(default = "default_preset")]
    pub preset: String,

    /// Custom key overrides: key string -> action string
    #[serde(default)]
    pub custom: HashMap<String, String>,
}

fn default_preset() -> String {
    "vim".to_string()
}

impl Default for KeymapConfig {
    fn default() -> Self {
        Self {
            preset: default_preset(),
            custom: HashMap::new(),
        }
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = Self::config_file_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        let contents = std::fs::read_to_string(&path)
            .with_context(|| format!("Failed to read config file: {}", path.display()))?;
        toml::from_str(&contents)
            .with_context(|| format!("Failed to parse config file: {}", path.display()))
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_file_path()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let contents = toml::to_string_pretty(self)?;
        std::fs::write(&path, contents)?;
        Ok(())
    }

    pub fn config_file_path() -> Result<PathBuf> {
        let dir = dirs::config_dir().context("Failed to determine config directory")?;
        Ok(app_dir(&dir).join("config.toml"))
    }

    /// Build a Keymap from this config (preset + custom overrides).
    pub fn preset(&self) -> KeymapPreset {
        match self.keymap.preset.as_str() {
            "default" => KeymapPreset::Default,
            "less" => KeymapPreset::Less,
            _ => KeymapPreset::Vim,
        }
    }

    pub fn build_keymap(&self) -> Keymap {
        let mut km = Keymap::from_preset(self.preset());
        for (key, action) in self.custom_bindings() {
            km.bind(key, action);
        }
        km
    }

    /// Only the `[keymap.custom]` overrides (invalid entries are reported and skipped).
    pub fn custom_bindings(&self) -> HashMap<KeyBinding, Action> {
        let mut out = HashMap::new();
        for (key_str, action_str) in &self.keymap.custom {
            match (KeyBinding::parse_key(key_str), action_str.parse::<Action>()) {
                (Ok(key), Ok(action)) => {
                    out.insert(key, action);
                }
                (Err(e), _) => eprintln!("wodu config: invalid key {:?}: {e}", key_str),
                (_, Err(e)) => eprintln!("wodu config: invalid action {:?}: {e}", action_str),
            }
        }
        out
    }

    /// Get a dot-path config value as a string (e.g. "keymap.preset").
    pub fn get_value(&self, key: &str) -> Option<String> {
        match key {
            "keymap.preset" => Some(self.keymap.preset.clone()),
            _ => None,
        }
    }

    /// Set a dot-path config value (e.g. "keymap.preset" = "vim").
    pub fn set_value(&mut self, key: &str, value: &str) -> Result<()> {
        match key {
            "keymap.preset" => {
                match value {
                    "default" | "vim" | "less" => self.keymap.preset = value.to_string(),
                    other => {
                        anyhow::bail!("Unknown keymap preset: {other}. Valid: default, vim, less")
                    }
                }
                Ok(())
            }
            other => anyhow::bail!("Unknown config key: {other}"),
        }
    }
}

#[cfg(test)]
mod tests {

    /// An empty settings folder to try a move in.
    fn scratch(name: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!("wodu-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    #[test]
    fn settings_move_from_the_old_name_once() {
        for old in ["mauna", "doxx"] {
            let base = scratch(&format!("from-{old}"));
            std::fs::create_dir_all(base.join(old)).unwrap();
            std::fs::write(base.join(old).join("config.toml"), "[display]\n").unwrap();
            let dir = super::app_dir(&base);
            assert_eq!(dir, base.join("wodu"));
            assert!(dir.join("config.toml").exists());
            // Later changes to the old folder are left alone.
            std::fs::write(base.join(old).join("state.json"), "{}").unwrap();
            super::app_dir(&base);
            assert!(!dir.join("state.json").exists());
            std::fs::remove_dir_all(&base).unwrap();
        }
    }

    #[test]
    fn settings_come_from_the_latest_name() {
        let base = scratch("latest");
        for old in ["doxx", "mauna"] {
            std::fs::create_dir_all(base.join(old)).unwrap();
            std::fs::write(base.join(old).join("config.toml"), old).unwrap();
        }
        let dir = super::app_dir(&base);
        let kept = std::fs::read_to_string(dir.join("config.toml")).unwrap();
        assert_eq!(kept, "mauna");
        std::fs::remove_dir_all(&base).unwrap();
    }

    use super::*;
    use crate::keymap::KeyBinding;

    #[test]
    fn reading_options_default_when_absent() {
        let cfg: Config = toml::from_str("[display]\nmax_width = 100\n").unwrap();
        assert_eq!(cfg.display.scrolloff(), 5);
        assert!(cfg.display.smooth_scroll());
        assert!(cfg.display.restore_position());
        assert!(cfg.display.which_key());
        assert_eq!(cfg.display.which_key_delay(), 400);
        assert_eq!(
            cfg.display.review(),
            crate::document::view::ViewMode::Markup
        );
        assert_eq!(cfg.preset(), KeymapPreset::Vim);
    }

    #[test]
    fn reading_options_parse() {
        let cfg: Config = toml::from_str(
            "[display]\nscrolloff = 2\nsmooth_scroll = false\nrestore_position = false\n",
        )
        .unwrap();
        assert_eq!(cfg.display.scrolloff(), 2);
        assert!(!cfg.display.smooth_scroll());
        assert!(!cfg.display.restore_position());
    }

    #[test]
    fn custom_bindings_are_only_the_overrides() {
        let cfg: Config =
            toml::from_str("[keymap]\npreset = \"vim\"\n[keymap.custom]\nx = \"quit\"\n").unwrap();
        let custom = cfg.custom_bindings();
        assert_eq!(custom.len(), 1);
        assert_eq!(custom.get(&KeyBinding::char('x')), Some(&Action::Quit));
    }

    // Reproduces github.com/bgreenwell/doxx/issues/78: a vim-preset user remapped
    // scroll to Colemak-DH-friendly keys via [keymap.custom] and reported the
    // overrides had no effect.
    #[test]
    fn custom_overrides_from_issue_78_apply_on_top_of_preset() {
        let toml_str = r#"
            [keymap]
            preset = "vim"

            [keymap.custom]
            n = "scroll_up"
            m = "scroll_down"
        "#;

        let cfg: Config = toml::from_str(toml_str).expect("valid config.toml");
        let km = cfg.build_keymap();

        assert_eq!(
            km.get_action(&KeyBinding::char('n')),
            Some(Action::ScrollUp),
            "custom binding for 'n' should override the vim preset's default (search_next)"
        );
        assert_eq!(
            km.get_action(&KeyBinding::char('m')),
            Some(Action::ScrollDown),
            "custom binding for 'm' should apply (unbound in the vim preset)"
        );
    }
}

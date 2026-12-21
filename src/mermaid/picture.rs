//! Mermaid diagrams as pictures, for terminals that show them. They are drawn
//! by `merman-cli` where it is installed, and kept for the next time.

use std::borrow::Cow;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use super::tint;
use crate::theme::Background;

/// The longest one may take.
const PATIENCE: Duration = Duration::from_secs(3);
/// Pixels for each unit of the drawing, for sharp letters.
pub const SCALE: u32 = 2;
/// Drawings not made again for so long are thrown away.
const KEPT: Duration = Duration::from_secs(60 * 24 * 60 * 60);

/// What a diagram is drawn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paper {
    /// A sheet of its own.
    White,
    /// The page of a terminal, which shows through.
    Page(Background),
}

/// How a diagram is asked for.
struct Look<'a> {
    source: Cow<'a, str>,
    /// Of the tool's own.
    theme: &'static str,
    appearance: &'static str,
    background: &'static str,
}

impl Paper {
    /// On the page of the terminal, a diagram has calm colours that suit it.
    /// One with a theme of its own, or colours that cannot be made to suit
    /// the page, is as its author made it, on a white sheet.
    fn look(self, source: &str) -> Look<'_> {
        const OWN_THEME: [&str; 4] = ["theme:", "'theme'", "\"theme\"", "themeVariables"];
        let as_made = Look {
            source: source.into(),
            theme: "default",
            appearance: "light",
            background: "white",
        };
        let Paper::Page(page) = self else {
            return as_made;
        };
        if OWN_THEME.iter().any(|t| source.contains(t)) {
            return as_made;
        }
        let Some(source) = tint::softened(source, page) else {
            return as_made;
        };
        Look {
            source: source.into(),
            theme: match page {
                Background::Light => "paper",
                Background::Dark => "studio",
            },
            appearance: page.name(),
            background: "transparent",
        }
    }
}

/// Those that could not be drawn: a document that is read again as it grows
/// does not wait for them again.
static FAILED: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(Default::default);

/// The picture of each of `sources`, where one can be made. Several are
/// drawn at the same time.
pub fn pictures(sources: &[&str], paper: Paper) -> Vec<Option<PathBuf>> {
    let none = || vec![None; sources.len()];
    if sources.is_empty() {
        return none();
    }
    let (Some(tool), Some(dir)) = (tool(), folder()) else {
        return none();
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return none();
    }
    let (next, made) = (AtomicUsize::new(0), Mutex::new(none()));
    let work = || loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        let Some(source) = sources.get(i) else {
            break;
        };
        let file = picture(source, paper, &tool, &dir);
        if let Ok(mut made) = made.lock() {
            made[i] = file;
        }
    };
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|s| {
        for _ in 0..sources.len().min(cores) {
            s.spawn(work);
        }
    });
    made.into_inner().unwrap_or_else(|_| none())
}

fn folder() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("wodu").join("diagrams"))
}

/// `merman-cli`: a terminal opened from the desktop may not have Cargo's
/// folder on its path.
fn tool() -> Option<PathBuf> {
    let name = format!("merman-cli{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let cargo = dirs::home_dir().map(|h| h.join(".cargo").join("bin"));
    std::env::split_paths(&path)
        .chain(cargo)
        .map(|dir| dir.join(&name))
        .find(|file| file.is_file())
}

fn picture(source: &str, paper: Paper, tool: &Path, dir: &Path) -> Option<PathBuf> {
    let look = paper.look(source);
    let mut hasher = DefaultHasher::new();
    // Another version of the tool may draw it better.
    let made = tool.metadata().and_then(|m| m.modified()).ok();
    (&look.source, look.theme, look.appearance, look.background).hash(&mut hasher);
    (SCALE, tool, made).hash(&mut hasher);
    let id = hasher.finish();
    if FAILED.lock().is_ok_and(|f| f.contains(&id)) {
        return None;
    }
    let name = format!("{id:016x}");
    let file = dir.join(format!("{name}.png"));
    if file.is_file() {
        return Some(file);
    }
    forget_old(dir);
    // Moved into place whole: another wodu may look for it.
    let beside = dir.join(format!("{name}.{}.part", std::process::id()));
    let child = Command::new(tool)
        .args(["render", "-", "--format", "png"])
        .args(["--theme", look.theme, "--theme-precedence", "source"])
        .args(["--appearance", look.appearance])
        .args(["--background", look.background])
        .args(["--scale", &SCALE.to_string(), "--output"])
        .arg(&beside)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let drawn = finished(child, &look.source) && std::fs::rename(&beside, &file).is_ok();
    if !drawn {
        let _ = std::fs::remove_file(&beside);
        if let Ok(mut failed) = FAILED.lock() {
            failed.insert(id);
        }
    }
    drawn.then_some(file)
}

/// Give `source` to `child` and wait for it, but not for ever.
fn finished(mut child: Child, source: &str) -> bool {
    let began = Instant::now();
    if let Some(mut stdin) = child.stdin.take() {
        let text = source.to_string();
        std::thread::spawn(move || stdin.write_all(text.as_bytes()));
    }
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if began.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

fn forget_old(dir: &Path) {
    let now = SystemTime::now();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let made = entry.metadata().and_then(|m| m.modified());
        let age = made.ok().and_then(|m| now.duration_since(m).ok());
        if age.is_some_and(|a| a > KEPT) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A folder with a tool that runs `script`, `$8` being the file to write.
    fn with_tool(name: &str, script: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("wodu_mm_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("tool");
        std::fs::write(&tool, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The same for all, as when they are written in one tick of the clock.
        let hour = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        let hour = Duration::from_secs(hour.unwrap().as_secs() / 3600 * 3600);
        let file = std::fs::File::options().append(true).open(&tool).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + hour).unwrap();
        (dir, tool)
    }

    #[test]
    fn a_picture_is_made_once_or_not_at_all() {
        let script = r#"for last; do :; done; cat > "$last"; echo x >> "$(dirname "$0")/runs""#;
        let (dir, tool) = with_tool("once", script);
        let file = picture("graph TD", Paper::White, &tool, &dir).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "graph TD");
        assert_eq!(
            picture("graph TD", Paper::White, &tool, &dir),
            Some(file.clone())
        );
        assert_ne!(picture("graph LR", Paper::White, &tool, &dir), Some(file));
        let runs = std::fs::read_to_string(dir.join("runs")).unwrap();
        assert_eq!(runs.lines().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();

        // What a tool cannot draw leaves nothing. (In the same test: a script
        // cannot be run on Linux while another thread starts a program.)
        let (dir, tool) = with_tool("fails", r#"for last; do :; done; echo x > "$last"; exit 1"#);
        assert_eq!(picture("graph TD", Paper::White, &tool, &dir), None);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(
            picture("graph TD", Paper::White, &dir.join("none"), &dir),
            None
        );
        std::fs::remove_dir_all(dir).unwrap();

        // That is remembered of that tool only.
        let (dir, tool) = with_tool("again", script);
        assert!(picture("graph TD", Paper::White, &tool, &dir).is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_diagram_suits_the_page_or_has_a_sheet() {
        let dark = Paper::Page(Background::Dark);
        assert_eq!(dark.look("graph TD").appearance, "dark");
        assert_ne!(dark.look("style A fill:#fff").source, "style A fill:#fff");
        for own in ["style A fill:pink", "%%{init: {'theme': 'forest'}}%%"] {
            let look = dark.look(own);
            assert_eq!((look.background, &*look.source), ("white", own));
        }
        let white = Paper::White.look("style A fill:#f9f");
        assert_eq!(white.source, "style A fill:#f9f");
    }
}

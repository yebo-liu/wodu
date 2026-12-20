//! Reading folders for files wodu can open, on threads of its own.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::SystemTime;

use ignore::{WalkBuilder, WalkState};

use crate::document::formats::is_readable;

/// Folders that hold no documents of the reader's own.
const SKIPPED: &[&str] = &["node_modules", "target"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    /// Shown in place of the file's own name and folder.
    pub shown_as: Option<(String, String)>,
}

/// Folders being read. Dropping it stops the reading.
pub struct Scan {
    receive: Receiver<Found>,
    stop: Arc<AtomicBool>,
    done: bool,
    /// Files given out already: one folder may be inside another.
    seen: HashSet<PathBuf>,
}

/// Read `roots` and every folder below them. Hidden folders, links to
/// folders, Word's lock files, the names in `skip` and what `.ignore` files
/// list are passed over. `.gitignore` is not followed: repositories often
/// leave Word files out of git.
pub fn start(roots: Vec<PathBuf>, skip: Vec<String>) -> Scan {
    let (send, receive) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    std::thread::spawn(move || {
        let Some((first, others)) = roots.split_first() else {
            return;
        };
        let mut walk = WalkBuilder::new(first);
        for root in others {
            walk.add(root);
        }
        walk.standard_filters(false)
            .hidden(true)
            .ignore(true)
            .parents(false)
            .follow_links(false)
            .filter_entry(move |e| {
                let name = e.file_name().to_string_lossy();
                // A folder asked for by name is read whatever it is called.
                e.depth() == 0
                    || !(SKIPPED.contains(&name.as_ref()) || skip.iter().any(|s| *s == name))
            });
        walk.build_parallel().run(|| {
            let send = send.clone();
            let stopped = stopped.clone();
            Box::new(move |entry| {
                if stopped.load(Ordering::Relaxed) {
                    return WalkState::Quit;
                }
                // A folder that cannot be read is passed over.
                let Ok(entry) = entry else {
                    return WalkState::Continue;
                };
                let file = entry.file_type().is_some_and(|t| !t.is_dir());
                if file && is_readable(entry.path()) && !leads_to_folder(entry.path()) {
                    let found = Found {
                        modified: entry.metadata().ok().and_then(|m| m.modified().ok()),
                        path: entry.into_path(),
                        shown_as: None,
                    };
                    if send.send(found).is_err() {
                        return WalkState::Quit;
                    }
                }
                WalkState::Continue
            })
        });
    });
    Scan::of(receive, stop)
}

/// A link named like a document that leads to a folder.
fn leads_to_folder(path: &Path) -> bool {
    path.is_symlink() && path.is_dir()
}

impl Scan {
    /// What `receive` gives out, until all its senders are gone. Whoever
    /// sends stops when `stop` is set.
    pub fn of(receive: Receiver<Found>, stop: Arc<AtomicBool>) -> Self {
        Scan {
            receive,
            stop,
            done: false,
            seen: HashSet::new(),
        }
    }

    /// The files found since the last call.
    pub fn poll(&mut self) -> Vec<Found> {
        let mut found = Vec::new();
        loop {
            match self.receive.try_recv() {
                Ok(f) => {
                    if self.seen.insert(f.path.clone()) {
                        found.push(f);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.done = true;
                    break;
                }
            }
        }
        found
    }

    /// Every folder was read, and every file given out.
    pub fn done(&self) -> bool {
        self.done
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("wodu_{name}_{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }

        fn file(&self, name: &str, text: &str) {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn found(&self, roots: &[&str], skip: &[&str]) -> Vec<String> {
            let roots = roots.iter().map(|r| self.0.join(r)).collect();
            let mut scan = start(roots, skip.iter().map(|s| s.to_string()).collect());
            let mut names = Vec::new();
            while !scan.done() {
                for f in scan.poll() {
                    assert!(f.modified.is_some());
                    let name = f.path.strip_prefix(&self.0).unwrap();
                    names.push(name.to_string_lossy().replace('\\', "/"));
                }
                std::thread::yield_now();
            }
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_documents_and_passes_over_the_rest() {
        let dir = Folder::new("scan");
        for name in [
            "a.docx",
            "sub/deep/板块 重建.DOC",
            "in-git/ignored.docx",
            ".hidden/x.docx",
            "node_modules/x.docx",
            "target/x.docx",
            "~$a.docx",
            "paper.pdf",
            "old/x.docx",
            "private/x.docx",
        ] {
            dir.file(name, "");
        }
        dir.file("in-git/.gitignore", "*.docx");
        fs::create_dir_all(dir.0.join("in-git/.git")).unwrap();
        dir.file(".ignore", "private/");
        assert_eq!(
            dir.found(&[""], &["old"]),
            ["a.docx", "in-git/ignored.docx", "sub/deep/板块 重建.DOC"]
        );
        // One root inside another lists a file once; a missing one is passed over.
        assert_eq!(
            dir.found(&["sub", "sub/deep", "nowhere"], &[]),
            ["sub/deep/板块 重建.DOC"]
        );
        assert!(dir.found(&[], &[]).is_empty());
        assert_eq!(dir.found(&["target"], &[]), ["target/x.docx"]);
    }

    #[cfg(unix)]
    #[test]
    fn links_to_folders_are_not_entered() {
        let dir = Folder::new("scan_links");
        dir.file("a/x.docx", "");
        std::os::unix::fs::symlink(&dir.0, dir.0.join("a/round")).unwrap();
        std::os::unix::fs::symlink(&dir.0, dir.0.join("a/folder.docx")).unwrap();
        std::os::unix::fs::symlink(dir.0.join("a/x.docx"), dir.0.join("y.docx")).unwrap();
        assert_eq!(dir.found(&[""], &[]), ["a/x.docx", "y.docx"]);
    }
}

//! The files wodu can open, by extension. The loader and the file finder
//! both ask here, so a new format shows up in the finder by itself.

use std::path::Path;

/// Extensions of readable files, lower case.
pub const EXTENSIONS: &[&str] = &[
    "docx", "doc", "docm", "dotx", "dotm", "md", "markdown", "txt",
];

/// Extensions of Markdown files, lower case.
const MARKDOWN: &[&str] = &["md", "markdown"];

/// Whether `path` is read as Markdown.
pub fn is_markdown(path: &Path) -> bool {
    has_extension(path, MARKDOWN)
}

/// Whether `path` is plain text. Folders hold many such files that nobody
/// reads (data, logs), so lists of files show them only when asked.
pub fn is_plain(path: &Path) -> bool {
    has_extension(path, &["txt"])
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Whether wodu opens files named like `path`. Word's lock files
/// (`~$paper.docx`) are not documents.
pub fn is_readable(path: &Path) -> bool {
    if path
        .file_name()
        .is_none_or(|n| n.to_string_lossy().starts_with("~$"))
    {
        return false;
    }
    has_extension(path, EXTENSIONS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_by_extension_whatever_the_case() {
        for name in [
            "a.docx",
            "A.DOCX",
            "x/板块 1.doc",
            "t.dotm",
            "n.md",
            "N.Markdown",
            "README.TXT",
        ] {
            assert!(is_readable(Path::new(name)), "{name}");
        }
        for name in ["~$a.docx", "a.pdf", "docx", ".docx", "a.docx.bak", ""] {
            assert!(!is_readable(Path::new(name)), "{name}");
        }
    }
}

//! Where the text of a note has a tag or a link to another note, found
//! without reading it whole as Markdown: thousands are looked through.

use std::path::Path;

use once_cell::sync::Lazy;
use regex::{Regex, RegexBuilder};

use super::links::{decode, fold, Vault};

/// `[[name#place|words]]`, the name alone.
static WIKILINK: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[\[([^\[\]|#\n]+)").unwrap());
/// A tag in the properties, where it needs no `#`.
static BARE_TAG: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[\p{L}\d_/-]*[\p{L}_][\p{L}\d_/-]*").unwrap());

/// The places in `text`, the note at `from`, that link to the file `to`.
pub fn links_to(text: &str, from: &Path, to: &Path) -> Vec<usize> {
    let (Some(name), Some(stem)) = (to.file_name(), to.file_stem()) else {
        return Vec::new();
    };
    let (name, stem) = (fold(&name.to_string_lossy()), fold(&stem.to_string_lossy()));
    let named = |target: &str| {
        let last = fold(target.trim().rsplit(['/', '\\']).next().unwrap_or(target));
        last == name || last == stem
    };
    let wiki = WIKILINK.captures_iter(text).filter_map(|c| {
        let target = c.get(1)?;
        named(target.as_str()).then_some((c.get(0)?.start(), target.as_str(), true))
    });
    let inside = text.match_indices("](").map(|(at, _)| at + 2);
    let defined = text.match_indices("]:").filter_map(|(at, _)| {
        let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
        let words = text[line..at].trim_start_matches(' ');
        let starts = at - line - words.len() <= 3 && words.starts_with('[');
        (starts && !words.contains(']')).then_some(at + 2)
    });
    let plain = inside.chain(defined).filter_map(|at| {
        let target = target(&text[at..])?;
        let path = target.split('#').next().unwrap_or_default();
        named(&decode(path)).then_some((at, target, false))
    });
    let mut found: Vec<(usize, &str, bool)> = wiki.chain(plain).collect();
    if found.is_empty() {
        return Vec::new();
    }
    let code = code_in(text);
    found.retain(|(at, ..)| !within(&code, *at));
    // Notes in other folders may have the same name.
    let vault = Vault::of(from);
    // Windows writes a path with either slash.
    let slashes = |path: &str| match cfg!(windows) {
        true => path.replace('/', "\\"),
        false => path.to_string(),
    };
    let to = fold(&slashes(&to.to_string_lossy()));
    let leads = |link: String| {
        let link = fold(&slashes(&link));
        link.strip_prefix(&to)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('#'))
    };
    found.retain(|&(_, target, wiki)| {
        leads(match wiki {
            true => vault.wikilink(target),
            false => vault.link(target),
        })
    });
    let mut places: Vec<usize> = found.into_iter().map(|(at, ..)| at).collect();
    places.sort_unstable();
    places.dedup();
    places
}

/// The target at the start of `text`, `a.md)` or `<a b.md>)`. Read by hand:
/// a picture written in the text is one of millions of letters, too slow for
/// a regular expression.
fn target(text: &str) -> Option<&str> {
    const LONGEST: usize = 4096;
    let text = text.trim_start();
    let (text, end): (_, fn(char) -> bool) = match text.strip_prefix('<') {
        Some(text) => (text, |c| matches!(c, '<' | '>' | '\n')),
        None => (text, |c| c.is_whitespace() || "()<>".contains(c)),
    };
    let mut letters = text.char_indices().take(LONGEST);
    let end = letters.find(|&(_, c)| end(c)).map(|(i, _)| i);
    let whole = end.or((text.len() < LONGEST).then_some(text.len()))?;
    Some(&text[..whole]).filter(|target| !target.is_empty())
}

/// Finds one tag, and those below it: `#rock/granite` for `rock`.
pub struct Tagged {
    tag: String,
    inline: Regex,
}

impl Tagged {
    pub fn new(tag: &str) -> Option<Self> {
        let tag = tag.trim_start_matches('#').trim_end_matches('/');
        let pattern = format!(
            r"(?:^|[\s(,;])(#{}(?:/[\p{{L}}\d_/-]*)?)(?:$|[^\p{{L}}\d_/-])",
            regex::escape(tag)
        );
        let inline = RegexBuilder::new(&pattern)
            .case_insensitive(true)
            .multi_line(true)
            .build()
            .ok()?;
        Some(Tagged {
            tag: fold(tag),
            inline,
        })
    }

    /// The places in `text` that have the tag.
    pub fn places(&self, text: &str) -> Vec<usize> {
        let mut places = Vec::new();
        let (from, to) = properties(text).unwrap_or((0, 0));
        for (start, end) in tags_in_properties(&text[from..to]) {
            let tag = fold(&text[from + start..from + end]);
            let below = tag.strip_prefix(&self.tag);
            if below.is_some_and(|rest| rest.is_empty() || rest.starts_with('/')) {
                places.push(from + start);
            }
        }
        let inline = self.inline.captures_iter(&text[to..]);
        let inline: Vec<usize> = inline
            .filter_map(|c| c.get(1))
            .map(|m| to + m.start())
            // `[words](#place)` is a link.
            .filter(|&at| !text[..at].ends_with("]("))
            .collect();
        if !inline.is_empty() {
            let code = code_in(text);
            places.extend(inline.into_iter().filter(|&at| !within(&code, at)));
        }
        places
    }
}

/// Where the properties at the top of a note are, without their fences.
fn properties(text: &str) -> Option<(usize, usize)> {
    let start = text.len() - text.trim_start_matches('\u{feff}').len();
    let first = text[start..].split_inclusive('\n').next()?;
    if first.trim_end() != "---" {
        return None;
    }
    let from = start + first.len();
    let mut at = from;
    for line in text[from..].split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((from, at));
        }
        at += line.len();
    }
    None
}

/// Where the tags are in the properties `yaml`: `tags: [a, b]`, `tags: a, b`
/// or a list below `tags:`.
pub fn tags_in_properties(yaml: &str) -> Vec<(usize, usize)> {
    let mut tags = Vec::new();
    let mut listed = false;
    let mut at = 0;
    for line in yaml.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let value = match line.split_once(':') {
            Some((key, _)) if !line.starts_with([' ', '\t', '-']) => {
                listed = ["tags", "tag"].contains(&key.trim().to_lowercase().as_str());
                key.len() + 1
            }
            _ => 0,
        };
        if listed {
            let found = BARE_TAG.find_iter(&line[value..]);
            tags.extend(found.map(|m| (start + value + m.start(), start + value + m.end())));
        }
    }
    tags
}

/// Where the code is in `text`: between fences, and between backticks in a
/// line. Links and tags in it are none.
fn code_in(text: &str) -> Vec<(usize, usize)> {
    let mut code = Vec::new();
    let mut fence: Option<(&str, usize)> = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let bare = line.trim_start_matches([' ', '\t', '>']).trim_end();
        if let Some((mark, from)) = fence {
            if bare.starts_with(mark) && bare.trim_start_matches(&mark[..1]).is_empty() {
                code.push((from, at));
                fence = None;
            }
            continue;
        }
        if let Some(mark) = ["```", "~~~"].into_iter().find(|m| bare.starts_with(m)) {
            // ```like this``` is code in a line.
            if !bare.trim_start_matches(&mark[..1]).contains('`') {
                fence = Some((mark, start));
                continue;
            }
        }
        let mut from = 0;
        while let Some(open) = line[from..].find('`').map(|i| from + i) {
            let ticks = line[open..].len() - line[open..].trim_start_matches('`').len();
            let after = open + ticks;
            let Some(close) = closing(&line[after..], ticks) else {
                from = after;
                continue;
            };
            from = after + close + ticks;
            code.push((start + open, start + from));
        }
    }
    if let Some((_, from)) = fence {
        code.push((from, text.len()));
    }
    code
}

/// Where a run of just `ticks` backticks starts in `line`.
fn closing(line: &str, ticks: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(start) = line[at..].find('`').map(|i| at + i) {
        let run = line[start..].len() - line[start..].trim_start_matches('`').len();
        if run == ticks {
            return Some(start);
        }
        at = start + run;
    }
    None
}

fn within(ranges: &[(usize, usize)], at: usize) -> bool {
    ranges.iter().any(|&(from, to)| (from..to).contains(&at))
}

#[cfg(test)]
mod tests {
    use super::super::links::tests::Folder;
    use super::*;

    fn lines(text: &str, places: Vec<usize>) -> Vec<usize> {
        let line = |at: usize| text[..at].matches('\n').count() + 1;
        places.into_iter().map(line).collect()
    }

    #[test]
    fn links_in_all_their_forms() {
        let dir = Folder::new(
            "mentions",
            &[
                ".obsidian/app.json",
                "Dune field.md",
                "a/from.md",
                "b/Dune field.md",
                "b/near.md",
            ],
        );
        let (to, from) = (dir.0.join("Dune field.md"), dir.0.join("a/from.md"));
        let text = "[[Dune field]]\n[[dune FIELD#Part|words]]\n![[Dune field.md]]\n\
             [x](../Dune%20field.md#part)\n[y](<../Dune field.md>)\n[z]: ../Dune%20field.md\n\
             [[Dune]] and [[b/Dune field]]\n`[[Dune field]]`\n```\n[[Dune field]]\n```\n\
             ``a ` [[Dune field]]``\nsee [[Other]], [[Dune field]]";
        let found = lines(text, links_to(text, &from, &to));
        assert_eq!(found, [1, 2, 3, 4, 5, 6, 13]);
        // The nearest of two is meant.
        let near = dir.0.join("b/near.md");
        assert!(links_to("[n](Dune%20field.md)", &near, &to).is_empty());
        let other = dir.0.join("b/Dune field.md");
        assert_eq!(links_to("[n](Dune%20field.md)", &near, &other).len(), 1);
    }

    #[test]
    fn tags_in_the_text_and_the_properties() {
        let find = |tag: &str, text: &str| lines(text, Tagged::new(tag).unwrap().places(text));
        let text = "---\ntitle: rock: a\ntags:\n  - Rock/granite\n  - rocks\ndate: rock\n---\n\
             #rock and #ROCK/basalt.\n#rocks\n[x](#rock)\n`#rock`\n(#rock), b\n#rock-a\n";
        assert_eq!(find("rock", text), [4, 8, 8, 12]);
        assert_eq!(find("#rock/granite", text), [4]);
        assert_eq!(find("a", "---\ntags: [b, \"a\"]\n---\n"), [2]);
        assert_eq!(find("a", "---\nTags: b a\n---\n"), [2]);
        assert_eq!(find("板块", "说 #板块 和 #板块/重建"), [1, 1]);
        assert!(find("a", "---\ntags: a\nnever closed").is_empty());
        assert!(find("a.b", "#axb").is_empty());
    }
}

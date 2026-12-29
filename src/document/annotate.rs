//! A copy of a Word document with the reader's highlights and notes in it,
//! as comments Word shows.
//!
//! Nothing of the document is rewritten. The copy is the package as it is,
//! with marks put between the runs of its main part (a run is cut in two
//! where a highlight starts or ends inside it) and the comments added to its
//! comments part. Before the copy is given out, it is checked that no
//! character of the document's text changed and that the copy reads back
//! with every comment.
//!
//! A highlight is looked for in the XML by its words and the text around
//! them, as it is in a document that changed, because the reader shows text
//! that does not stand so in the XML: the numbers of notes, equations,
//! symbols. Blanks do not count, and of a long highlight only both ends have
//! to stand, about as far apart as they were. Where only one end stands, the
//! mark is on as much as goes on from it.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Write};
use std::ops::Range;

use anyhow::{bail, Context, Result};
use quick_xml::events::Event;
use quick_xml::Reader;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use super::parsing::prep::{
    self, attr, find_tag, is_contents_table, main_part, read_entry, relationship_targets, tag_end,
    tag_name,
};
use super::view::ViewMode;
use crate::highlights::{Highlight, AROUND, SHORT};

/// Stands for a character of the XML that the reader shows as another: a
/// symbol of a symbol font. It is any character.
const ANY: char = '\u{FFFC}';
/// A long highlight is known by this many characters at each end.
const ENDS: usize = 16;
/// What it counts for, in characters around, that a block starts or ends
/// where the highlight says it does.
const EDGE: usize = 16;
/// The most of a passage that is quoted in a comment at the top.
const QUOTED: usize = 200;

const NAMESPACE: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";
const STRICT_RELATIONSHIP: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/comments";
const CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";
const DECLARATION: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;

/// The copy [`annotate`] makes.
#[derive(Debug)]
pub struct Annotated {
    pub package: Vec<u8>,
    /// Comments written, one for each highlight.
    pub comments: usize,
    /// How many of them stand at the top, because their text was not found.
    pub loose: usize,
}

/// A run of text in a paragraph of the document itself (not of a text box).
#[derive(Debug)]
struct Run {
    start: usize,
    /// Just after its start tag.
    open_end: usize,
    end: usize,
    /// Its `w:rPr`.
    props: Option<Range<usize>>,
    /// Where what it holds besides the `w:rPr` starts and ends.
    first: usize,
    last: usize,
    /// Just after the child of the paragraph it is in, or is.
    top_end: usize,
}

/// A character the reader shows.
#[derive(Debug)]
struct Ch {
    c: char,
    run: usize,
    /// Its bytes: a character or an entity.
    at: Range<usize>,
    /// The child of the run it is in.
    child: Range<usize>,
    /// The name of that child, and where its text starts and ends; None for
    /// a child that is one character.
    text: Option<(&'static str, Range<usize>)>,
    deleted: bool,
    inserted: bool,
    para: usize,
}

#[derive(Debug, Default)]
struct Scanned {
    runs: Vec<Run>,
    chars: Vec<Ch>,
    /// The highest number a comment has in the text.
    highest: Option<usize>,
}

/// A character of the text as one view of the changes reads it, without
/// blanks.
#[derive(Debug, Clone, Copy)]
struct At {
    c: char,
    ch: usize,
    para: usize,
}

/// `package` with `marks` as comments by `author`. `mode` is the view of the
/// tracked changes the marks' words were read in.
pub fn annotate(
    package: &[u8],
    marks: &[Highlight],
    author: &str,
    mode: ViewMode,
) -> Result<Annotated> {
    let mut archive = ZipArchive::new(Cursor::new(package)).context("it is not a .docx")?;
    let part = main_part(&mut archive)?;
    let document = read_entry(&mut archive, &part)?.with_context(|| format!("it has no {part}"))?;
    let xml = std::str::from_utf8(&document).context("its text is not UTF-8")?;
    let (dir, file) = match part.rsplit_once('/') {
        Some((dir, file)) => (format!("{dir}/"), file),
        None => (String::new(), part.as_str()),
    };
    let rels_path = format!("{dir}_rels/{file}.rels");
    let entry = |archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str| -> Result<Option<String>> {
        let bytes = read_entry(archive, name)?;
        Ok(bytes.map(|b| String::from_utf8_lossy(&b).into_owned()))
    };
    let rels = entry(&mut archive, &rels_path)?;
    let linked = rels.as_deref().and_then(|rels| {
        relationship_targets(rels, "/comments", &dir)
            .into_iter()
            .next()
    });
    let comments_path = linked
        .clone()
        .unwrap_or_else(|| format!("{dir}comments.xml"));
    let comments = entry(&mut archive, &comments_path)?;

    let scanned = scan(xml)?;
    let in_part = comments
        .as_deref()
        .and_then(|c| highest_id(c, &["w:comment"]));
    let first = scanned.highest.max(in_part).map_or(0, |id| id + 1);

    let (edits, loose) = place_all(xml, &scanned, marks, mode, first)?;
    let mut written = String::with_capacity(xml.len() + edits.len() * 96);
    let mut from = 0;
    for (at, text) in &edits {
        written.push_str(&xml[from..*at]);
        written.push_str(text);
        from = *at;
    }
    written.push_str(&xml[from..]);
    // Nothing but tags was added, and every character is in its run still.
    let again = scan(&written)?;
    let same = |(a, b): (&Ch, &Ch)| a.c == b.c && a.para == b.para;
    let kept = again.chars.len() == scanned.chars.len()
        && again.chars.iter().zip(&scanned.chars).all(same);
    if !kept || character_data(xml) != character_data(&written) {
        bail!("its text would not stay as it is");
    }
    well_formed(&written)?;

    let root = find_tag(xml, "w:document").and_then(|at| Some(&xml[at..tag_end(xml, at)?]));
    let namespace = root
        .and_then(|tag| attr(tag, "xmlns:w"))
        .unwrap_or(NAMESPACE);
    let initials = initials(author);
    let mut added = String::new();
    for (i, h) in marks.iter().enumerate() {
        let quoted = loose[i].then(|| h.words());
        added.push_str(&comment(first + i, h, author, &initials, quoted.as_deref()));
    }
    let comments_xml = match &comments {
        Some(old) => append_to_root(old, "w:comments", &added)
            .context("its comments are kept in a way that cannot be added to")?,
        None => format!("{DECLARATION}\n<w:comments xmlns:w=\"{namespace}\">{added}</w:comments>"),
    };
    well_formed(&comments_xml)?;

    let mut parts = vec![
        (part.clone(), written),
        (comments_path.clone(), comments_xml),
    ];
    if linked.is_none() {
        let kind = match namespace.contains("purl.oclc.org") {
            true => STRICT_RELATIONSHIP,
            false => RELATIONSHIP,
        };
        let rels = rels.unwrap_or_else(|| {
            format!(
                "{DECLARATION}\n<Relationships \
                 xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"/>"
            )
        });
        let id = free_id(&rels);
        let target = comments_path.strip_prefix(&dir).unwrap_or(&comments_path);
        let link = format!(r#"<Relationship Id="{id}" Type="{kind}" Target="{target}"/>"#);
        let rels = append_to_root(&rels, "Relationships", &link)
            .context("its relationships are kept in a way that cannot be added to")?;
        parts.push((rels_path, rels));
    }
    if comments.is_none() {
        let types =
            entry(&mut archive, "[Content_Types].xml")?.context("it has no [Content_Types].xml")?;
        let name = format!("/{comments_path}");
        if !types
            .to_lowercase()
            .contains(&format!("\"{}\"", name.to_lowercase()))
        {
            let kind = format!(r#"<Override PartName="{name}" ContentType="{CONTENT_TYPE}"/>"#);
            let types = append_to_root(&types, "Types", &kind)
                .context("its content types are kept in a way that cannot be added to")?;
            parts.push(("[Content_Types].xml".to_string(), types));
        }
    }
    let package = rebuild(&mut archive, &parts)?;
    reads_back(&package, first, marks.len())?;
    Ok(Annotated {
        package,
        comments: marks.len(),
        loose: loose.iter().filter(|l| **l).count(),
    })
}

/// The runs and characters of `xml` that a comment can stand on: those of
/// the paragraphs of the text and of its tables. Text boxes cannot hold
/// comments in Word, and Word's own table of contents is not shown.
fn scan(xml: &str) -> Result<Scanned> {
    struct Para {
        /// How deep the `w:p` is.
        depth: usize,
        anchored: bool,
        /// The run that is open: how deep, and which.
        run: Option<(usize, usize)>,
        props: usize,
        /// Runs in the child of the paragraph that is open.
        waiting: Vec<usize>,
        deleted: usize,
        inserted: usize,
        number: usize,
    }
    let malformed = || "its XML is not as it should be";
    let mut out = Scanned::default();
    let mut stack: Vec<&str> = Vec::new();
    let mut paras: Vec<Para> = Vec::new();
    let mut contents = None;
    let mut numbered = 0;
    let mut pos = 0;
    while let Some(lt) = xml[pos..].find('<') {
        let at = pos + lt;
        let rest = &xml[at..];
        if let Some(inside) = rest.strip_prefix("<!--") {
            pos = at + 4 + inside.find("-->").with_context(malformed)? + 3;
            continue;
        }
        if let Some(inside) = rest.strip_prefix("<![CDATA[") {
            pos = at + 9 + inside.find("]]>").with_context(malformed)? + 3;
            continue;
        }
        let end = tag_end(xml, at).with_context(malformed)?;
        pos = end;
        if rest.starts_with("<?") || rest.starts_with("<!") {
            continue;
        }
        let (closing, name) = tag_name(xml, at).with_context(malformed)?;
        if closing {
            if stack.pop() != Some(name) {
                bail!(malformed());
            }
            let depth = stack.len();
            if contents == Some(depth) {
                contents = None;
            }
            let Some(p) = paras.last_mut() else { continue };
            match p.run {
                Some((d, i)) if depth == d => {
                    out.runs[i].end = end;
                    p.run = None;
                }
                Some((d, i)) if depth == d + 1 && name == "w:rPr" => {
                    out.runs[i].props = Some(p.props..end);
                }
                Some((d, i)) if depth == d + 1 => out.runs[i].last = end,
                Some(_) => {}
                None => match name {
                    "w:del" | "w:moveFrom" => p.deleted = p.deleted.saturating_sub(1),
                    "w:ins" | "w:moveTo" => p.inserted = p.inserted.saturating_sub(1),
                    _ => {}
                },
            }
            if depth == p.depth + 1 {
                for i in p.waiting.drain(..) {
                    out.runs[i].top_end = end;
                }
            } else if depth == p.depth {
                paras.pop();
            }
            continue;
        }
        let tag = &xml[at..end];
        let empty = tag.ends_with("/>");
        let depth = stack.len();
        if !empty {
            stack.push(name);
        }
        if matches!(
            name,
            "w:commentRangeStart" | "w:commentRangeEnd" | "w:commentReference"
        ) {
            let id = attr(tag, "w:id").and_then(|id| id.parse().ok());
            out.highest = out.highest.max(id);
        }
        if name == "w:sdt" && !empty && contents.is_none() && is_contents_table(xml, at, name) {
            contents = Some(depth);
        }
        if name == "w:p" {
            if !empty {
                paras.push(Para {
                    depth,
                    anchored: paras.is_empty() && contents.is_none(),
                    run: None,
                    props: 0,
                    waiting: Vec::new(),
                    deleted: 0,
                    inserted: 0,
                    number: numbered,
                });
                numbered += 1;
            }
            continue;
        }
        let Some(p) = paras.last_mut() else { continue };
        let Some((d, i)) = p.run else {
            if empty {
                continue;
            }
            match name {
                "w:r" if p.anchored => {
                    p.run = Some((depth, out.runs.len()));
                    p.waiting.push(out.runs.len());
                    out.runs.push(Run {
                        start: at,
                        open_end: end,
                        end: 0,
                        props: None,
                        first: usize::MAX,
                        last: 0,
                        top_end: 0,
                    });
                }
                "w:del" | "w:moveFrom" => p.deleted += 1,
                "w:ins" | "w:moveTo" => p.inserted += 1,
                _ => {}
            }
            continue;
        };
        if depth != d + 1 {
            continue;
        }
        let run = &mut out.runs[i];
        if name == "w:rPr" {
            p.props = at;
            if empty {
                run.props = Some(at..end);
            }
            continue;
        }
        run.first = run.first.min(at);
        if empty {
            run.last = end;
        }
        let deleted = p.deleted > 0 || name == "w:delText";
        let mut push = |c: char, at: Range<usize>, child: Range<usize>, text| {
            out.chars.push(Ch {
                c,
                run: i,
                at,
                child,
                text,
                deleted,
                inserted: p.inserted > 0,
                para: p.number,
            })
        };
        let text_name = match name {
            "w:t" => "w:t",
            "w:delText" => "w:delText",
            "w:noBreakHyphen" if empty => {
                push('-', at..end, at..end, None);
                continue;
            }
            "w:sym" if empty => {
                push(ANY, at..end, at..end, None);
                continue;
            }
            _ => continue,
        };
        if empty {
            continue;
        }
        // Text holds nothing but characters; one that holds more is passed.
        let text_end = end + xml[end..].find('<').with_context(malformed)?;
        if tag_name(xml, text_end) != Some((true, name)) {
            continue;
        }
        let child = at..tag_end(xml, text_end).with_context(malformed)?;
        for (c, bytes) in letters(xml, end..text_end) {
            push(c, bytes, child.clone(), Some((text_name, end..text_end)));
        }
    }
    if !stack.is_empty() {
        bail!(malformed());
    }
    Ok(out)
}

/// The characters of the text in `range`, each with its bytes: an entity is
/// one character.
fn letters(xml: &str, range: Range<usize>) -> Vec<(char, Range<usize>)> {
    let mut out = Vec::new();
    let mut i = range.start;
    while i < range.end {
        let rest = &xml[i..range.end];
        let named = rest.strip_prefix('&').and_then(|r| {
            let n = r.find(';').filter(|n| *n <= 10)?;
            Some((entity(&r[..n]).unwrap_or(ANY), n + 2))
        });
        let (c, len) = named.unwrap_or_else(|| {
            let c = rest.chars().next().unwrap_or(' ');
            (c, c.len_utf8().max(1))
        });
        out.push((c, i..i + len));
        i += len;
    }
    out
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let code = name.strip_prefix('#')?;
            let number = match code.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => code.parse(),
            };
            char::from_u32(number.ok()?)?
        }
    })
}

/// `c` as it is compared; None for what does not count: blanks, characters
/// that show nothing, and the raised digits the reader numbers notes with.
fn fold(c: char) -> Option<char> {
    let passed = c.is_whitespace()
        || matches!(c, '\u{200B}'..='\u{200D}' | '\u{FEFF}' | '\u{AD}')
        || matches!(c, '⁰' | '¹' | '²' | '³' | '⁴'..='⁹');
    match passed {
        true => None,
        false => c.to_lowercase().next(),
    }
}

fn folded(text: &str) -> Vec<char> {
    text.chars().filter_map(fold).collect()
}

/// The characters one view of the changes reads.
fn stream(chars: &[Ch], mode: ViewMode) -> Vec<At> {
    let read = |c: &Ch| match mode {
        ViewMode::Final => !c.deleted,
        ViewMode::Original => !c.inserted,
        ViewMode::Markup => true,
    };
    let chars = chars.iter().enumerate().filter(|(_, c)| read(c));
    chars
        .filter_map(|(ch, c)| {
            Some(At {
                c: fold(c.c)?,
                ch,
                para: c.para,
            })
        })
        .collect()
}

fn stands(s: &[At], at: usize, text: &[char]) -> bool {
    let Some(here) = s.get(at..at + text.len()) else {
        return false;
    };
    here.iter().zip(text).all(|(a, c)| a.c == *c || a.c == ANY)
}

/// A way to look for a highlight in the characters of one view, from the
/// mark before it on: where it stands, first and last character.
type Placer = fn(&[At], &Highlight, usize) -> Option<(usize, usize)>;

/// Where the words of `h` stand in `s`, first and last character. Of
/// several places it is the one whose text around agrees most; of those
/// alike, the first from `from` on: marks come in the order of the text.
fn place(s: &[At], h: &Highlight, from: usize) -> Option<(usize, usize)> {
    let words: Vec<char> = h
        .text
        .iter()
        .flat_map(|t| t.chars())
        .filter_map(fold)
        .collect();
    let (before, after) = (folded(&h.before), folded(&h.after));
    let len = words.len();
    if len == 0 {
        return None;
    }
    let whole = len <= 2 * ENDS;
    let head = &words[..len.min(ENDS)];
    let tail = &words[len - len.min(ENDS)..];
    // Less of the text around than is kept: the block starts or ends there.
    let from_start = h.before.chars().count() < AROUND;
    let to_end = h.after.chars().count() < AROUND;
    let starts = |at: usize| at == 0 || s[at - 1].para != s[at].para;
    let ends = |at: usize| at + 1 == s.len() || s[at + 1].para != s[at].para;
    let mut best: Option<((usize, Reverse<usize>), usize, usize)> = None;
    for start in 0..s.len() {
        if !stands(s, start, head) {
            continue;
        }
        let due = start + len - 1;
        let end = if whole {
            stands(s, start, &words).then_some(due)
        } else {
            let lowest = (due - len / 2).max(start + 2 * ENDS - 1);
            let highest = (due + len / 2 + ENDS).min(s.len().saturating_sub(1));
            (lowest..=highest)
                .filter(|end| stands(s, end + 1 - ENDS, tail))
                .min_by_key(|end| end.abs_diff(due))
        };
        let Some(end) = end else { continue };
        let same = |pair: &(&At, &char)| pair.0.c == *pair.1 || pair.0.c == ANY;
        let behind = s[..start].iter().rev().zip(before.iter().rev());
        let ahead = s[end + 1..].iter().zip(after.iter());
        let agree =
            behind.clone().take_while(same).count() + ahead.clone().take_while(same).count();
        // A block starts or ends with the highlight where all that stands
        // around it in its paragraph is the text around. The rest of that
        // text may be the reader's own and not in the XML: a heading's number.
        let own = |pair: &(&At, &char), para: usize| same(pair) && pair.0.para == para;
        let own_before = behind.take_while(|p| own(p, s[start].para)).count();
        let own_after = ahead.take_while(|p| own(p, s[end].para)).count();
        let mut edges = 0;
        if from_start && starts(start - own_before) {
            edges += 1;
        }
        if to_end && ends(end + own_after) {
            edges += 1;
        }
        let around = agree + EDGE * edges;
        if len < SHORT && around * 2 < before.len() + after.len() {
            continue;
        }
        let like = (around, Reverse(end.abs_diff(due)));
        let better = match &best {
            None => true,
            Some((b, at, _)) => like > *b || (like == *b && *at < from && start >= from),
        };
        if better {
            best = Some((like, start, end));
        }
    }
    best.map(|(_, start, end)| (start, end))
}

/// Where as much of `h` stands as goes on from its start, or else back from
/// its end. A highlight that runs into what the XML does not hold as the
/// reader shows it, an equation or the number of a heading, is marked as far
/// as its words go.
fn place_part(s: &[At], h: &Highlight, from: usize) -> Option<(usize, usize)> {
    let words: Vec<char> = h.text.iter().flat_map(|t| folded(t)).collect();
    if words.len() < ENDS {
        return None;
    }
    let (before, after) = (folded(&h.before), folded(&h.after));
    let same = |pair: &(&At, &char)| pair.0.c == *pair.1 || pair.0.c == ANY;
    let starts = (0..s.len()).filter(|at| stands(s, *at, &words[..ENDS]));
    let behind = |at: usize| s[..at].iter().rev().zip(before.iter().rev());
    let start = most_alike(
        starts.map(|at| (behind(at).take_while(same).count(), at)),
        from,
    );
    if let Some(start) = start {
        let on = s[start..].iter().zip(&words).take_while(same).count();
        return Some((start, start + on - 1));
    }
    // One past the last character, here.
    let ends = (ENDS..=s.len()).filter(|end| stands(s, end - ENDS, &words[words.len() - ENDS..]));
    let ahead = |end: usize| s[end..].iter().zip(&after);
    let end = most_alike(
        ends.map(|end| (ahead(end).take_while(same).count(), end)),
        from,
    )?;
    let on = s[..end].iter().rev().zip(words.iter().rev());
    Some((end - on.take_while(same).count(), end - 1))
}

/// Of `places`, each with how much of the text around it agrees, the one
/// that agrees most; of those alike, the first from `from` on.
fn most_alike(places: impl Iterator<Item = (usize, usize)>, from: usize) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (agree, at) in places {
        let better = match best {
            None => true,
            Some((most, was)) => agree > most || (agree == most && was < from && at >= from),
        };
        if better {
            best = Some((agree, at));
        }
    }
    best.map(|(_, at)| at)
}

/// What is put where in `xml` to mark `marks`, each a comment numbered from
/// `first` on, and which of them stand at the top because their words were
/// not found.
fn place_all(
    xml: &str,
    scanned: &Scanned,
    marks: &[Highlight],
    mode: ViewMode,
    first: usize,
) -> Result<(BTreeMap<usize, String>, Vec<bool>)> {
    let modes = [mode, ViewMode::Final, ViewMode::Markup, ViewMode::Original];
    let streams: Vec<Vec<At>> = modes.iter().map(|m| stream(&scanned.chars, *m)).collect();
    let top = streams.iter().find_map(|s| s.first()).map(|at| at.ch);
    let top = top.context("it has no text to put a comment on")?;
    let mut cuts = Cuts::default();
    // After the mark before, where it is one of several places alike.
    let mut after = None;
    let mut loose = Vec::new();
    for (i, h) in marks.iter().enumerate() {
        let look = |place: Placer| {
            streams.iter().find_map(|s| {
                let from = s.partition_point(|at| after.is_some_and(|after| at.ch <= after));
                let (start, end) = place(s, h, from)?;
                Some((s[start].ch, s[end].ch))
            })
        };
        let found = look(place).or_else(|| look(place_part));
        loose.push(found.is_none());
        let (start, end) = found.unwrap_or((top, top));
        if found.is_some() {
            after = Some(start);
        }
        cuts.mark(scanned, start, end, first + i);
    }
    Ok((cuts.written(xml, scanned), loose))
}

/// Where a run is cut, and what is put there.
#[derive(Debug, Default)]
struct Cuts {
    at: BTreeMap<usize, Cut>,
    /// Text elements that are cut, by where their start tags end: their
    /// blanks must stay.
    kept: BTreeSet<usize>,
}

#[derive(Debug)]
struct Cut {
    place: Place,
    /// The ends of comments, then the starts.
    ends: String,
    starts: String,
}

#[derive(Debug, Clone, Copy)]
enum Place {
    /// Between runs.
    Outside,
    /// Between two children of a run.
    Between(usize),
    /// In the text of a run's child of this name.
    Within(usize, &'static str),
}

impl Cuts {
    fn cut(&mut self, at: usize, place: Place) -> &mut Cut {
        self.at.entry(at).or_insert(Cut {
            place,
            ends: String::new(),
            starts: String::new(),
        })
    }

    /// Comment `id` on the characters from `start` to `end`.
    fn mark(&mut self, scanned: &Scanned, start: usize, end: usize, id: usize) {
        let (first, last) = (&scanned.chars[start], &scanned.chars[end]);
        let run = &scanned.runs[first.run];
        let (at, place) = match &first.text {
            Some((name, text)) if first.at.start > text.start => {
                self.kept.insert(text.start);
                (first.at.start, Place::Within(first.run, name))
            }
            _ if first.child.start == run.first => (run.start, Place::Outside),
            _ => (first.child.start, Place::Between(first.run)),
        };
        let mark = format!(r#"<w:commentRangeStart w:id="{id}"/>"#);
        self.cut(at, place).starts.push_str(&mark);

        let run = &scanned.runs[last.run];
        let (at, place) = match &last.text {
            Some((name, text)) if last.at.end < text.end => {
                self.kept.insert(text.start);
                (last.at.end, Place::Within(last.run, name))
            }
            _ if last.child.end == run.last => (run.end, Place::Outside),
            _ => (last.child.end, Place::Between(last.run)),
        };
        let mark = format!(r#"<w:commentRangeEnd w:id="{id}"/>"#);
        let reference = format!(r#"<w:r><w:commentReference w:id="{id}"/></w:r>"#);
        self.cut(at, place).ends.push_str(&mark);
        // The mark Word hangs the comment on is a run of its own, kept out
        // of links and tracked changes.
        match run.top_end == run.end {
            true => self.cut(at, place).ends.push_str(&reference),
            false => self
                .cut(run.top_end, Place::Outside)
                .ends
                .push_str(&reference),
        }
    }

    /// What to put where, by the place in `xml`.
    fn written(&self, xml: &str, scanned: &Scanned) -> BTreeMap<usize, String> {
        let mut out = BTreeMap::new();
        for end in &self.kept {
            let start = xml[..*end].rfind('<').unwrap_or(0);
            if attr(&xml[start..*end], "xml:space").is_none() {
                out.insert(end - 1, " xml:space=\"preserve\"".to_string());
            }
        }
        for (at, cut) in &self.at {
            let marks = format!("{}{}", cut.ends, cut.starts);
            let again = |run: usize| {
                let run = &scanned.runs[run];
                let props = run.props.clone().map_or("", |p| &xml[p]);
                format!("{}{props}", &xml[run.start..run.open_end])
            };
            let text = match cut.place {
                Place::Outside => marks,
                Place::Between(run) => format!("</w:r>{marks}{}", again(run)),
                Place::Within(run, name) => format!(
                    "</{name}></w:r>{marks}{}<{name} xml:space=\"preserve\">",
                    again(run)
                ),
            };
            out.insert(*at, text);
        }
        out
    }
}

/// The highest `w:id` of the elements called one of `names`.
fn highest_id(xml: &str, names: &[&str]) -> Option<usize> {
    let mut highest = None;
    let mut pos = 0;
    while let Some(lt) = xml[pos..].find('<') {
        let at = pos + lt;
        pos = at + 1;
        let Some((false, name)) = tag_name(xml, at) else {
            continue;
        };
        if !names.contains(&name) {
            continue;
        }
        let Some(end) = tag_end(xml, at) else { break };
        let id = attr(&xml[at..end], "w:id").and_then(|id| id.parse().ok());
        highest = highest.max(id);
        pos = end;
    }
    highest
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // XML has no other control characters.
            c if c < ' ' && c != '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// The first letters of a name: "Ada Lovelace" is AL.
fn initials(name: &str) -> String {
    let letters = name.split_whitespace().filter_map(|w| w.chars().next());
    letters.flat_map(char::to_uppercase).take(4).collect()
}

/// A comment as it stands in the comments part: the note, a paragraph to a
/// line; under the words `quoted` when it could not be put on them.
fn comment(id: usize, h: &Highlight, author: &str, initials: &str, quoted: Option<&str>) -> String {
    let mut lines = Vec::new();
    if let Some(words) = quoted {
        let cut: String = words.chars().take(QUOTED).collect();
        let more = if cut.len() < words.len() { "…" } else { "" };
        lines.push(format!("“{cut}{more}”"));
    }
    match h.note.trim() {
        "" => lines.push("Highlighted".to_string()),
        note => lines.extend(note.lines().map(|l| l.trim_end().to_string())),
    }
    // Word writes the time of day there, with a Z it does not mean.
    let made = &h.made;
    let timed = made.len() == 19 && made.is_ascii() && made.as_bytes()[10] == b'T';
    let date = match timed {
        true => format!(r#" w:date="{made}Z""#),
        false => String::new(),
    };
    let mut out = format!(
        r#"<w:comment w:id="{id}" w:author="{}"{date} w:initials="{}">"#,
        escaped(author),
        escaped(initials)
    );
    for line in lines {
        match line.is_empty() {
            true => out.push_str("<w:p/>"),
            false => out.push_str(&format!(
                "<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
                escaped(&line)
            )),
        }
    }
    out.push_str("</w:comment>");
    out
}

/// `xml` with `inner` at the end of its root element, which is called `root`.
fn append_to_root(xml: &str, root: &str, inner: &str) -> Option<String> {
    let close = format!("</{root}>");
    if let Some(at) = xml.rfind(&close) {
        return Some(format!("{}{inner}{}", &xml[..at], &xml[at..]));
    }
    let start = find_tag(xml, root)?;
    let end = tag_end(xml, start)?;
    let open = xml[start..end].strip_suffix("/>")?;
    Some(format!(
        "{}{open}>{inner}{close}{}",
        &xml[..start],
        &xml[end..]
    ))
}

/// An id no relationship in `rels` has.
fn free_id(rels: &str) -> String {
    let mut highest = 0;
    let mut pos = 0;
    while let Some(at) = rels[pos..].find("<Relationship ").map(|at| pos + at) {
        let end = tag_end(rels, at).unwrap_or(rels.len());
        let id = attr(&rels[at..end], "Id").and_then(|id| id.strip_prefix("rId")?.parse().ok());
        highest = highest.max(id.unwrap_or(0));
        pos = end;
    }
    let mut next: usize = highest + 1;
    while rels.contains(&format!("\"rId{next}\"")) {
        next += 1;
    }
    format!("rId{next}")
}

/// All of `xml` that is not a tag.
fn character_data(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len() / 4);
    let mut pos = 0;
    while let Some(lt) = xml[pos..].find('<') {
        let at = pos + lt;
        out.push_str(&xml[pos..at]);
        let rest = &xml[at..];
        let end = if rest.starts_with("<!--") {
            rest.find("-->").map(|n| at + n + 3)
        } else if rest.starts_with("<![CDATA[") {
            rest.find("]]>").map(|n| at + n + 3)
        } else {
            tag_end(xml, at)
        };
        match end {
            Some(end) => pos = end,
            None => {
                pos = xml.len();
                break;
            }
        }
    }
    out.push_str(&xml[pos..]);
    out
}

fn well_formed(xml: &str) -> Result<()> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => return Ok(()),
            Ok(_) => {}
            Err(e) => bail!("the copy's XML would not be as it should be ({e})"),
        }
    }
}

/// The package again with `parts` in place of those of their names, or
/// added at its end; every other entry is copied as it is.
fn rebuild(archive: &mut ZipArchive<Cursor<&[u8]>>, parts: &[(String, String)]) -> Result<Vec<u8>> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let mut done = vec![false; parts.len()];
    let put = |writer: &mut ZipWriter<Cursor<Vec<u8>>>, part: usize| -> Result<()> {
        let (name, content) = &parts[part];
        writer.start_file(name.as_str(), SimpleFileOptions::default())?;
        writer.write_all(content.as_bytes())?;
        Ok(())
    };
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        let part = parts
            .iter()
            .position(|(name, _)| entry.name().is_ok_and(|n| n == name.as_str()));
        match part {
            Some(part) => {
                drop(entry);
                if !done[part] {
                    put(&mut writer, part)?;
                    done[part] = true;
                }
            }
            None => writer.raw_copy_file(entry)?,
        }
    }
    for (part, done) in done.iter().enumerate() {
        if !done {
            put(&mut writer, part)?;
        }
    }
    Ok(writer.finish()?.into_inner())
}

/// The copy is read as any document is, and has the comments numbered
/// `first` and on, `count` of them.
fn reads_back(package: &[u8], first: usize, count: usize) -> Result<()> {
    let prepared = prep::prepare(package).unwrap_or_default();
    let docx = docx_rs::read_docx(prepared.package.as_deref().unwrap_or(package))
        .map_err(|e| anyhow::anyhow!("the copy could not be read again ({e})"))?;
    let ours = |c: &&docx_rs::Comment| (first..first + count).contains(&c.id);
    let read = docx.comments.inner().iter().filter(ours).count();
    if read != count {
        bail!("the copy would hold {read} of the {count} comments");
    }
    Ok(())
}

#[cfg(test)]
mod tests;

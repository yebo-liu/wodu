//! One pass over the package before docx-rs reads it.
//!
//! docx-rs drops some of what Word stores: field payloads (`w:fldData`), note
//! references, deleted field instructions and moved text. This pass rewrites
//! `word/document.xml` so that what it would drop arrives as text it keeps,
//! wrapped in private-use marker characters, at the exact place the original
//! element stood. It also reads the footnote and endnote bodies.
//!
//! | Found | Becomes |
//! | --- | --- |
//! | `<w:fldChar w:fldCharType="begin">` holding `<w:fldData>B64</w:fldData>` | the same `fldChar`, empty, then `<w:instrText>⟨Dn⟩</w:instrText>` |
//! | `<w:footnoteReference w:id="N"/>` | `<w:t>⟨FN⟩</w:t>` |
//! | `<w:endnoteReference w:id="N"/>` | `<w:t>⟨EN⟩</w:t>` |
//! | `w:delInstrText` | `w:instrText` |
//! | `w:moveFrom` / `w:moveTo` | `w:del` / `w:ins` |
//! | `<w:noBreakHyphen/>`, `<w:cr/>` | `<w:t>-</w:t>`, `<w:br/>` |
//! | `<w:lastRenderedPageBreak/>` (where Word last started a page) | `<w:t>⟨P0⟩</w:t>` |
//! | `<m:oMath>` (or each one in an `<m:oMathPara>`) | `<w:r><w:t>⟨Qn⟩</w:t></w:r>`, in a `w:del` or `w:ins` when all its text is deleted or inserted |
//! | `<w:sdt>` (a form field, a cover page) | what is in it: docx-rs reads its text in few places |
//! | `<w:sdt>` holding Word's table of contents | nothing: the outline has the headings |
//! | `<w:drawing>` with several text boxes or pictures (a group) | a drawing for each picture, then one with the text of all the boxes: docx-rs keeps one of them |
//! | `<w:pict>` with text boxes | the same without them, then a drawing with their text |
//!
//! `⟨` is [`MARK_OPEN`] and `⟩` is [`MARK_CLOSE`].

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};

use anyhow::{anyhow, Context};
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::{alphabet, Engine};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Opens a marker written by [`prepare`]: U+E000, never present in Word text.
pub const MARK_OPEN: char = '\u{E000}';
/// Closes a marker: U+E001.
pub const MARK_CLOSE: char = '\u{E001}';

/// What a marker stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    /// Index into [`Prepared::field_data`]: the payload of the field whose
    /// begin `fldChar` held it.
    FieldData(usize),
    /// A footnote reference, by Word's note id.
    Footnote(i64),
    /// An endnote reference, by Word's note id.
    Endnote(i64),
    /// Index into [`Prepared::math`]: an equation.
    Math(usize),
    /// A Word page starts here: `w:lastRenderedPageBreak` or a page break.
    Page,
}

/// An equation cut out of document.xml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Math {
    pub latex: String,
    /// The equation's plain text.
    pub fallback: String,
    /// On its own line (in an `m:oMathPara`), not in the text.
    pub display: bool,
}

/// A piece of text as [`split_markers`] cuts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Segment<'a> {
    Text(&'a str),
    Marker(Marker),
}

/// The result of [`prepare`].
#[derive(Debug, Default)]
pub struct Prepared {
    /// The rewritten package, or `None` when the original can be read as is.
    pub package: Option<Vec<u8>>,
    /// Base64-decoded `w:fldData` payloads, in document order.
    pub field_data: Vec<String>,
    /// Footnote id → final text (paragraphs joined with newlines).
    pub footnotes: HashMap<i64, String>,
    /// Endnote id → final text.
    pub endnotes: HashMap<i64, String>,
    /// Equations, in document order.
    pub math: Vec<Math>,
}

const MAIN_DOCUMENT: &str = "word/document.xml";

/// Rewrite `word/document.xml` (see the module docs) and read the note bodies.
pub fn prepare(package: &[u8]) -> anyhow::Result<Prepared> {
    let mut archive = ZipArchive::new(Cursor::new(package)).context("not a zip package")?;
    let document_path = main_part(&mut archive)?;
    let document = read_entry(&mut archive, &document_path)?
        .ok_or_else(|| anyhow!("the package has no {document_path}"))?;

    let mut prepared = Prepared::default();
    // A document that is not UTF-8 is left for docx-rs to read or reject.
    if let Ok(xml) = std::str::from_utf8(&document) {
        let rewritten =
            rewrite_document_xml_with(xml, &mut prepared.field_data, &mut prepared.math);
        if let Some(rewritten) = rewritten {
            prepared.package = Some(rebuild(&mut archive, &document_path, rewritten.as_bytes())?);
        }
    }

    let (dir, file) = match document_path.rsplit_once('/') {
        Some((dir, file)) => (format!("{dir}/"), file),
        None => (String::new(), document_path.as_str()),
    };
    let rels = read_entry(&mut archive, &format!("{dir}_rels/{file}.rels"))?
        .map(|rels| String::from_utf8_lossy(&rels).into_owned())
        .unwrap_or_default();
    for (kind, tag, default) in [
        ("/footnotes", "footnote", "word/footnotes.xml"),
        ("/endnotes", "endnote", "word/endnotes.xml"),
    ] {
        let path = relationship_targets(&rels, kind, &dir)
            .into_iter()
            .next()
            .unwrap_or_else(|| default.to_string());
        if let Some(xml) = read_entry(&mut archive, &path)? {
            let notes = read_notes(&String::from_utf8_lossy(&xml), tag);
            if tag == "footnote" {
                prepared.footnotes = notes;
            } else {
                prepared.endnotes = notes;
            }
        }
    }
    Ok(prepared)
}

/// Where the package keeps the document: wherever its relationship says, as
/// docx-rs finds it; nearly always word/document.xml.
pub(crate) fn main_part(archive: &mut ZipArchive<Cursor<&[u8]>>) -> anyhow::Result<String> {
    Ok(read_entry(archive, "_rels/.rels")?
        .and_then(|rels| {
            relationship_targets(&String::from_utf8_lossy(&rels), "/officeDocument", "")
                .into_iter()
                .next()
        })
        .unwrap_or_else(|| MAIN_DOCUMENT.to_string()))
}

/// An entry's bytes, `None` when the package has no such entry.
pub(crate) fn read_entry(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
) -> anyhow::Result<Option<Vec<u8>>> {
    let mut entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("cannot open {name}")),
    };
    let mut bytes = Vec::with_capacity(entry.size().min(1 << 26) as usize);
    entry
        .read_to_end(&mut bytes)
        .with_context(|| format!("cannot read {name}"))?;
    Ok(Some(bytes))
}

/// The package again, with `name` replaced by `content` (stored, so it costs
/// no compression time) and every other entry copied without recompressing.
fn rebuild(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    content: &[u8],
) -> anyhow::Result<Vec<u8>> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::with_capacity(content.len() + 4096)));
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        if entry.name().is_ok_and(|n| n == name) {
            drop(entry);
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .large_file(content.len() as u64 >= u32::MAX as u64);
            writer.start_file(name, options)?;
            writer.write_all(content)?;
        } else {
            writer.raw_copy_file(entry)?;
        }
    }
    Ok(writer.finish()?.into_inner())
}

/// Targets of the relationships whose type ends with `type_suffix`, as
/// package paths (relative targets resolved against `base_dir`).
pub(crate) fn relationship_targets(rels: &str, type_suffix: &str, base_dir: &str) -> Vec<String> {
    let mut reader = Reader::from_str(rels);
    let mut targets = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == b"Relationship" => {
                let kind = attribute(&e, b"Type").unwrap_or_default();
                let external = attribute(&e, b"TargetMode").is_some_and(|m| m == "External");
                if let (true, false, Some(target)) = (
                    kind.ends_with(type_suffix),
                    external,
                    attribute(&e, b"Target"),
                ) {
                    targets.push(resolve_target(base_dir, &target));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    targets
}

fn resolve_target(base_dir: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(absolute) => absolute.to_string(),
        None => format!("{base_dir}{target}"),
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

fn attribute(e: &BytesStart, key: &[u8]) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == key)
        .map(|a| attribute_value(&a.value))
}

/// An attribute value with entities replaced (left as written when one is
/// unknown).
pub(crate) fn attribute_value(raw: &[u8]) -> String {
    let raw = String::from_utf8_lossy(raw);
    match quick_xml::escape::unescape(&raw) {
        Ok(value) => value.into_owned(),
        Err(_) => raw.into_owned(),
    }
}

/// The document.xml rewrite on its own. Decoded payloads are appended to
/// `field_data`. `None` when nothing needed rewriting.
#[cfg(test)]
pub fn rewrite_document_xml(xml: &str, field_data: &mut Vec<String>) -> Option<String> {
    rewrite_document_xml_with(xml, field_data, &mut Vec::new())
}

/// The rewrite, with equations appended to `math`.
pub fn rewrite_document_xml_with(
    xml: &str,
    field_data: &mut Vec<String>,
    math: &mut Vec<Math>,
) -> Option<String> {
    let mut out: Option<String> = None;
    let mut copied = 0;
    let mut pos = 0;
    while let Some(offset) = xml[pos..].find('<') {
        let start = pos + offset;
        match rewrite_at(xml, start, field_data, math) {
            Some((end, replacement)) => {
                let out = out.get_or_insert_with(|| String::with_capacity(xml.len() + 1024));
                out.push_str(&xml[copied..start]);
                out.push_str(&replacement);
                copied = end;
                pos = end;
            }
            None => pos = start + 1,
        }
    }
    out.map(|mut out| {
        out.push_str(&xml[copied..]);
        out
    })
}

/// The rewrite of the markup starting at `start` (a `<`): the end of what it
/// replaces and the replacement. Only names are rewritten for the revision
/// and `delInstrText` tags; their attributes are copied as they are.
fn rewrite_at(
    xml: &str,
    start: usize,
    field_data: &mut Vec<String>,
    math: &mut Vec<Math>,
) -> Option<(usize, String)> {
    let (closing, name) = tag_name(xml, start)?;
    let name_end = start + 1 + usize::from(closing) + name.len();
    let renamed = match name {
        "w:delInstrText" => Some("w:instrText"),
        "w:moveFrom" => Some("w:del"),
        "w:moveTo" => Some("w:ins"),
        _ => None,
    };
    if let Some(renamed) = renamed {
        let slash = if closing { "/" } else { "" };
        return Some((name_end, format!("<{slash}{renamed}")));
    }
    if matches!(name, "w:sdt" | "w:sdtContent") {
        let end = if !closing && is_contents_table(xml, start, name) {
            element_end(xml, start, name)?
        } else {
            tag_end(xml, start)?
        };
        return Some((end, String::new()));
    }
    if closing {
        return None;
    }
    match name {
        "w:sdtPr" | "w:sdtEndPr" => Some((element_end(xml, start, name)?, String::new())),
        "w:drawing" | "w:pict" => rewrite_shapes(xml, start, name, field_data, math),
        "w:fldChar" => rewrite_field_begin(xml, start, field_data),
        "m:oMathPara" | "m:oMath" => rewrite_math(xml, start, name, math),
        "w:noBreakHyphen" => Some((element_end(xml, start, name)?, "<w:t>-</w:t>".into())),
        "w:cr" => Some((element_end(xml, start, name)?, "<w:br/>".into())),
        "w:lastRenderedPageBreak" => {
            let open_end = tag_end(xml, start)?;
            let tag = &xml[start..open_end];
            let end = if tag.ends_with("/>") {
                open_end
            } else {
                open_end + xml[open_end..].find("</w:lastRenderedPageBreak>")? + 26
            };
            Some((end, format!("<w:t>{}</w:t>", marker_text(Marker::Page))))
        }
        "w:footnoteReference" | "w:endnoteReference" => {
            let open_end = tag_end(xml, start)?;
            let tag = &xml[start..open_end];
            let id = attr(tag, "w:id")?.trim().parse::<i64>().ok()?;
            let end = if tag.ends_with("/>") {
                open_end
            } else {
                let close = format!("</{name}>");
                open_end + xml[open_end..].find(&close)? + close.len()
            };
            let marker = if name == "w:footnoteReference" {
                Marker::Footnote(id)
            } else {
                Marker::Endnote(id)
            };
            Some((end, format!("<w:t>{}</w:t>", marker_text(marker))))
        }
        _ => None,
    }
}

/// Whether the `w:sdt` at `start` holds the table of contents Word makes.
pub(crate) fn is_contents_table(xml: &str, start: usize, name: &str) -> bool {
    if name != "w:sdt" {
        return false;
    }
    // The properties come first in a w:sdt, before its content.
    let rest = &xml[start..];
    let properties = &rest[..rest.find("<w:sdtContent").unwrap_or(rest.len())];
    find_tag(properties, "w:docPartGallery")
        .and_then(|at| attr(&properties[at..], "w:val"))
        .is_some_and(|gallery| gallery == "Table of Contents")
}

/// docx-rs keeps one text box or picture of a `w:drawing`, and no text box of
/// a `w:pict`. Each picture gets a drawing of its own, and the text boxes
/// share one, so that the labels of a figure stay together.
fn rewrite_shapes(
    xml: &str,
    start: usize,
    name: &str,
    field_data: &mut Vec<String>,
    math: &mut Vec<Math>,
) -> Option<(usize, String)> {
    let end = element_end(xml, start, name)?;
    let element = &xml[start..end];
    let boxes = elements(element, "w:txbxContent");
    let mut out = String::new();
    if name == "w:pict" {
        if boxes.is_empty() {
            return None;
        }
        let mut from = 0;
        for text_box in &boxes {
            out.push_str(&element[from..text_box.start]);
            from = text_box.end;
        }
        out.push_str(&element[from..]);
    } else {
        let pictures = elements(element, "pic:pic");
        if boxes.len() + pictures.len() < 2 {
            return None;
        }
        // The names a picture uses may be declared on what is around it.
        let around = &element[..pictures.first().map_or(0, |p| p.start)];
        let mut declared: Vec<&str> = Vec::new();
        for piece in around.split("xmlns:").skip(1) {
            let mut quotes = piece.match_indices('"').map(|(i, _)| i);
            if let (Some(_), Some(close)) = (quotes.next(), quotes.next()) {
                let prefix = |d: &str| d.split('=').next().map(str::to_string);
                let declaration = &piece[..=close];
                declared.retain(|d| prefix(d) != prefix(declaration));
                declared.push(declaration);
            }
        }
        let declared: String = declared.iter().map(|d| format!(" xmlns:{d}")).collect();
        for picture in pictures {
            out.push_str(&format!(
                "<w:drawing{declared}>{}</w:drawing>",
                &element[picture]
            ));
        }
    }
    if !boxes.is_empty() {
        out.push_str("<w:drawing><wps:txbx xmlns:wps=\"");
        out.push_str("http://schemas.microsoft.com/office/word/2010/wordprocessingShape\">");
        out.push_str("<w:txbxContent>");
        for text_box in boxes {
            let content = &element[text_box];
            let inner = &content[tag_end(content, 0)?..];
            let inner = inner.strip_suffix("</w:txbxContent>").unwrap_or("");
            match rewrite_document_xml_with(inner, field_data, math) {
                Some(rewritten) => out.push_str(&rewritten),
                None => out.push_str(inner),
            }
        }
        out.push_str("</w:txbxContent></wps:txbx></w:drawing>");
    }
    Some((end, out))
}

/// The elements called `name` in `xml` that are not in another of that name.
fn elements(xml: &str, name: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(start) = find_tag(&xml[from..], name).map(|at| from + at) {
        let Some(end) = element_end(xml, start, name) else {
            break;
        };
        found.push(start..end);
        from = end;
    }
    found
}

/// The position just after the element called `name` that starts at `start`,
/// which may hold others of that name.
fn element_end(xml: &str, start: usize, name: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut pos = start;
    loop {
        let at = pos + xml[pos..].find('<')?;
        pos = at + 1;
        let Some((closing, found)) = tag_name(xml, at) else {
            continue;
        };
        if found != name {
            continue;
        }
        pos = tag_end(xml, at)?;
        if closing {
            depth = depth.checked_sub(1)?;
        } else if !xml[at..pos].ends_with("/>") {
            depth += 1;
        }
        if depth == 0 {
            return Some(pos);
        }
    }
}

/// An equation, or the equations of an `m:oMathPara`, become marker runs.
/// One whose text is all deleted (or all inserted) keeps that change, unless
/// it already sits in one.
fn rewrite_math(
    xml: &str,
    start: usize,
    name: &str,
    math: &mut Vec<Math>,
) -> Option<(usize, String)> {
    let open_end = tag_end(xml, start)?;
    if xml[start..open_end].ends_with("/>") {
        return Some((open_end, String::new()));
    }
    let close = format!("</{name}>");
    let end = open_end + xml[open_end..].find(&close)? + close.len();
    let display = name == "m:oMathPara";
    let element = &xml[start..end];
    let mut equations = Vec::new();
    if display {
        let mut from = 0;
        while let Some(at) = find_tag(&element[from..], "m:oMath").map(|i| from + i) {
            let stop = element[at..]
                .find("</m:oMath>")
                .map(|i| at + i + "</m:oMath>".len());
            let Some(stop) = stop else { break };
            equations.push(&element[at..stop]);
            from = stop;
        }
    } else {
        equations.push(element);
    }
    let mut out = String::new();
    for eq in equations {
        let (latex, fallback) = super::equation::convert_omml(eq);
        let marker = marker_text(Marker::Math(math.len()));
        math.push(Math {
            latex,
            fallback,
            display,
        });
        let run = format!("<w:r><w:t>{marker}</w:t></w:r>");
        let deleted_run = format!("<w:r><w:delText>{marker}</w:delText></w:r>");
        let change = |tag: &str| {
            (!inside(xml, start, tag))
                .then(|| all_text_in(eq, tag))
                .flatten()
        };
        match (change("w:del"), change("w:ins")) {
            (Some(open), _) => out.push_str(&format!("{open}{deleted_run}</w:del>")),
            (None, Some(open)) => out.push_str(&format!("{open}{run}</w:ins>")),
            _ => out.push_str(&run),
        }
    }
    Some((end, out))
}

/// When every `m:t` of an equation is inside a `tag` (`w:del` or `w:ins`),
/// the first such tag's opening.
fn all_text_in<'a>(eq: &'a str, tag: &str) -> Option<&'a str> {
    let mut first = None;
    let mut any = false;
    // Word puts the change inside each math run: <m:r><w:del ...>...<m:t>.
    for piece in eq.split("<m:r>").skip(1).chain(eq.split("<m:r ").skip(1)) {
        let Some(text) = find_tag(piece, "m:t") else {
            continue;
        };
        any = true;
        let opening = find_tag(&piece[..text], tag)?;
        let tag_end = tag_end(piece, opening)?;
        first.get_or_insert(&piece[opening..tag_end]);
    }
    first.filter(|_| any)
}

/// Whether `at` lies inside an open `tag` element.
fn inside(xml: &str, at: usize, tag: &str) -> bool {
    let before = &xml[..at];
    let opened = [" ", ">"]
        .iter()
        .filter_map(|after| before.rfind(&format!("<{tag}{after}")))
        .max();
    match (opened, before.rfind(&format!("</{tag}>"))) {
        (Some(o), Some(c)) => o > c,
        (Some(_), None) => true,
        _ => false,
    }
}

/// A begin `fldChar` holding a `fldData` payload becomes an empty `fldChar`
/// followed by an instruction holding the payload's marker.
fn rewrite_field_begin(
    xml: &str,
    start: usize,
    field_data: &mut Vec<String>,
) -> Option<(usize, String)> {
    let open_end = tag_end(xml, start)?;
    let tag = &xml[start..open_end];
    if tag.ends_with("/>") || attr(tag, "w:fldCharType") != Some("begin") {
        return None;
    }
    const CLOSE: &str = "</w:fldChar>";
    let close = open_end + xml[open_end..].find(CLOSE)?;
    let content = &xml[open_end..close];
    let data_start = find_tag(content, "w:fldData")?;
    let data_tag_end = tag_end(content, data_start)?;
    if content[data_start..data_tag_end].ends_with("/>") {
        return None;
    }
    let data_end = data_tag_end + content[data_tag_end..].find("</w:fldData>")?;
    let payload = &content[data_tag_end..data_end];
    if payload.trim().is_empty() {
        return None;
    }
    let n = field_data.len();
    field_data.push(decode_payload(payload));
    let open = tag[..tag.len() - 1].trim_end();
    Some((
        close + CLOSE.len(),
        format!(
            "{open}/><w:instrText>{}</w:instrText>",
            marker_text(Marker::FieldData(n))
        ),
    ))
}

/// Base64 as Word writes it: wrapped every 76 characters, padding and final
/// bits not always canonical. EndNote ends its payload with a NUL, dropped.
fn decode_payload(raw: &str) -> String {
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    let mut clean = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' => clean.push(b),
            // A character reference (`&#xA;`) is whitespace written as markup.
            b'&' => {
                for b in bytes.by_ref() {
                    if b == b';' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    if clean.len() % 4 == 1 {
        clean.pop();
    }
    let decoded = LENIENT.decode(&clean).unwrap_or_default();
    String::from_utf8_lossy(&decoded)
        .trim_end_matches('\0')
        .to_string()
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

/// The name of the tag at `start` (a `<`) and whether it is a closing tag.
pub(crate) fn tag_name(xml: &str, start: usize) -> Option<(bool, &str)> {
    let bytes = xml.as_bytes();
    let mut i = start + 1;
    let closing = bytes.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    let name_start = i;
    while i < bytes.len() && !is_space(bytes[i]) && bytes[i] != b'>' && bytes[i] != b'/' {
        i += 1;
    }
    if i == name_start || i == bytes.len() {
        return None;
    }
    Some((closing, &xml[name_start..i]))
}

/// The position just after the `>` that ends the tag at `start`.
pub(crate) fn tag_end(xml: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    for (i, b) in xml.as_bytes()[start..].iter().enumerate() {
        match (quote, *b) {
            (None, b'"' | b'\'') => quote = Some(*b),
            (Some(q), b) if b == q => quote = None,
            (None, b'>') => return Some(start + i + 1),
            _ => {}
        }
    }
    None
}

/// The start of the first opening tag called `name` in `xml`.
pub(crate) fn find_tag(xml: &str, name: &str) -> Option<usize> {
    let needle = format!("<{name}");
    let mut from = 0;
    while let Some(offset) = xml[from..].find(&needle) {
        let at = from + offset;
        match xml.as_bytes().get(at + needle.len()) {
            Some(&b) if is_space(b) || b == b'>' || b == b'/' => return Some(at),
            _ => from = at + 1,
        }
    }
    None
}

/// The value of attribute `name` in the start tag `tag`, as written.
pub(crate) fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let b = tag.as_bytes();
    let mut k = 1;
    while k < b.len() && !is_space(b[k]) && b[k] != b'>' && b[k] != b'/' {
        k += 1;
    }
    loop {
        while k < b.len() && (is_space(b[k]) || b[k] == b'/') {
            k += 1;
        }
        if k >= b.len() || b[k] == b'>' {
            return None;
        }
        let key_start = k;
        while k < b.len() && b[k] != b'=' && b[k] != b'>' && !is_space(b[k]) {
            k += 1;
        }
        let key = &tag[key_start..k];
        while k < b.len() && is_space(b[k]) {
            k += 1;
        }
        if b.get(k) != Some(&b'=') {
            continue;
        }
        k += 1;
        while k < b.len() && is_space(b[k]) {
            k += 1;
        }
        let quote = *b.get(k)?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let value_start = k + 1;
        let value_end = value_start + tag[value_start..].find(quote as char)?;
        if key == name {
            return Some(&tag[value_start..value_end]);
        }
        k = value_end + 1;
    }
}

/// Note bodies from `footnotes.xml` (`tag` = "footnote") or `endnotes.xml`
/// (`tag` = "endnote"), skipping separators.
pub fn read_notes(xml: &str, tag: &str) -> HashMap<i64, String> {
    let note_name = format!("w:{tag}");
    let note_name = note_name.as_bytes();
    let mut notes = HashMap::new();
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    // The note being read: its id and finished paragraphs.
    let mut note: Option<(i64, Vec<String>)> = None;
    // Open paragraphs (a text box can open one inside another).
    let mut paragraphs: Vec<String> = Vec::new();
    let mut in_text = false;
    let mut run_depth = 0usize;
    // Inside deleted or moved-away text, or a fallback duplicating content.
    let mut hidden_depth = 0usize;
    loop {
        let event = match reader.read_event() {
            Ok(Event::Eof) | Err(_) => break,
            Ok(event) => event,
        };
        match event {
            Event::Start(e) => match e.name().as_ref() {
                n if n == note_name => {
                    note = note_id(&e).map(|id| (id, Vec::new()));
                    paragraphs.clear();
                    run_depth = 0;
                    hidden_depth = 0;
                }
                b"w:p" if note.is_some() => paragraphs.push(String::new()),
                b"w:r" => run_depth += 1,
                b"w:t" => in_text = true,
                b"w:del" | b"w:moveFrom" | b"mc:Fallback" => hidden_depth += 1,
                b"w:tab" => push_char(&mut paragraphs, run_depth, hidden_depth, ' '),
                _ => {}
            },
            Event::Empty(e) => match e.name().as_ref() {
                b"w:tab" | b"w:br" | b"w:cr" => {
                    push_char(&mut paragraphs, run_depth, hidden_depth, ' ')
                }
                b"w:noBreakHyphen" => push_char(&mut paragraphs, run_depth, hidden_depth, '-'),
                b"w:sym" => {
                    let font = attribute(&e, b"w:font").unwrap_or_default();
                    let code = attribute(&e, b"w:char").unwrap_or_default();
                    let symbol = super::symbols::symbol(&font, &code);
                    push_char(&mut paragraphs, run_depth, hidden_depth, symbol);
                }
                _ => {}
            },
            Event::End(e) => match e.name().as_ref() {
                n if n == note_name => {
                    if let Some((id, done)) = note.take() {
                        notes.insert(id, done.join("\n"));
                    }
                    paragraphs.clear();
                }
                b"w:p" => {
                    if let (Some(text), Some((_, done))) = (paragraphs.pop(), note.as_mut()) {
                        let text = text.trim();
                        if !text.is_empty() {
                            done.push(text.to_string());
                        }
                    }
                }
                b"w:r" => run_depth = run_depth.saturating_sub(1),
                b"w:t" => in_text = false,
                b"w:del" | b"w:moveFrom" | b"mc:Fallback" => {
                    hidden_depth = hidden_depth.saturating_sub(1)
                }
                _ => {}
            },
            Event::Text(e) if in_text && hidden_depth == 0 => {
                if let Some(paragraph) = paragraphs.last_mut() {
                    match e.unescape() {
                        Ok(text) => paragraph.push_str(&text),
                        Err(_) => paragraph.push_str(&String::from_utf8_lossy(&e)),
                    }
                }
            }
            Event::CData(e) if in_text && hidden_depth == 0 => {
                if let Some(paragraph) = paragraphs.last_mut() {
                    paragraph.push_str(&String::from_utf8_lossy(&e));
                }
            }
            _ => {}
        }
    }
    notes
}

/// The id of a note, `None` for separators and notes without one.
fn note_id(e: &BytesStart) -> Option<i64> {
    let kind = attribute(e, b"w:type");
    if let Some("separator" | "continuationSeparator" | "continuationNotice") = kind.as_deref() {
        return None;
    }
    attribute(e, b"w:id")?.trim().parse().ok()
}

fn push_char(paragraphs: &mut [String], run_depth: usize, hidden_depth: usize, c: char) {
    if run_depth > 0 && hidden_depth == 0 {
        if let Some(paragraph) = paragraphs.last_mut() {
            paragraph.push(c);
        }
    }
}

/// Cut text into plain pieces and markers. Text without markers comes back
/// as one `Segment::Text` (none when empty).
pub fn split_markers(text: &str) -> Vec<Segment<'_>> {
    let mut segments = Vec::new();
    let mut text_start = 0;
    let mut from = 0;
    while let Some(offset) = text[from..].find(MARK_OPEN) {
        let open = from + offset;
        let body_start = open + MARK_OPEN.len_utf8();
        match parse_marker(&text[body_start..]) {
            Some((marker, len)) => {
                if open > text_start {
                    segments.push(Segment::Text(&text[text_start..open]));
                }
                segments.push(Segment::Marker(marker));
                text_start = body_start + len;
                from = text_start;
            }
            None => from = body_start,
        }
    }
    if text_start < text.len() {
        segments.push(Segment::Text(&text[text_start..]));
    }
    segments
}

/// A marker body (`D3⟩`, `F-1⟩`) at the start of `s`, and its length
/// including the closing character.
fn parse_marker(s: &str) -> Option<(Marker, usize)> {
    let kind = s.chars().next()?;
    let close = s.find(MARK_CLOSE)?;
    let number = &s[kind.len_utf8()..close];
    let digits = number.strip_prefix('-').unwrap_or(number);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let marker = match kind {
        'D' if digits.len() == number.len() => Marker::FieldData(number.parse().ok()?),
        'F' => Marker::Footnote(number.parse().ok()?),
        'E' => Marker::Endnote(number.parse().ok()?),
        'Q' if digits.len() == number.len() => Marker::Math(number.parse().ok()?),
        'P' => Marker::Page,
        _ => return None,
    };
    Some((marker, close + MARK_CLOSE.len_utf8()))
}

/// The marker text [`prepare`] writes for `m`, e.g. "\u{E000}E3\u{E001}".
pub fn marker_text(m: Marker) -> String {
    let (c, n) = match m {
        Marker::FieldData(n) => ('D', n as i64),
        Marker::Footnote(n) => ('F', n),
        Marker::Endnote(n) => ('E', n),
        Marker::Math(n) => ('Q', n as i64),
        Marker::Page => ('P', 0),
    };
    format!("{MARK_OPEN}{c}{n}{MARK_CLOSE}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;

    fn d(n: usize) -> String {
        marker_text(Marker::FieldData(n))
    }

    /// Base64 wrapped every 76 characters, as Word writes `w:fldData`.
    fn word_base64(text: &str) -> String {
        let encoded = STANDARD.encode(text);
        let lines: Vec<&str> = encoded
            .as_bytes()
            .chunks(76)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect();
        lines.join("\n") + "\n"
    }

    fn rewrite(xml: &str) -> (Option<String>, Vec<String>) {
        let mut data = Vec::new();
        let out = rewrite_document_xml(xml, &mut data);
        (out, data)
    }

    #[test]
    fn field_payload_becomes_an_instruction_marker() {
        let payload = "<EndNote><Cite><Author>Smith</Author></Cite></EndNote>".repeat(40);
        let xml = format!(
            r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:fldChar w:fldCharType="begin" w:fldLock="1"><w:fldData xml:space="preserve">{}</w:fldData></w:fldChar></w:r><w:r><w:instrText> ADDIN EN.CITE </w:instrText></w:r></w:p>"#,
            word_base64(&payload)
        );
        let (out, data) = rewrite(&xml);
        assert_eq!(
            out.unwrap(),
            format!(
                r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:fldChar w:fldCharType="begin" w:fldLock="1"/><w:instrText>{}</w:instrText></w:r><w:r><w:instrText> ADDIN EN.CITE </w:instrText></w:r></w:p>"#,
                d(0)
            )
        );
        assert_eq!(data, vec![payload]);
    }

    #[test]
    fn payloads_are_numbered_in_document_order() {
        let one = format!(
            r#"<w:fldChar w:fldCharType="begin"><w:fldData>{}</w:fldData></w:fldChar>"#,
            word_base64("first")
        );
        let two = format!(
            r#"<w:fldChar w:fldCharType="begin"><w:fldData>{}</w:fldData></w:fldChar>"#,
            word_base64("second")
        );
        let (out, data) = rewrite(&format!("<w:r>{one}</w:r><w:r>{two}</w:r>"));
        let out = out.unwrap();
        assert!(out.find(&d(0)).unwrap() < out.find(&d(1)).unwrap());
        assert_eq!(data, vec!["first".to_string(), "second".to_string()]);
    }

    #[test]
    fn payload_decoding_is_lenient() {
        // "<EndNote>>" and the NUL EndNote ends payloads with, the final
        // quantum's spare bits set ("PgB=", not "PgA="); then missing pads.
        let xml = "<w:fldChar w:fldCharType=\"begin\"><w:fldData>PEVuZE5vdGU+PgB=</w:fldData></w:fldChar>\
                   <w:fldChar w:fldCharType=\"begin\"><w:fldData>\r\n  YWJjZA\n</w:fldData></w:fldChar>";
        let (out, data) = rewrite(xml);
        assert!(out.is_some());
        assert_eq!(data, vec!["<EndNote>>".to_string(), "abcd".to_string()]);
    }

    #[test]
    fn invalid_utf8_in_a_payload_is_replaced() {
        let raw = STANDARD.encode([b'a', 0xff, b'b']);
        let xml =
            format!(r#"<w:fldChar w:fldCharType="begin"><w:fldData>{raw}</w:fldData></w:fldChar>"#);
        let (_, data) = rewrite(&xml);
        assert_eq!(data, vec!["a\u{FFFD}b".to_string()]);
    }

    #[test]
    fn field_chars_without_payloads_are_left_alone() {
        let xml = concat!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"><w:ffData><w:name w:val="x"/></w:ffData></w:fldChar></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"><w:fldData xml:space="preserve">  </w:fldData></w:fldChar></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
        );
        assert_eq!(rewrite(xml), (None, Vec::new()));
    }

    #[test]
    fn note_references_become_text_markers() {
        let xml = r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:customMarkFollows="1" w:id="2"/></w:r><w:r><w:endnoteReference w:id="13" /></w:r><w:r><w:footnoteReference w:id="-1"></w:footnoteReference></w:r>"#;
        let (out, data) = rewrite(xml);
        assert_eq!(
            out.unwrap(),
            format!(
                r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:t>{}</w:t></w:r><w:r><w:t>{}</w:t></w:r><w:r><w:t>{}</w:t></w:r>"#,
                marker_text(Marker::Footnote(2)),
                marker_text(Marker::Endnote(13)),
                marker_text(Marker::Footnote(-1)),
            )
        );
        assert!(data.is_empty());
    }

    #[test]
    fn note_reference_without_an_id_is_left_alone() {
        let xml = r#"<w:r><w:footnoteReference/><w:endnoteReference w:id="x"/></w:r>"#;
        assert_eq!(rewrite(xml).0, None);
    }

    #[test]
    fn deleted_instructions_become_instructions() {
        let xml = r#"<w:del w:id="1" w:author="A"><w:r><w:delInstrText xml:space="preserve"> ADDIN EN.CITE </w:delInstrText></w:r></w:del>"#;
        assert_eq!(
            rewrite(xml).0.unwrap(),
            r#"<w:del w:id="1" w:author="A"><w:r><w:instrText xml:space="preserve"> ADDIN EN.CITE </w:instrText></w:r></w:del>"#
        );
    }

    #[test]
    fn moves_become_deletions_and_insertions() {
        let xml = concat!(
            r#"<w:p><w:pPr><w:rPr><w:moveFrom w:id="1" w:author="A" w:date="D"/></w:rPr></w:pPr>"#,
            r#"<w:moveFromRangeStart w:id="2" w:name="move1"/><w:moveFrom w:id="3" w:author="A"><w:r><w:t>gone</w:t></w:r></w:moveFrom><w:moveFromRangeEnd w:id="2"/></w:p>"#,
            r#"<w:p><w:moveToRangeStart w:id="4" w:name="move1"/><w:moveTo><w:r><w:t>here</w:t></w:r></w:moveTo ><w:moveToRangeEnd w:id="4"/></w:p>"#,
        );
        assert_eq!(
            rewrite(xml).0.unwrap(),
            concat!(
                r#"<w:p><w:pPr><w:rPr><w:del w:id="1" w:author="A" w:date="D"/></w:rPr></w:pPr>"#,
                r#"<w:moveFromRangeStart w:id="2" w:name="move1"/><w:del w:id="3" w:author="A"><w:r><w:t>gone</w:t></w:r></w:del><w:moveFromRangeEnd w:id="2"/></w:p>"#,
                r#"<w:p><w:moveToRangeStart w:id="4" w:name="move1"/><w:ins><w:r><w:t>here</w:t></w:r></w:ins ><w:moveToRangeEnd w:id="4"/></w:p>"#,
            )
        );
    }

    #[test]
    fn nothing_to_rewrite_gives_none() {
        let xml = r#"<?xml version="1.0"?><w:document><w:body><w:p><w:r><w:t>a &lt; b</w:t></w:r><w:moveFromRangeStart w:id="1"/></w:p></w:body></w:document>"#;
        assert_eq!(rewrite(xml), (None, Vec::new()));
    }

    #[test]
    fn surrounding_bytes_are_untouched() {
        let before = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<w:document xmlns:w=\"x\"><w:body><w:p><w:r><w:t xml:space=\"preserve\"> héllo &amp; ✓ </w:t></w:r>";
        let after = "<w:r><w:t>attr='q' \"x\"</w:t></w:r></w:p></w:body></w:document>\n";
        let xml = format!("{before}<w:r><w:endnoteReference w:id=\"1\"/></w:r>{after}");
        let out = rewrite(&xml).0.unwrap();
        assert!(out.starts_with(before));
        assert!(out.ends_with(after));
        assert_eq!(
            out.len(),
            before.len()
                + after.len()
                + "<w:r><w:t></w:t></w:r>".len()
                + marker_text(Marker::Endnote(1)).len()
        );
    }

    #[test]
    fn nested_endnote_fields_inside_a_deletion() {
        // A deleted EndNote citation: both begin fldChars carry the payload,
        // the instructions are delInstrText.
        let p = word_base64("<EndNote/>");
        let xml = format!(
            concat!(
                r#"<w:del w:id="9" w:author="A">"#,
                r#"<w:r><w:fldChar w:fldCharType="begin"><w:fldData xml:space="preserve">{p}</w:fldData></w:fldChar></w:r>"#,
                r#"<w:r><w:delInstrText xml:space="preserve"> ADDIN EN.CITE </w:delInstrText></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="begin"><w:fldData xml:space="preserve">{p}</w:fldData></w:fldChar></w:r>"#,
                r#"<w:r><w:delInstrText xml:space="preserve"> ADDIN EN.CITE.DATA </w:delInstrText></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
                r#"<w:r><w:delText>(A, 2020)</w:delText></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:del>"#
            ),
            p = p
        );
        let (out, data) = rewrite(&xml);
        let expected = format!(
            concat!(
                r#"<w:del w:id="9" w:author="A">"#,
                r#"<w:r><w:fldChar w:fldCharType="begin"/><w:instrText>{d0}</w:instrText></w:r>"#,
                r#"<w:r><w:instrText xml:space="preserve"> ADDIN EN.CITE </w:instrText></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="begin"/><w:instrText>{d1}</w:instrText></w:r>"#,
                r#"<w:r><w:instrText xml:space="preserve"> ADDIN EN.CITE.DATA </w:instrText></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
                r#"<w:r><w:delText>(A, 2020)</w:delText></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:del>"#
            ),
            d0 = d(0),
            d1 = d(1)
        );
        assert_eq!(out.unwrap(), expected);
        assert_eq!(
            data,
            vec!["<EndNote/>".to_string(), "<EndNote/>".to_string()]
        );
    }

    #[test]
    fn notes_skip_separators_and_keep_final_text() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:footnotes xmlns:w="x">
  <w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
  <w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:t>sep</w:t></w:r></w:p></w:footnote>
  <w:footnote w:type="continuationNotice" w:id="5"><w:p><w:r><w:t>cont</w:t></w:r></w:p></w:footnote>
  <w:footnote w:id="1">
    <w:p><w:pPr><w:pStyle w:val="FootnoteText"/><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr>
      <w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteRef/></w:r>
      <w:r><w:t xml:space="preserve"> See </w:t></w:r><w:r><w:t>A&amp;B</w:t></w:r><w:r><w:tab/><w:t>p. 2</w:t></w:r>
      <w:del w:id="7"><w:r><w:delText>old</w:delText></w:r></w:del>
      <w:ins w:id="8"><w:r><w:t xml:space="preserve"> new</w:t></w:r></w:ins>
      <w:moveFrom w:id="9"><w:r><w:t>moved away</w:t></w:r></w:moveFrom>
      <w:r><w:instrText> PAGE </w:instrText></w:r>
    </w:p>
    <w:p><w:r><w:t xml:space="preserve">  </w:t></w:r></w:p>
    <w:p><w:hyperlink r:id="rId1"><w:r><w:t>Second</w:t></w:r></w:hyperlink><w:r><w:br/><w:t>line</w:t></w:r></w:p>
  </w:footnote>
  <w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r></w:p></w:footnote>
</w:footnotes>"#;
        let notes = read_notes(xml, "footnote");
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert_eq!(notes[&1], "See A&B p. 2 new\nSecond line");
        assert_eq!(notes[&2], "");
    }

    #[test]
    fn endnotes_use_their_own_tag() {
        let xml = r#"<w:endnotes xmlns:w="x"><w:endnote w:type="separator" w:id="-1"><w:p/></w:endnote><w:endnote w:id="3"><w:p><w:r><w:endnoteRef/></w:r><w:r><w:t xml:space="preserve"> Sample from site B.</w:t></w:r></w:p></w:endnote></w:endnotes>"#;
        assert_eq!(
            read_notes(xml, "endnote"),
            HashMap::from([(3, "Sample from site B.".to_string())])
        );
        assert!(read_notes(xml, "footnote").is_empty());
    }

    const MATH_X: &str = r#"<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>"#;

    fn rewrite_math(xml: &str) -> (String, Vec<Math>) {
        let mut math = Vec::new();
        let out = rewrite_document_xml_with(xml, &mut Vec::new(), &mut math).unwrap();
        (out, math)
    }

    #[test]
    fn inline_equations_become_marker_runs_in_place() {
        let xml = format!("<w:p><w:r><w:t>a </w:t></w:r>{MATH_X}<w:r><w:t> b</w:t></w:r></w:p>");
        let (out, math) = rewrite_math(&xml);
        let q = marker_text(Marker::Math(0));
        assert_eq!(
            out,
            format!("<w:p><w:r><w:t>a </w:t></w:r><w:r><w:t>{q}</w:t></w:r><w:r><w:t> b</w:t></w:r></w:p>")
        );
        assert_eq!(math.len(), 1);
        assert_eq!(math[0].latex, "x");
        assert!(!math[0].display);
    }

    #[test]
    fn each_equation_of_a_display_block_gets_a_marker() {
        let xml = format!("<w:p><m:oMathPara><m:oMathParaPr/>{MATH_X}{MATH_X}</m:oMathPara></w:p>");
        let (out, math) = rewrite_math(&xml);
        let (q0, q1) = (marker_text(Marker::Math(0)), marker_text(Marker::Math(1)));
        assert_eq!(
            out,
            format!("<w:p><w:r><w:t>{q0}</w:t></w:r><w:r><w:t>{q1}</w:t></w:r></w:p>")
        );
        assert!(math.iter().all(|m| m.display));
    }

    #[test]
    fn a_wholly_deleted_equation_stays_deleted() {
        let del = r#"<w:del w:id="5" w:author="A" w:date="D">"#;
        let xml = format!(
            "<w:p><m:oMath><m:r>{del}<m:t>1</m:t></w:del></m:r><m:r>{del}<m:t>2</m:t></w:del></m:r></m:oMath></w:p>"
        );
        let (out, _) = rewrite_math(&xml);
        let q = marker_text(Marker::Math(0));
        assert_eq!(
            out,
            format!("<w:p>{del}<w:r><w:delText>{q}</w:delText></w:r></w:del></w:p>")
        );
        // Partly deleted: shown as it is.
        let xml = format!(
            "<w:p><m:oMath><m:r>{del}<m:t>1</m:t></w:del></m:r><m:r><m:t>2</m:t></m:r></m:oMath></w:p>"
        );
        let (out, _) = rewrite_math(&xml);
        assert_eq!(out, format!("<w:p><w:r><w:t>{q}</w:t></w:r></w:p>"));
    }

    #[test]
    fn page_breaks_become_markers() {
        let p = marker_text(Marker::Page);
        let xml = r#"<w:p><w:r><w:lastRenderedPageBreak/><w:t>a</w:t></w:r><w:r><w:br w:type="page"/></w:r><w:r><w:br/></w:r></w:p>"#;
        let out = rewrite_document_xml(xml, &mut Vec::new()).unwrap();
        assert_eq!(
            out,
            format!(
                r#"<w:p><w:r><w:t>{p}</w:t><w:t>a</w:t></w:r><w:r><w:br w:type="page"/></w:r><w:r><w:br/></w:r></w:p>"#
            )
        );
    }

    #[test]
    fn markers_round_trip() {
        for m in [
            Marker::FieldData(0),
            Marker::FieldData(1234),
            Marker::Footnote(7),
            Marker::Footnote(-1),
            Marker::Endnote(42),
            Marker::Math(0),
            Marker::Math(17),
            Marker::Page,
        ] {
            assert_eq!(split_markers(&marker_text(m)), vec![Segment::Marker(m)]);
        }
    }

    #[test]
    fn markers_split_text() {
        let text = format!(
            "{}See{}{} here{}",
            d(3),
            marker_text(Marker::Footnote(1)),
            marker_text(Marker::Endnote(2)),
            d(0)
        );
        assert_eq!(
            split_markers(&text),
            vec![
                Segment::Marker(Marker::FieldData(3)),
                Segment::Text("See"),
                Segment::Marker(Marker::Footnote(1)),
                Segment::Marker(Marker::Endnote(2)),
                Segment::Text(" here"),
                Segment::Marker(Marker::FieldData(0)),
            ]
        );
        assert_eq!(split_markers("plain"), vec![Segment::Text("plain")]);
        assert!(split_markers("").is_empty());
    }

    #[test]
    fn malformed_markers_stay_text() {
        for text in [
            "a\u{E000}X1\u{E001}b",
            "a\u{E000}D\u{E001}b",
            "a\u{E000}D-1\u{E001}b",
            "a\u{E000}F+1\u{E001}b",
            "a\u{E000}F1 \u{E001}b",
            "a\u{E000}E12",
            "\u{E000}",
            "a\u{E001}b",
        ] {
            assert_eq!(split_markers(text), vec![Segment::Text(text)], "{text:?}");
        }
        // A stray opener before a good marker.
        let text = format!("x\u{E000}{}y", marker_text(Marker::Footnote(4)));
        assert_eq!(
            split_markers(&text),
            vec![
                Segment::Text("x\u{E000}"),
                Segment::Marker(Marker::Footnote(4)),
                Segment::Text("y"),
            ]
        );
    }

    // --- prepare, through docx-rs ---

    const DOCUMENT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#;

    /// A docx-rs package whose document.xml is `body` (inside `w:body`), plus
    /// extra entries.
    fn package(body: &str, extra: &[(&str, &str)]) -> Vec<u8> {
        let mut base = Cursor::new(Vec::new());
        docx_rs::Docx::new()
            .add_paragraph(docx_rs::Paragraph::new().add_run(docx_rs::Run::new().add_text("x")))
            .build()
            .pack(&mut base)
            .unwrap();
        let base = base.into_inner();
        let mut archive = ZipArchive::new(Cursor::new(base.as_slice())).unwrap();
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..archive.len() {
            let entry = archive.by_index_raw(i).unwrap();
            let name = entry.name().unwrap().to_string();
            if name == MAIN_DOCUMENT || extra.iter().any(|(n, _)| *n == name) {
                continue;
            }
            writer.raw_copy_file(entry).unwrap();
        }
        let document = format!("{DOCUMENT}{body}</w:body></w:document>");
        for (name, content) in [(MAIN_DOCUMENT, document.as_str())]
            .into_iter()
            .chain(extra.iter().copied())
        {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    /// Text and instruction pieces of every run docx-rs reads.
    fn run_pieces(package: &[u8]) -> (Vec<String>, Vec<String>) {
        let docx = docx_rs::read_docx(package).unwrap();
        let (mut text, mut instr) = (Vec::new(), Vec::new());
        for child in &docx.document.children {
            let docx_rs::DocumentChild::Paragraph(p) = child else {
                continue;
            };
            for child in &p.children {
                let runs: Vec<&docx_rs::Run> = match child {
                    docx_rs::ParagraphChild::Run(r) => vec![r.as_ref()],
                    docx_rs::ParagraphChild::Delete(d) => d
                        .children
                        .iter()
                        .filter_map(|c| match c {
                            docx_rs::DeleteChild::Run(r) => Some(r.as_ref()),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                for run in runs {
                    for c in &run.children {
                        match c {
                            docx_rs::RunChild::Text(t) => text.push(t.text.clone()),
                            docx_rs::RunChild::InstrTextString(s) => instr.push(s.clone()),
                            _ => {}
                        }
                    }
                }
            }
        }
        (text, instr)
    }

    #[test]
    fn prepare_rebuilds_the_package_and_docx_rs_reads_the_markers() {
        let body = format!(
            concat!(
                r#"<w:p><w:r><w:t>Before</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:endnoteReference w:id="2"/></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="begin"><w:fldData xml:space="preserve">{}</w:fldData></w:fldChar></w:r>"#,
                r#"<w:r><w:instrText xml:space="preserve"> ADDIN EN.CITE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
                r#"<w:r><w:t>(Smith, 2019)</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
                r#"<w:p><w:del w:id="3" w:author="A" w:date="2020-01-01T00:00:00Z"><w:r><w:delInstrText> PAGE </w:delInstrText></w:r></w:del></w:p>"#,
            ),
            word_base64("<EndNote><Cite><Author>Smith</Author></Cite></EndNote>")
        );
        let footnotes = r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:type="separator" w:id="-1"><w:p/></w:footnote><w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> A note.</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
        let endnotes = r#"<w:endnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:endnote w:id="2"><w:p><w:r><w:t>An endnote.</w:t></w:r></w:p></w:endnote></w:endnotes>"#;
        let original = package(
            &body,
            &[
                ("word/footnotes.xml", footnotes),
                ("word/endnotes.xml", endnotes),
            ],
        );

        let prepared = prepare(&original).unwrap();
        assert_eq!(
            prepared.field_data,
            vec!["<EndNote><Cite><Author>Smith</Author></Cite></EndNote>".to_string()]
        );
        assert_eq!(
            prepared.footnotes,
            HashMap::from([(1, "A note.".to_string())])
        );
        assert_eq!(
            prepared.endnotes,
            HashMap::from([(2, "An endnote.".to_string())])
        );

        let rebuilt = prepared.package.expect("document.xml was rewritten");
        let (text, instr) = run_pieces(&rebuilt);
        assert_eq!(
            text,
            vec![
                "Before".to_string(),
                marker_text(Marker::Footnote(1)),
                marker_text(Marker::Endnote(2)),
                "(Smith, 2019)".to_string(),
            ]
        );
        assert_eq!(
            instr,
            vec![d(0), " ADDIN EN.CITE ".to_string(), " PAGE ".to_string()]
        );

        // Every other entry is carried over byte for byte.
        let mut before = ZipArchive::new(Cursor::new(original.as_slice())).unwrap();
        let mut after = ZipArchive::new(Cursor::new(rebuilt.as_slice())).unwrap();
        assert_eq!(before.len(), after.len());
        for i in 0..before.len() {
            let name = before.by_index(i).unwrap().name().unwrap().to_string();
            let old = read_entry(&mut before, &name).unwrap().unwrap();
            let new = read_entry(&mut after, &name).unwrap().unwrap();
            if name == MAIN_DOCUMENT {
                assert_ne!(old, new);
                assert_eq!(
                    after.by_name(&name).unwrap().compression(),
                    CompressionMethod::Stored
                );
            } else {
                assert_eq!(old, new, "{name}");
            }
        }
    }

    /// What a document with `body` shows, a line for each element or row.
    fn shown(name: &str, body: &str) -> Vec<String> {
        use crate::document::DocumentElement as E;
        let dir = std::env::temp_dir().join(format!("wodu-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.docx");
        std::fs::write(&path, package(body, &[])).unwrap();
        let doc = crate::document::load_document(&path, Default::default());
        std::fs::remove_dir_all(&dir).ok();
        let row = |cells: &[crate::document::TableCell]| {
            let cells: Vec<&str> = cells.iter().map(|c| c.content.as_str()).collect();
            cells.join(" / ")
        };
        let mut lines = Vec::new();
        for element in &doc.unwrap().elements {
            match element {
                E::Table { table } => {
                    lines.push(row(&table.headers));
                    lines.extend(table.rows.iter().map(|r| row(r)));
                }
                E::Paragraph { runs } => lines.push(runs.iter().map(|r| r.text.as_str()).collect()),
                E::Equation { latex, .. } => lines.push(format!("eq {latex}")),
                E::TextBox { lines: text } => lines.push(format!("box {}", text.join(", "))),
                other => lines.push(format!("{other:?}")),
            }
        }
        lines
    }

    fn p(text: &str) -> String {
        format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    fn sdt(properties: &str, content: &str) -> String {
        format!("<w:sdt><w:sdtPr><w:id w:val=\"7\"/>{properties}</w:sdtPr><w:sdtEndPr/><w:sdtContent>{content}</w:sdtContent></w:sdt>")
    }

    fn table(rows: &[&[&str]]) -> String {
        let mut out = String::from("<w:tbl>");
        for row in rows {
            out.push_str("<w:tr>");
            for cell in *row {
                out.push_str(&format!("<w:tc>{cell}</w:tc>"));
            }
            out.push_str("</w:tr>");
        }
        out + "</w:tbl>"
    }

    #[test]
    fn form_fields_show_their_text_wherever_they_stand() {
        let cover = r#"<w:docPartObj><w:docPartGallery w:val="Cover Pages"/></w:docPartObj>"#;
        let contents =
            r#"<w:docPartObj><w:docPartGallery w:val="Table of Contents"/></w:docPartObj>"#;
        let in_line = sdt("", "<w:r><w:t>Tuesday</w:t></w:r>");
        let nested = sdt("", &sdt("", &p("Gardening club")));
        let cell = sdt("", &format!("<w:tc>{}</w:tc>", p("12 plots")));
        let body = [
            sdt(cover, &p("Annual report of the club")),
            sdt(
                contents,
                &format!("{}{}", sdt("", &p("Contents")), p("Plots 3")),
            ),
            format!("<w:p><w:r><w:t>We always meet at the shed on </w:t></w:r>{in_line}<w:r><w:t>, after lunch.</w:t></w:r></w:p>"),
            format!(
                "<w:tbl><w:tr><w:tc>{}</w:tc><w:tc>{nested}</w:tc></w:tr>\
                 <w:tr><w:tc>{}</w:tc>{cell}</w:tr></w:tbl>",
                p("Name"),
                p("Size")
            ),
        ]
        .concat();
        assert_eq!(
            shown("fields", &body),
            vec![
                "Annual report of the club",
                "We always meet at the shed on Tuesday, after lunch.",
                "Name / Gardening club",
                "Size / 12 plots",
            ]
        );
    }

    #[test]
    fn symbols_and_special_hyphens_are_kept() {
        let body = concat!(
            "<w:p><w:r><w:t>It was </w:t><w:noBreakHyphen/><w:t>5</w:t>",
            r#"<w:sym w:font="Symbol" w:char="F0B0"/><w:t>C </w:t>"#,
            r#"<w:sym w:font="Symbol" w:char="F0B1"/><w:t> 2 there, with </w:t></w:r>"#,
            r#"<w:r><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr><w:t>a</w:t></w:r>"#,
            "<w:r><w:t> at its lowest.</w:t></w:r></w:p>",
        );
        assert_eq!(
            shown("symbols", body),
            vec!["It was -5°C ± 2 there, with α at its lowest."]
        );
        let notes =
            format!(r#"<w:footnotes><w:footnote w:id="2">{body}</w:footnote></w:footnotes>"#);
        assert!(read_notes(&notes, "footnote")[&2].starts_with("It was -5°C ± 2 there"));
    }

    #[test]
    fn tables_inside_tables_are_shown() {
        let inner = table(&[&[&p("Crop"), &p("Beds")], &[&p("Peas"), &p("4")]]);
        // A frame around a table: its text and the table stand on their own.
        let frame = format!("{}{inner}<w:p/>", p("This year we planted these."));
        assert_eq!(
            shown("frame", &table(&[&[&p("What did well.")], &[&frame]])),
            vec![
                "What did well.",
                "This year we planted these.",
                "Crop / Beds",
                "Peas / 4",
            ]
        );
        // One wide row of a form.
        let form = table(&[
            &[&p("Name"), &p("Ada")],
            &[&frame],
            &[&p("Date"), &p("May")],
        ]);
        assert_eq!(
            shown("form", &form),
            vec![
                "Name / Ada",
                "This year we planted these.",
                "Crop / Beds",
                "Peas / 4",
                "Date / May",
            ]
        );
        // Beside other cells, it is text of its cell.
        assert_eq!(
            shown("beside", &table(&[&[&p("Beds"), &frame]])),
            vec!["Beds / This year we planted these.\nCrop | Beds\nPeas | 4"]
        );
    }

    #[test]
    fn every_text_box_of_a_drawing_is_shown() {
        const NAMES: &str = r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:v="urn:schemas-microsoft-com:vml""#;
        let shape = |content: &str| {
            format!(
                "<wps:wsp><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx></wps:wsp>"
            )
        };
        let run = |drawing: &str| {
            format!(
                "<w:p><w:r {NAMES}><mc:AlternateContent><mc:Choice Requires=\"wps\">\
                 <w:drawing>{drawing}</w:drawing></mc:Choice><mc:Fallback><w:pict><v:textbox>\
                 <w:txbxContent>{}</w:txbxContent></v:textbox></w:pict></mc:Fallback>\
                 </mc:AlternateContent></w:r></w:p>",
                p("Old copy")
            )
        };
        let one = run(&shape(&p("Pull quote")));
        let group = run(&[
            shape(&p("Pond")),
            shape(&sdt("", &p("Shed"))),
            shape(&table(&[&[&p("Gate"), &p("north")]])),
        ]
        .concat());
        let old = format!(
            "<w:p><w:r {NAMES}><w:pict><v:shape><v:textbox><w:txbxContent>{}</w:txbxContent>\
             </v:textbox></v:shape></w:pict></w:r></w:p>",
            p("From an old Word")
        );
        assert_eq!(
            shown("boxes", &[one.clone(), group, old].concat()),
            vec![
                "box Pull quote",
                "box Pond, Shed, Gate | north",
                "box From an old Word"
            ]
        );
        assert_eq!(
            shown("cell-box", &table(&[&[&p("Plan"), &one]])),
            vec!["Plan / Pull quote"]
        );
    }

    #[test]
    fn every_picture_of_a_group_is_kept() {
        let picture = |id: &str| {
            format!(r#"<pic:pic><pic:blipFill><a:blip r:embed="{id}"/></pic:blipFill></pic:pic>"#)
        };
        let xml = format!(
            r#"<w:drawing><a:graphic xmlns:a="urn:a"><g xmlns:pic="urn:pic">{}{}</g></a:graphic></w:drawing>"#,
            picture("rId1"),
            picture("rId2")
        );
        let alone = |id: &str| {
            format!(
                r#"<w:drawing xmlns:a="urn:a" xmlns:pic="urn:pic">{}</w:drawing>"#,
                picture(id)
            )
        };
        assert_eq!(
            rewrite_document_xml(&xml, &mut Vec::new()),
            Some(alone("rId1") + &alone("rId2"))
        );
        // One picture is left as it is.
        assert_eq!(rewrite_document_xml(&alone("rId1"), &mut Vec::new()), None);
    }

    #[test]
    fn equations_load_where_they_stand() {
        // Paragraphs inside a table and an equation-only paragraph used to
        // throw the equations onto the wrong paragraphs.
        let body = format!(
            concat!(
                "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
                "<w:p><w:r><w:t>Alpha</w:t></w:r></w:p>",
                "<w:p><m:oMathPara>{x}</m:oMathPara></w:p>",
                "<w:p><w:r><w:t>Then </w:t></w:r>{x}<w:r><w:t> grows and the rest follows.</w:t></w:r></w:p>",
                "<w:p><w:r><w:t>Gamma</w:t></w:r></w:p>",
            ),
            x = MATH_X
        );
        assert_eq!(
            shown("math", &body),
            vec![
                "cell",
                "Alpha",
                "eq x",
                "Then $x$ grows and the rest follows.",
                "Gamma"
            ]
        );
    }

    #[test]
    fn prepare_leaves_a_plain_package_alone() {
        let footnotes = r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="4"><w:p><w:r><w:t>Unreferenced.</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
        let original = package(
            r#"<w:p><w:r><w:t>Plain</w:t></w:r></w:p>"#,
            &[("word/footnotes.xml", footnotes)],
        );
        let prepared = prepare(&original).unwrap();
        assert!(prepared.package.is_none());
        assert!(prepared.field_data.is_empty());
        assert_eq!(
            prepared.footnotes,
            HashMap::from([(4, "Unreferenced.".to_string())])
        );
        assert!(prepared.endnotes.is_empty());
        assert_eq!(run_pieces(&original).0, vec!["Plain".to_string()]);
    }

    #[test]
    fn prepare_needs_a_main_document() {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file("word/other.xml", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"<x/>").unwrap();
        let package = writer.finish().unwrap().into_inner();
        assert!(prepare(&package).is_err());
        assert!(prepare(b"not a zip").is_err());
    }

    #[test]
    fn relationship_targets_resolve_against_the_part() {
        let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes" Target="/word/notes/end.xml"/>
<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/footnotes" TargetMode="External"/>
<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/a.png"/>
</Relationships>"#;
        assert_eq!(
            relationship_targets(rels, "/footnotes", "word/"),
            vec!["word/footnotes.xml"]
        );
        assert_eq!(
            relationship_targets(rels, "/endnotes", "word/"),
            vec!["word/notes/end.xml"]
        );
        assert_eq!(
            relationship_targets(rels, "/image", "word/"),
            vec!["media/a.png"]
        );
        assert!(relationship_targets(rels, "/hyperlink", "word/").is_empty());
    }
}

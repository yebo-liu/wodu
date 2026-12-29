use super::*;
use crate::document::{load_document, DocumentElement, ImageOptions};
use crate::highlights::Ink;
use crate::layout::TextPos;
use std::io::Read;

const DOCUMENT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>"#;

const TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
const PACKAGE_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
const RELS: &str = "word/_rels/document.xml.rels";
const NO_RELS: &str =
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#;

/// The least a Word document is, with `body` in it, and `extra` entries in
/// place of its own or added.
fn package(body: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let document = format!("{DOCUMENT}{body}</w:body></w:document>");
    let own = [
        ("[Content_Types].xml", TYPES),
        ("_rels/.rels", PACKAGE_RELS),
        ("word/document.xml", document.as_str()),
        (RELS, NO_RELS),
    ];
    let own = own
        .iter()
        .filter(|(name, _)| extra.iter().all(|(n, _)| n != name));
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in own.chain(extra) {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content.as_bytes()).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn part(package: &[u8], name: &str) -> String {
    let mut archive = ZipArchive::new(Cursor::new(package)).unwrap();
    let mut text = String::new();
    let mut entry = archive.by_name(name).unwrap();
    entry.read_to_string(&mut text).unwrap();
    text
}

/// The document's body, without what is around it.
fn body(package: &[u8]) -> String {
    let xml = part(package, "word/document.xml");
    let from = xml.find("<w:body>").unwrap() + 8;
    xml[from..xml.find("</w:body>").unwrap()].to_string()
}

fn mark(before: &str, words: &str, after: &str, note: &str) -> Highlight {
    Highlight {
        id: 1,
        made: "2026-12-30T09:15:00".into(),
        ink: Ink::Yellow,
        note: note.into(),
        text: words.split('\n').map(String::from).collect(),
        before: before.into(),
        after: after.into(),
        at: TextPos::default(),
    }
}

fn p(runs: &str) -> String {
    format!("<w:p>{runs}</w:p>")
}

fn r(text: &str) -> String {
    format!("<w:r><w:t>{text}</w:t></w:r>")
}

fn written(body_xml: &str, marks: &[Highlight]) -> Annotated {
    annotate(
        &package(body_xml, &[]),
        marks,
        "Ada Lovelace",
        ViewMode::Final,
    )
    .unwrap()
}

/// A paragraph's runs, each with the comments on it.
type Runs = Vec<(String, Vec<usize>)>;

/// The copy as wodu reads it: its paragraphs, and the comments with who
/// wrote them.
fn read(package: &[u8], name: &str) -> (Vec<Runs>, Vec<(String, String)>) {
    let file = std::env::temp_dir().join(format!("wodu-{}-{name}.docx", std::process::id()));
    std::fs::write(&file, package).unwrap();
    let document = load_document(&file, ImageOptions::default());
    std::fs::remove_file(&file).unwrap();
    let document = document.unwrap();
    let paragraphs = document.elements.iter().filter_map(|e| match e {
        DocumentElement::Paragraph { runs } => Some(
            runs.iter()
                .filter(|r| !r.text.is_empty())
                .map(|r| (r.text.clone(), r.meta.comments.clone()))
                .collect(),
        ),
        _ => None,
    });
    let comments = document.comments.iter();
    (
        paragraphs.collect(),
        comments
            .map(|c| (c.author.clone(), c.text.clone()))
            .collect(),
    )
}

#[test]
fn a_note_becomes_a_comment_on_its_words() {
    let text =
        "<w:r w:rsidR=\"00A1\"><w:rPr><w:b/></w:rPr><w:t>Peas need water and sun.</w:t></w:r>";
    let out = written(
        &p(text),
        &[mark(
            "Peas ",
            "need water",
            " and sun.",
            "How much?\nAnd when?",
        )],
    );
    assert_eq!((out.comments, out.loose), (1, 0));
    // The run is cut in three, each part as the whole was.
    let again = "<w:r w:rsidR=\"00A1\"><w:rPr><w:b/></w:rPr>";
    assert_eq!(
        body(&out.package),
        p(&format!(
            "{again}<w:t xml:space=\"preserve\">Peas </w:t></w:r>\
             <w:commentRangeStart w:id=\"0\"/>\
             {again}<w:t xml:space=\"preserve\">need water</w:t></w:r>\
             <w:commentRangeEnd w:id=\"0\"/><w:r><w:commentReference w:id=\"0\"/></w:r>\
             {again}<w:t xml:space=\"preserve\"> and sun.</w:t></w:r>"
        ))
    );
    let comments = part(&out.package, "word/comments.xml");
    assert!(comments.contains(
        "<w:comment w:id=\"0\" w:author=\"Ada Lovelace\" w:date=\"2026-12-30T09:15:00Z\" \
         w:initials=\"AL\"><w:p><w:r><w:t xml:space=\"preserve\">How much?</w:t></w:r></w:p>\
         <w:p><w:r><w:t xml:space=\"preserve\">And when?</w:t></w:r></w:p></w:comment>"
    ));
    assert_eq!(
        part(&out.package, RELS),
        format!(
            "{}><Relationship Id=\"rId1\" Type=\"{RELATIONSHIP}\" Target=\"comments.xml\"/>\
             </Relationships>",
            NO_RELS.strip_suffix("/>").unwrap()
        )
    );
    let types = part(&out.package, "[Content_Types].xml");
    assert!(types.ends_with(&format!(
        "<Override PartName=\"/word/comments.xml\" ContentType=\"{CONTENT_TYPE}\"/></Types>"
    )));

    let (paragraphs, comments) = read(&out.package, "note");
    let on = |text: &str, comments: &[usize]| (text.to_string(), comments.to_vec());
    assert_eq!(
        paragraphs,
        vec![vec![
            on("Peas ", &[]),
            on("need water", &[0]),
            on(" and sun.", &[])
        ]]
    );
    assert_eq!(
        comments,
        vec![(
            "Ada Lovelace".to_string(),
            "How much?\nAnd when?".to_string()
        )]
    );
}

#[test]
fn whole_runs_are_not_cut_and_a_highlight_without_a_note_says_so() {
    let runs = format!("{}{}{}", r("Peas "), r("need water"), r(" and sun."));
    let out = written(&p(&runs), &[mark("Peas ", "need water", " and sun.", "")]);
    assert_eq!(
        body(&out.package),
        p(&format!(
            "{}<w:commentRangeStart w:id=\"0\"/>{}<w:commentRangeEnd w:id=\"0\"/>\
             <w:r><w:commentReference w:id=\"0\"/></w:r>{}",
            r("Peas "),
            r("need water"),
            r(" and sun.")
        ))
    );
    assert!(part(&out.package, "word/comments.xml").contains(">Highlighted</w:t>"));
}

#[test]
fn a_highlight_runs_over_runs_paragraphs_and_what_is_not_text() {
    // A tab, a break, a character written as an entity, and a link.
    let first =
        "<w:r><w:t>Peas &amp; beans</w:t><w:tab/><w:t>need</w:t><w:br/><w:t>water</w:t></w:r>";
    let link = format!(
        "<w:hyperlink w:anchor=\"sun\">{}</w:hyperlink>",
        r("and sun")
    );
    let xml = format!("{}{}", p(first), p(&format!("{link}{}", r(" every day."))));
    let h = mark(
        "Peas ",
        "& beans need water\nand",
        " sun every day.",
        "Both?",
    );
    let out = written(&xml, &[h]);
    assert_eq!(out.loose, 0);
    let second = "<w:r><w:t xml:space=\"preserve\">and</w:t></w:r><w:commentRangeEnd w:id=\"0\"/>\
                  <w:r><w:t xml:space=\"preserve\"> sun</w:t></w:r>";
    assert_eq!(
        body(&out.package),
        format!(
            "{}{}",
            p("<w:r><w:t xml:space=\"preserve\">Peas </w:t></w:r><w:commentRangeStart w:id=\"0\"/>\
               <w:r><w:t xml:space=\"preserve\">&amp; beans</w:t><w:tab/><w:t>need</w:t><w:br/>\
               <w:t>water</w:t></w:r>"),
            // The mark Word hangs the comment on stands after the link.
            p(&format!(
                "<w:hyperlink w:anchor=\"sun\">{second}</w:hyperlink>\
                 <w:r><w:commentReference w:id=\"0\"/></w:r>{}",
                r(" every day.")
            ))
        )
    );
    let (paragraphs, _) = read(&out.package, "over");
    let commented: Vec<&str> = paragraphs
        .iter()
        .flatten()
        .filter(|(_, comments)| !comments.is_empty())
        .map(|(text, _)| text.as_str())
        .collect();
    assert_eq!(
        commented.concat().replace(['\t', '\n'], " "),
        "& beans need waterand"
    );
}

#[test]
fn parts_of_one_run_are_cut_between_its_children() {
    let run = "<w:r><w:t>Peas</w:t><w:br/><w:t>need water</w:t><w:br/><w:t>and sun.</w:t></w:r>";
    let out = written(&p(run), &[mark("Peas ", "need water", " and sun.", "")]);
    assert_eq!(
        body(&out.package),
        p(
            "<w:r><w:t>Peas</w:t><w:br/></w:r><w:commentRangeStart w:id=\"0\"/><w:r>\
           <w:t>need water</w:t></w:r><w:commentRangeEnd w:id=\"0\"/>\
           <w:r><w:commentReference w:id=\"0\"/></w:r><w:r><w:br/><w:t>and sun.</w:t></w:r>"
        )
    );
}

#[test]
fn the_text_around_tells_which_of_two_places() {
    let xml = format!(
        "{}{}{}",
        p(&r("Contents: Peas 3")),
        p(&r("Peas")),
        p(&r("Peas need water. Beans need water and sun."))
    );
    // A heading is a block of its own; the line of a table of contents is not.
    let heading = mark("", "Peas", "", "A heading");
    let second = mark("ter. Beans ", "need water", " and sun.", "The beans");
    let out = written(&xml, &[heading, second]);
    assert_eq!(out.loose, 0);
    let (paragraphs, _) = read(&out.package, "which");
    let on = |text: &str, comments: &[usize]| (text.to_string(), comments.to_vec());
    assert_eq!(paragraphs[0], vec![on("Contents: Peas 3", &[])]);
    assert_eq!(paragraphs[1], vec![on("Peas", &[0])]);
    assert_eq!(
        paragraphs[2],
        vec![
            on("Peas need water. Beans ", &[]),
            on("need water", &[1]),
            on(" and sun.", &[])
        ]
    );
    // The number before a heading is the reader's, and not in the XML.
    let xml = format!("{}{}", p(&r("Results 7")), p(&r("Results")));
    let out = written(&xml, &[mark("3 ", "Results", "", "")]);
    assert_eq!(out.loose, 0);
    let (paragraphs, _) = read(&out.package, "numbered");
    assert_eq!(paragraphs[0], vec![on("Results 7", &[])]);
    assert_eq!(paragraphs[1], vec![on("Results", &[0])]);
    // Alike all around: one after the other, as they stand in the text.
    let xml = format!("{}{}", p(&r("Yes")), p(&r("Yes")));
    let out = written(
        &xml,
        &[mark("", "Yes", "", "One"), mark("", "Yes", "", "Two")],
    );
    let (paragraphs, comments) = read(&out.package, "alike");
    assert_eq!(paragraphs[0], vec![on("Yes", &[0])]);
    assert_eq!(paragraphs[1], vec![on("Yes", &[1])]);
    assert_eq!(comments.len(), 2);
}

#[test]
fn what_the_reader_shows_otherwise_is_still_found() {
    // A note's number, blanks, capitals, and an equation in the middle.
    let note = "<w:r><w:footnoteReference w:id=\"2\"/></w:r>";
    let xml = p(&format!("{}{note}{}", r("Peas need water"), r(" and sun.")));
    let out = written(&xml, &[mark("Peas need ", "water¹ and", " sun.", "")]);
    assert_eq!(out.loose, 0);
    assert!(body(&out.package).contains(
        "<w:commentRangeStart w:id=\"0\"/><w:r><w:t xml:space=\"preserve\">water</w:t></w:r>"
    ));

    let long = "Peas need water and sun and a pole to climb, and beans are no different";
    let maths = "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\">\
                 <m:r><m:t>x=2</m:t></m:r></m:oMath>";
    let xml = p(&format!("{}{maths}{}", r(&long[..40]), r(&long[40..])));
    let shown = format!("{} 𝑥 = 2 {}", &long[5..40], &long[40..long.len() - 10]);
    let out = written(&xml, &[mark("Peas ", &shown, " different", "")]);
    assert_eq!(out.loose, 0);
    let (paragraphs, _) = read(&out.package, "shown");
    let first = &paragraphs[0];
    assert_eq!(first[0], ("Peas ".to_string(), vec![]));
    assert_eq!(first.last().unwrap(), &(" different".to_string(), vec![]));
    assert!(first[1..first.len() - 1].iter().all(|(_, on)| on == &[0]));
}

#[test]
fn a_highlight_is_marked_as_far_as_its_words_go() {
    // It ends in an equation, which the XML holds otherwise.
    let maths = "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\">\
                 <m:rad><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad></m:oMath>";
    let xml = p(&format!(
        "{}{maths}",
        r("Peas climb as high as the pole, about ")
    ));
    let shown = "climb as high as the pole, about √𝑥";
    let out = written(&xml, &[mark("Peas ", shown, "", "How high?")]);
    assert_eq!(out.loose, 0);
    let (paragraphs, _) = read(&out.package, "part");
    assert_eq!(paragraphs[0][0], ("Peas ".to_string(), vec![]));
    assert_eq!(
        paragraphs[0][1],
        ("climb as high as the pole, about".to_string(), vec![0])
    );
    // It starts in the number of a heading, which the XML does not hold.
    let xml = format!(
        "{}{}",
        p(&r("Peas and beans in the garden")),
        p(&r("They climb. Carrots do not."))
    );
    let shown = "2 Peas and beans in the garden\nThey climb.";
    let out = written(&xml, &[mark("", shown, " Carrots do not.", "")]);
    assert_eq!(out.loose, 0);
    let (paragraphs, _) = read(&out.package, "number");
    let on = |text: &str, comments: &[usize]| (text.to_string(), comments.to_vec());
    assert_eq!(
        paragraphs[0],
        vec![on("Peas and beans in the garden", &[0])]
    );
    assert_eq!(
        paragraphs[1],
        vec![on("They climb.", &[0]), on(" Carrots do not.", &[])]
    );
    // Less than a few words of it is no place.
    let out = written(&xml, &[mark("", "2 Peas", "", "")]);
    assert_eq!(out.loose, 1);
}

#[test]
fn tracked_changes_are_read_as_the_view_reads_them() {
    let del = "<w:del w:id=\"7\" w:author=\"B\"><w:r><w:delText>water</w:delText></w:r></w:del>";
    let ins = "<w:ins w:id=\"8\" w:author=\"B\"><w:r><w:t>rain</w:t></w:r></w:ins>";
    let xml = p(&format!("{}{del}{ins}{}", r("Peas need "), r(" and sun.")));
    // In the final text the deleted word is not there.
    let h = mark("Peas ", "need rain and", " sun.", "Final");
    let out = annotate(&package(&xml, &[]), &[h], "Ada", ViewMode::Final).unwrap();
    assert_eq!(out.loose, 0);
    assert_eq!(
        body(&out.package),
        p(&format!(
            "<w:r><w:t xml:space=\"preserve\">Peas </w:t></w:r><w:commentRangeStart w:id=\"0\"/>\
             <w:r><w:t xml:space=\"preserve\">need </w:t></w:r>{del}{ins}\
             <w:r><w:t xml:space=\"preserve\"> and</w:t></w:r><w:commentRangeEnd w:id=\"0\"/>\
             <w:r><w:commentReference w:id=\"0\"/></w:r>\
             <w:r><w:t xml:space=\"preserve\"> sun.</w:t></w:r>"
        ))
    );
    // With the changes shown, a deleted word can be marked; the comment's
    // own mark stays out of the change.
    let h = mark("Peas need ", "water", "rain and sun.", "Markup");
    let out = annotate(&package(&xml, &[]), &[h], "Ada", ViewMode::Markup).unwrap();
    assert_eq!(out.loose, 0);
    assert!(body(&out.package).contains(
        "<w:del w:id=\"7\" w:author=\"B\"><w:commentRangeStart w:id=\"0\"/>\
         <w:r><w:delText>water</w:delText></w:r><w:commentRangeEnd w:id=\"0\"/></w:del>\
         <w:r><w:commentReference w:id=\"0\"/></w:r>"
    ));
    // Words read in another view than the one in front are found too.
    let h = mark("Peas ", "need water and", " sun.", "Original");
    let out = annotate(&package(&xml, &[]), &[h], "Ada", ViewMode::Final).unwrap();
    assert_eq!(out.loose, 0);
}

#[test]
fn comments_are_added_to_those_there_are() {
    let xml = p(&format!(
        "<w:commentRangeStart w:id=\"4\"/>{}<w:commentRangeEnd w:id=\"4\"/>\
         <w:r><w:commentReference w:id=\"4\"/></w:r>{}",
        r("Peas"),
        r(" need water.")
    ));
    let comments = format!(
        "{DECLARATION}<w:comments xmlns:w=\"{NAMESPACE}\"><w:comment w:id=\"4\" \
         w:author=\"Grace Hopper\" w:initials=\"GH\"><w:p><w:r><w:t>Which?</w:t></w:r></w:p>\
         </w:comment></w:comments>"
    );
    let rels = format!(
        "{}><Relationship Id=\"rId7\" Type=\"{RELATIONSHIP}\" Target=\"comments.xml\"/>\
         </Relationships>",
        NO_RELS.strip_suffix("/>").unwrap()
    );
    let package = package(&xml, &[("word/comments.xml", &comments), (RELS, &rels)]);
    let before = (part(&package, RELS), part(&package, "[Content_Types].xml"));
    let h = mark("Peas ", "need", " water.", "Mine");
    let out = annotate(&package, &[h], "Ada Lovelace", ViewMode::Final).unwrap();
    assert!(body(&out.package).contains("<w:commentRangeStart w:id=\"5\"/>"));
    let after = (
        part(&out.package, RELS),
        part(&out.package, "[Content_Types].xml"),
    );
    assert_eq!(after, before);
    let (_, comments) = read(&out.package, "added");
    assert_eq!(
        comments,
        vec![
            ("Grace Hopper".to_string(), "Which?".to_string()),
            ("Ada Lovelace".to_string(), "Mine".to_string())
        ]
    );
}

#[test]
fn what_is_not_found_stands_at_the_top_with_its_words() {
    // Text in a text box cannot hold a comment in Word.
    let boxed = "<w:r><w:pict><v:shape xmlns:v=\"urn:schemas-microsoft-com:vml\"><v:textbox>\
                 <w:txbxContent><w:p><w:r><w:t>Beans climb</w:t></w:r></w:p></w:txbxContent>\
                 </v:textbox></v:shape></w:pict></w:r>";
    let xml = format!("{}{}", p(&r("Peas need water.")), p(boxed));
    let marks = [
        mark("", "Beans climb", "", "How high?"),
        mark("Peas ", "need", " water.", "Found"),
        mark("", "Carrots", "", ""),
    ];
    let out = written(&xml, &marks);
    assert_eq!((out.comments, out.loose), (3, 2));
    let (paragraphs, comments) = read(&out.package, "top");
    assert_eq!(paragraphs[0][0], ("P".to_string(), vec![0, 2]));
    let texts: Vec<&str> = comments.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "“Beans climb”\nHow high?",
            "Found",
            "“Carrots”\nHighlighted"
        ]
    );
    // A document without text has no place for one.
    let none = annotate(&package("<w:p/>", &[]), &marks, "Ada", ViewMode::Final);
    assert!(none.unwrap_err().to_string().contains("no text"));
}

#[test]
fn names_and_notes_are_written_as_xml() {
    let out = annotate(
        &package(&p(&r("Peas &lt; beans")), &[]),
        &[mark("", "Peas < beans", "", "a < b & \"c\"")],
        "O'Neil & <Sons>",
        ViewMode::Final,
    )
    .unwrap();
    let comments = part(&out.package, "word/comments.xml");
    assert!(
        comments.contains("w:author=\"O'Neil &amp; &lt;Sons&gt;\""),
        "{comments}"
    );
    assert!(
        comments.contains(">a &lt; b &amp; &quot;c&quot;</w:t>"),
        "{comments}"
    );
    let (_, comments) = read(&out.package, "xml");
    assert_eq!(comments[0].1, "a < b & \"c\"");
}

#[test]
fn only_a_word_document_is_taken() {
    let e = annotate(b"Peas", &[], "Ada", ViewMode::Final).unwrap_err();
    assert!(e.to_string().contains("not a .docx"), "{e}");
}

/// Highlights all over real documents: how many are found, whether what
/// each comment stands on is what was highlighted, and in the order of the
/// text. `WODU_DOCUMENTS=$'a.docx\nb.docx' cargo test real_documents -- --ignored --nocapture`.
/// With `WODU_COPIES=folder` the copies are kept there, to open in Word.
#[test]
#[ignore = "reads the documents named in WODU_DOCUMENTS, a path to a line"]
fn real_documents() {
    use crate::document::view::{view_in_place, with_notes};
    use crate::layout::{test_util::opts, DocLayout};
    let Ok(list) = std::env::var("WODU_DOCUMENTS") else {
        return;
    };
    for path in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let path = std::path::Path::new(path);
        let name: String = path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .chars()
            .take(24)
            .collect();
        let Ok(source) = load_document(path, ImageOptions::default()) else {
            eprintln!("{name}: not read");
            continue;
        };
        let bytes = std::fs::read(path).unwrap();
        for mode in [ViewMode::Markup, ViewMode::Final] {
            let shown = with_notes(view_in_place(&source, mode));
            let l = DocLayout::build(&shown, 100, &opts());
            let mut seed = 20261229u64;
            let mut next = |below: usize| {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (seed >> 33) as usize % below.max(1)
            };
            let mut marks = Vec::new();
            let mut kinds = Vec::new();
            for (b, block) in l.blocks.iter().enumerate() {
                if block.len == 0 || next(4) != 0 {
                    continue;
                }
                let start = next(block.len);
                let span = [3, 12, 40, 200, 600][next(5)];
                let mut end = TextPos {
                    block: b,
                    ch: (start + next(span)).min(block.len - 1),
                };
                let after = l.blocks.get(b + 1).filter(|n| n.len > 0);
                if let Some(after) = after.filter(|_| next(8) == 0) {
                    end = TextPos {
                        block: b + 1,
                        ch: next(after.len),
                    };
                }
                let from = TextPos {
                    block: b,
                    ch: start,
                };
                if let Some(h) = Highlight::new(&l, from, end, Ink::Yellow) {
                    marks.push(h.without_numbers(&l));
                    kinds.push(block.kind);
                }
            }
            let started = std::time::Instant::now();
            let out = match annotate(&bytes, &marks, "Ada Lovelace", mode) {
                Ok(out) => out,
                Err(e) => {
                    eprintln!("{name} {mode:?}: NOT WRITTEN: {e:#}");
                    continue;
                }
            };
            let took = started.elapsed();
            if let Ok(folder) = std::env::var("WODU_COPIES") {
                let copy = format!("{}-{mode:?}.docx", name.replace(".docx", ""));
                std::fs::write(std::path::Path::new(&folder).join(copy), &out.package).unwrap();
            }
            let xml = part(&out.package, "word/document.xml");
            let comments = part(&out.package, "word/comments.xml");
            let ours = "\" w:author=\"Ada Lovelace\"";
            let numbers = comments.match_indices(ours).filter_map(|(at, _)| {
                comments[..at]
                    .rsplit_once("w:id=\"")?
                    .1
                    .parse::<usize>()
                    .ok()
            });
            let first = numbers.min().unwrap_or(0);
            let mut loose = std::collections::BTreeMap::new();
            let (mut other, mut part, mut back, mut last) = (0, 0, 0, 0);
            let again = scan(&xml).unwrap();
            let cut = |c: &[char]| c.iter().take(48).collect::<String>();
            for (i, h) in marks.iter().enumerate() {
                let id = first + i;
                let own = format!("<w:comment w:id=\"{id}\" ");
                let at = comments.find(&own).unwrap();
                let is_loose = comments[at..]
                    .split_once("<w:t xml:space=\"preserve\">")
                    .is_some_and(|(_, text)| text.starts_with('“'));
                let words: Vec<char> = h.text.iter().flat_map(|t| folded(t)).collect();
                if is_loose {
                    *loose.entry(format!("{:?}", kinds[i])).or_insert(0) += 1;
                    if kinds[i] != crate::layout::BlockKind::TextBox {
                        let all = stream(&again.chars, ViewMode::Markup);
                        let n = words.len().min(ENDS);
                        let count = |text: &[char]| {
                            (0..all.len()).filter(|at| stands(&all, *at, text)).count()
                        };
                        eprintln!(
                            "   top: {:?} [{}]..[{}] {} long, head stands {}x, tail {}x; after [{}] before [{}]",
                            kinds[i],
                            cut(&words[..n]),
                            cut(&words[words.len() - n..]),
                            words.len(),
                            count(&words[..n]),
                            count(&words[words.len() - n..]),
                            h.before,
                            h.after
                        );
                    }
                    continue;
                }
                let start = xml
                    .find(&format!("<w:commentRangeStart w:id=\"{id}\"/>"))
                    .unwrap();
                let end = xml
                    .find(&format!("<w:commentRangeEnd w:id=\"{id}\"/>"))
                    .unwrap();
                if start < last {
                    back += 1;
                    eprintln!(
                        "   back: {:?} [{}] after [{}]",
                        kinds[i],
                        cut(&words),
                        h.before
                    );
                }
                last = start;
                let inside = again
                    .chars
                    .iter()
                    .filter(|c| (start..end).contains(&c.at.start));
                let read = |c: &&Ch| match mode {
                    ViewMode::Final => !c.deleted,
                    _ => true,
                };
                let on: Vec<char> = inside.filter(read).filter_map(|c| fold(c.c)).collect();
                let n = words.len().min(8).min(on.len());
                let alike =
                    |a: &[char], b: &[char]| a.iter().zip(b).all(|(a, b)| a == b || *a == ANY);
                let head = n > 0 && alike(&on[..n], &words[..n]);
                let tail = n > 0 && alike(&on[on.len() - n..], &words[words.len() - n..]);
                part += usize::from(head != tail);
                if !head && !tail && other < 6 {
                    eprintln!(
                        "   other: {:?} [{}] on [{}]",
                        kinds[i],
                        cut(&words),
                        cut(&on)
                    );
                }
                other += usize::from(!head && !tail);
            }
            let lost: usize = loose.values().sum();
            eprintln!(
                "{name} {mode:?}: {} marks, {lost} at the top {loose:?}, {part} in part, {other} on other \
                 words, {back} out of order, {took:.0?}, {} MB",
                marks.len(),
                xml.len() >> 20
            );
        }
    }
}

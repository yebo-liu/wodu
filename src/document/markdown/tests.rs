use super::links::tests::Folder;
use super::*;
use crate::layout::test_util::line_text;
use crate::layout::{DocLayout, LayoutOptions};

fn read(text: &str) -> Document {
    parse(text, Path::new("/nowhere/note.md"))
}

/// The document drawn `width` columns wide, folds as they start.
fn drawn(d: &Document, width: u16) -> Vec<String> {
    let options = LayoutOptions {
        folds: d.closed_at_first().collect(),
        ..LayoutOptions::default()
    };
    let l = DocLayout::build(d, width, &options);
    l.lines
        .iter()
        .map(|v| line_text(v).trim_end().to_string())
        .collect()
}

fn show(text: &str) -> Vec<String> {
    drawn(&read(text), 60)
}

fn runs(d: &Document, i: usize) -> &[FormattedRun] {
    match &d.elements[i] {
        DocumentElement::Paragraph { runs } => runs,
        DocumentElement::List { items, .. } => &items[0].runs,
        other => panic!("{other:?}"),
    }
}

/// The run that says `text`.
fn run<'a>(d: &'a Document, i: usize, text: &str) -> &'a FormattedRun {
    runs(d, i)
        .iter()
        .find(|r| r.text == text)
        .unwrap_or_else(|| panic!("{text:?} in {:?}", runs(d, i)))
}

#[test]
fn words_in_their_styles() {
    let d = read("a *b* **c** ~~d~~ `e` ==f== **粗体**中文 <u>g</u> H<sub>2</sub>O");
    assert!(run(&d, 0, "b").formatting.italic);
    assert!(run(&d, 0, "c").formatting.bold);
    assert!(run(&d, 0, "d").formatting.strikethrough);
    assert!(run(&d, 0, "e").formatting.code);
    assert!(run(&d, 0, "f").formatting.highlight);
    assert!(run(&d, 0, "粗体").formatting.bold);
    assert!(run(&d, 0, "g").formatting.underline);
    assert!(runs(&d, 0).last().unwrap().text.ends_with("H₂O"));
}

#[test]
fn headings_lists_and_rules() {
    assert_eq!(
        show("# Top\n\nText\n\n## Sub `code`\n\n- one\n- two\n  - deep\n- [ ] open\n- [x] done\n\n3. three\n4. four\n\n---\nend"),
        [
            "Top", &"─".repeat(60), "", "Text", "", "", "Sub code", "", "• one", "• two", "  ◦ deep",
            "☐ open", "☑ done", "", "3. three", "4. four", "",
            &"─".repeat(60), "", "end",
        ]
    );
}

#[test]
fn properties_are_one_closed_line() {
    let text = "---\ntitle: \"My paper\"\ntags:\n  - a\ndate: 2026-12-18\n---\n\nBody";
    let d = read(text);
    assert_eq!(d.title, "My paper");
    assert_eq!(
        drawn(&d, 60),
        ["▸ Properties: title, tags, date  ⋯ 5 lines", "", "Body"]
    );
    let open = DocLayout::build(&d, 60, &LayoutOptions::default());
    assert_eq!(line_text(&open.lines[0]), "▾ Properties: title, tags, date");
    assert_eq!(line_text(&open.lines[1]), "title: \"My paper\"");
    // Never closed, it is no front matter; empty, it says nothing.
    assert!(show("---\ntitle: x\n\nBody").contains(&"Body".to_string()));
    assert_eq!(show("---\n---\nBody"), ["Body"]);
}

#[test]
fn callouts_and_quotes_have_bars() {
    assert_eq!(
        show("> [!warning] Take *care*\n> First\n>\n> - item\n>\n> > deeper\n\nafter"),
        [
            "▎ ▾ Take care",
            "▎ First",
            "▎",
            "▎ • item",
            "▎",
            "▎ ▎ deeper",
            "",
            "after",
        ]
    );
    assert_eq!(show("> [!tip]"), ["▎ Tip"]);
    assert_eq!(
        show("> [!note]- Hidden\n> body\n\nafter"),
        ["▎ ▸ Hidden  ⋯ 2 lines", "", "after"]
    );
    // A callout wraps inside its bar.
    let wrapped = drawn(&read("> one two three four five six"), 14);
    assert_eq!(wrapped, ["▎ one two", "▎ three four", "▎ five six"]);
}

#[test]
fn code_and_tables_inside_other_things() {
    let d = read(
        "- item\n\n  ```py\n  x = 1\n  ```\n\n  more\n- next\n\n> | a | b |\n> |---|---|\n> | 1 | 2 |\n>\n> # Not a section\n",
    );
    let text = drawn(&d, 60);
    assert_eq!(
        text,
        [
            "• item",
            "",
            "  py",
            "  x = 1",
            "",
            "  more",
            "",
            "• next",
            "",
            "▎ a   │ b",
            "▎ ────┼────",
            "▎ 1   │ 2",
            "▎",
            "▎ Not a section",
        ]
    );
    assert!(crate::document::generate_outline(&d).is_empty());
}

#[test]
fn source_code_stays_as_typed() {
    let code = "let a = [[x]]; // $1 @smith2020 #tag\n\tindented";
    let d = read(&format!("```rust\n{code}\n```\n\n`[[x]] @a2020 #b $y$`"));
    let DocumentElement::CodeBlock {
        text,
        language,
        tokens,
    } = &d.elements[0]
    else {
        panic!()
    };
    assert_eq!(text, code);
    assert_eq!(language.as_deref(), Some("rust"));
    let all: usize = tokens.iter().map(|t| t.0).sum();
    assert_eq!(all, code.chars().count());
    assert_eq!(runs(&d, 1).len(), 1);
    assert!(d.citations.is_empty());
}

#[test]
fn money_is_not_maths() {
    let d = read("It cost $5 and $6, and $x^2$ is maths.\n\n$$\na+b\n$$\n\nHere: $$c$$");
    let found: Vec<_> = runs(&d, 0)
        .iter()
        .map(|r| (r.text.as_str(), r.formatting.math))
        .collect();
    assert_eq!(
        found,
        [
            ("It cost $5 and $6, and ", false),
            ("$x^2$", true),
            (" is maths.", false)
        ]
    );
    assert!(matches!(&d.elements[1], DocumentElement::Equation { latex, .. } if latex == "a+b"));
    assert!(matches!(&d.elements[3], DocumentElement::Equation { latex, .. } if latex == "c"));
}

#[test]
fn single_line_breaks() {
    // Lines wrapped at a column are joined, with no space in Chinese.
    let wrapped = "Sand is carried along the shore by waves that\nmeet it at an angle, and it is lost where the\ncoast turns.";
    assert_eq!(drawn(&read(wrapped), 200), [wrapped.replace('\n', " ")]);
    let wrapped =
        "板块运动的驱动力主要来自俯冲板片的下拉作用以及\n洋中脊的推力，而地幔对流的作用仍有争议。";
    assert_eq!(drawn(&read(wrapped), 200), [wrapped.replace('\n', "")]);
    // Lines that are not wrapped stay, and so do those of a list of facts.
    let chat = "[2024-05-04 12:51] Li: 也博，我的问题主要就是从 gplates 里面可以导出 active 的俯冲带\n[2024-05-04 12:53] Me: ok\n[2024-05-04 12:53] Li:\n您先忙";
    assert_eq!(drawn(&read(chat), 200), chat.lines().collect::<Vec<_>>());
    let facts = format!(
        "{}\n\n**Status:** a draft that goes on for a while, and longer\n**Date:** today",
        wrapped
    );
    assert_eq!(
        drawn(&read(&facts), 200)[2..],
        [
            "Status: a draft that goes on for a while, and longer",
            "Date: today"
        ]
    );
    assert_eq!(show("one  \ntwo<br>three"), ["one", "two", "three"]);
    let vault = Folder::new("md_breaks", &[".obsidian/app.json", "n.md"]);
    let d = parse("one\ntwo", &vault.0.join("n.md"));
    assert_eq!(drawn(&d, 60), ["one", "two"]);
}

#[test]
fn footnotes_are_notes() {
    let d = read("Text[^b] and[^a].\n\n[^a]: About a\n[^b]: About b\n\n    second");
    assert_eq!(d.notes.len(), 2);
    assert_eq!(d.notes[0].text, "About b\nsecond");
    let first = run(&d, 0, "¹");
    assert_eq!(first.meta.note, Some(0));
    let inline = read("Text^[an aside].");
    assert_eq!(inline.notes[0].text, "an aside");
}

#[test]
fn citations_tags_and_handles() {
    let d = read(
        "See [@smith2020, p. 4; @Lee_Plume2019] and @jones2018. Not @someone, a@b2.com or [x@y2].",
    );
    let keys: Vec<Vec<&str>> = d
        .citations
        .iter()
        .map(|c| {
            c.items
                .iter()
                .filter_map(|i| i.citekey.as_deref())
                .collect()
        })
        .collect();
    assert_eq!(
        keys,
        [vec!["smith2020", "Lee_Plume2019"], vec!["jones2018"]]
    );
    assert_eq!(d.citations[0].text, "[@smith2020, p. 4; @Lee_Plume2019]");
    assert_eq!(run(&d, 0, "@jones2018").meta.citation, Some(1));
    let d = read("Text #dune/sand and #2020 and (#板块) a#b");
    let tags: Vec<&str> = runs(&d, 0)
        .iter()
        .filter(|r| r.formatting.tag)
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(tags, ["#dune/sand", "#板块"]);
    let link = run(&d, 0, "#dune/sand").meta.link.as_deref();
    assert_eq!(link, Some("tag:dune/sand"));
}

#[test]
fn links_lead_to_files() {
    let dir = Folder::new("md_links", &["n.md", "other note.md", ".obsidian/app.json"]);
    let d = parse(
        "[[other note#Part|that]] [[gone]] [a](other%20note.md) [b](https://x.org) [c](#top) [](other%20note.md)\n\nEnd ^here",
        &dir.0.join("n.md"),
    );
    let other = dir.0.join("other note.md").display().to_string();
    let link = |text| run(&d, 0, text).meta.link.clone().unwrap();
    assert_eq!(link("that"), format!("{other}#Part"));
    assert_eq!(link("gone"), "missing:gone");
    assert_eq!(link("a"), other);
    assert_eq!(link("b"), "https://x.org");
    assert_eq!(link("c"), "#top");
    assert_eq!(d.extra.places["here"], (1, 0));
    assert_eq!(runs(&d, 1)[0].text, "End");
}

#[test]
#[cfg(unix)]
fn paths_are_links_as_they_stand() {
    let files = ["n.md", "a_b_c.html", "x y.md", "end).md"];
    let dir = Folder::new("md_paths", &files);
    let at = dir.0.display().to_string();
    let links = |text: &str| -> Vec<(String, String)> {
        let d = parse(text, &dir.0.join("n.md"));
        let runs = runs(&d, 0).iter();
        runs.filter_map(|r| Some((r.text.clone(), r.meta.link.clone()?)))
            .collect()
    };
    let link = |text: String, to: String| vec![(text, to)];
    let html = format!("{at}/a_b_c.html");

    // In a sentence, by itself, in brackets, after Chinese.
    for (before, after) in [("see ", ". Then"), ("", ""), ("(", ")"), ("见", "，好")] {
        for scheme in ["file://", ""] {
            let path = format!("{scheme}{html}");
            assert_eq!(
                links(&format!("{before}{path}{after}")),
                link(path, html.clone())
            );
        }
    }
    // A space as an address has it, and in code; a line; a bracket of its own.
    let spaced = format!("{at}/x y.md");
    let address = format!("file://{at}/x%20y.md");
    assert_eq!(links(&address), link(address.clone(), spaced.clone()));
    let code = format!("`{spaced}`");
    assert_eq!(links(&code), link(spaced.clone(), spaced));
    let line = format!("{html}:10:3");
    assert_eq!(links(&format!("at {line},")), link(line, html.clone()));
    let bracket = format!("{at}/end).md");
    assert_eq!(links(&bracket), link(bracket.clone(), bracket));
    // A file that is gone: an address says so, a path is only words.
    assert_eq!(
        links("file:///no/such.html."),
        link(
            "file:///no/such.html".into(),
            "missing:/no/such.html".into()
        )
    );
    for words in [
        "/no/such.html",
        "/help and /usr",
        "and/or",
        "`/usr`",
        "~/",
        "a//b",
    ] {
        assert_eq!(links(words), [], "{words}");
    }
    // Links stay what they are, and tags beside a path are tags.
    assert_eq!(links("https://x.org/usr/bin")[0].1, "https://x.org/usr/bin");
    let d = parse(&format!("{html} #tag"), &dir.0.join("n.md"));
    assert!(run(&d, 0, "#tag").formatting.tag);
}

#[test]
fn pictures_stand_by_themselves() {
    let dir = Folder::new(
        "md_pictures",
        &["n.md", "img/a b.png", ".obsidian/app.json"],
    );
    let d = parse(
        "Before ![A map|300](img/a%20b.png) after\n\n![[a b.png]]\n\n![gone](no.png)\n\n![web](https://x.org/a.png)\n\n![[paper.pdf]]",
        &dir.0.join("n.md"),
    );
    let picture = |i: usize| match &d.elements[i] {
        DocumentElement::Image {
            description,
            width,
            image_path,
            ..
        } => (description.clone(), *width, image_path.clone()),
        other => panic!("{other:?}"),
    };
    let file = Some(dir.0.join("img/a b.png"));
    assert_eq!(picture(1), ("A map".into(), Some(300), file.clone()));
    assert_eq!(runs(&d, 2)[0].text, "after");
    assert_eq!(picture(3), ("a b.png".into(), None, file));
    assert!(runs(&d, 4)[0].text.contains("no such file"));
    assert_eq!(
        runs(&d, 5)[0].meta.link.as_deref(),
        Some("https://x.org/a.png")
    );
    assert_eq!(runs(&d, 6)[0].text, "paper.pdf (no such file: paper.pdf)");
}

#[test]
fn table_cells_keep_links_and_alignment() {
    let d = read("| a | b | c |\n|:-:|--:|---|\n| **x** y | [l](https://x.org) | 3 |");
    let DocumentElement::Table { table } = &d.elements[0] else {
        panic!()
    };
    let row = &table.rows[0];
    assert_eq!(row[0].content, "x y");
    assert!(row[0].runs()[0].formatting.bold);
    assert_eq!(row[0].alignment, TextAlignment::Center);
    assert_eq!(row[1].alignment, TextAlignment::Right);
    assert_eq!(row[2].alignment, TextAlignment::Left);
    assert_eq!(row[1].runs()[0].meta.link.as_deref(), Some("https://x.org"));
}

#[test]
fn html_people_write() {
    assert_eq!(
        show("<h1 align=\"center\">Title</h1>\n<p align=\"center\">\n  <b>Bold</b> words &amp; more\n</p>\n\n<!-- hidden -->\n\n%%\nhidden\n%%\n\nEnd %%gone%%"),
        ["Title", &"─".repeat(60), "", "Bold words & more", "", "End"]
    );
    assert_eq!(
        show("<details>\n<summary>More</summary>\n\nInside **here**\n\n</details>\n\nAfter"),
        ["▸ More  ⋯ 2 lines", "", "After"]
    );
    // Never closed, or closed twice.
    assert_eq!(show("<details open>\n\nInside"), ["▾ Details", "Inside"]);
    assert_eq!(show("</details>\n\nText"), ["Text"]);
}

#[test]
fn files_as_they_come() {
    assert!(show("").len() <= 1);
    assert_eq!(
        show("\u{feff}# Top\r\n\r\none\r\ntwo\r\n"),
        ["Top", &"─".repeat(60), "", "one", "two"]
    );
    for odd in [
        "- ",
        "1.",
        "> ",
        "```",
        "|a|\n|-|",
        "[[",
        "[[]]",
        "![[]]",
        "[](",
        "[]()",
        "![]()",
        "$$",
        "%%",
        "==",
        "[^1]",
        "[^1]: x",
        "> [!]",
        "> [!note",
        "<",
        "<details",
        "- [ ]",
        "^a",
        "@",
        "[@]",
        "#",
        "- ```\n  x",
        "* * *\n- \n  - \n    - x",
        "\u{0}a\tb",
    ] {
        for width in [1, 2, 7, 40] {
            drawn(&read(odd), width);
        }
    }
}

#[test]
fn deep_nesting_is_shown_at_any_width() {
    let text = format!("{}deep", "> ".repeat(60));
    for width in [1, 10, 40, 200] {
        let all = drawn(&read(&text), width).concat();
        assert!(all.replace(['│', ' '], "").ends_with("deep"), "{width}");
    }
    let list: String = (0..60)
        .map(|i| format!("{}- item\n", "  ".repeat(i)))
        .collect();
    drawn(&read(&list), 30);
}

#[test]
fn bytes_that_are_no_text() {
    let dir = Folder::new("md_bytes", &["n.md"]);
    let path = dir.0.join("n.md");
    std::fs::write(&path, b"caf\xe9 ok").unwrap();
    let d = load(&path, ImageOptions::default()).unwrap();
    assert!(d.extra.notice.is_some());
    assert_eq!(drawn(&d, 40), ["caf\u{fffd} ok"]);
}

#[test]
fn one_tilde_strikes_nothing() {
    let d = read("depth 5~10 km and 20~30 km, ~~gone~~ and ~so~");
    let text: String = runs(&d, 0).iter().map(|r| r.text.as_str()).collect();
    assert_eq!(text, "depth 5~10 km and 20~30 km, gone and ~so~");
    assert!(run(&d, 0, "gone").formatting.strikethrough);
}

fn said(text: &str) -> String {
    runs(&read(text), 0).iter().map(|r| &*r.text).collect()
}

#[test]
fn small_characters_as_pandoc_writes_them() {
    assert_eq!(said("H~2~O, (CH~3~)~2~ and V~max~"), "H₂O, (CH₃)₂ and Vₘₐₓ");
    assert_eq!(
        said("10^-3^ m, ^40^Ar/^39^Ar, x^2^"),
        "10⁻³ m, ⁴⁰Ar/³⁹Ar, x²"
    );
    assert_eq!(said("A. Name^1,2^, B. Name^3^"), "A. Name¹,², B. Name³");
    // Nothing small is meant, or there is no such character.
    for text in [
        "5~10~15 km",
        "2^10^5",
        "a^b and c^d",
        "V~low~",
        "x^Q^",
        "x^1,^",
    ] {
        assert_eq!(said(text), text);
    }
    assert_eq!(said("`H~2~O x^2^`"), "H~2~O x^2^");
}

#[test]
fn emoji_by_their_names() {
    assert_eq!(said("A :tomato: and :+1:."), "A 🍅 and 👍.");
    assert_eq!(said("[:book: Guide](https://x.org)"), "📖 Guide");
    for text in ["at 10:30:45", "ratio 1:100:5", ":no_such_thing:", "a::b"] {
        assert_eq!(said(text), text);
    }
    assert_eq!(said("`:tomato:`"), ":tomato:");
}

#[test]
fn fields_have_a_key_that_stands_out() {
    let d = read("status:: growing\nup:: [x](https://x.org)\n\n- due:: Friday\n\nIt is [seen:: twice] here. **Mood**:: good");
    assert_eq!(show("status:: growing")[0], "status: growing");
    assert!(run(&d, 0, "status").formatting.bold);
    assert!(run(&d, 0, "up").formatting.bold);
    assert!(run(&d, 0, "x").meta.link.is_some());
    assert!(run(&d, 1, "due").formatting.bold);
    assert!(run(&d, 2, "seen").formatting.bold);
    let text: String = runs(&d, 2).iter().map(|r| &*r.text).collect();
    assert_eq!(text, "It is [seen: twice] here. Mood: good");
    for text in ["use std::fmt here", "a, b:: c", "see std::fs."] {
        assert_eq!(said(text), text);
    }
}

#[test]
fn html_tables_are_tables() {
    let table = |d: &Document, i: usize| match &d.elements[i] {
        DocumentElement::Table { table } => table.clone(),
        other => panic!("{other:?}"),
    };
    let content =
        |row: &Vec<TableCell>| -> Vec<String> { row.iter().map(|c| c.content.clone()).collect() };
    let d = read(
        "<table>\n<caption>Peas</caption>\n<thead><tr><th>Plot</th><th align=\"right\">Yield</th></tr></thead>\n\
         <tr><td><b>A</b><br>north</td><td>1 &lt; 2</td></tr>\n<tr><td><a href=\"https://x.org\">B</a></td></tr>\n</table>\n\nAfter",
    );
    assert_eq!(runs(&d, 0)[0].text, "Peas");
    let t = table(&d, 1);
    assert_eq!(content(&t.headers), ["Plot", "Yield"]);
    assert_eq!(content(&t.rows[0]), ["A\nnorth", "1 < 2"]);
    assert_eq!(content(&t.rows[1]), ["B", ""]);
    assert!(t.rows[0][0].runs()[0].formatting.bold);
    let link = &t.rows[1][0].runs()[0].meta.link;
    assert_eq!(link.as_deref(), Some("https://x.org"));
    assert_eq!(runs(&d, 2)[0].text, "After");

    // Cells over several rows and columns, and no headers.
    let d = read("<table><tr><td rowspan=2>a</td><td colspan=2>b</td></tr><tr><td>c</td><td>d</td></tr></table>");
    let t = table(&d, 0);
    assert!(t.headers.is_empty());
    assert_eq!(content(&t.rows[0]), ["a", "b", ""]);
    assert_eq!(content(&t.rows[1]), ["", "c", "d"]);
    assert_eq!((t.rows[0][1].across, t.rows[1][0].joins_above), (1, true));

    // Blank lines let Markdown into the cells.
    let d = read("<table>\n<tr>\n<td>\n\nSome **bold**\n\n- one\n- two\n\n</td>\n<td>x</td>\n</tr>\n</table>\n\nAfter");
    let t = table(&d, 0);
    assert_eq!(content(&t.rows[0]), ["Some bold\none\ntwo", "x"]);
    assert_eq!(runs(&d, 1)[0].text, "After");

    // Never closed, empty, or in one another.
    assert_eq!(show("<table><tr><td>a\n\nAfter").last().unwrap(), "After");
    assert_eq!(show("<table></table>\n\nAfter"), ["After"]);
    let d = read(
        "<table><tr><td>a<table><tr><td>b</td><td>c</td></tr></table></td><td>d</td></tr></table>",
    );
    assert_eq!(content(&table(&d, 0).rows[0]), ["a\nb  c", "d"]);
    for odd in [
        "<td>a</td>",
        "<table><td colspan=99999 rowspan=99999>a<td>b<tr><td>c",
        "<table><tr></tr></table>",
        "</table>",
    ] {
        show(odd);
    }
}

#[test]
fn notes_in_notes() {
    let dir = Folder::new(
        "md_embed",
        &[".obsidian/app.json", "n.md", "sub/Other note.md"],
    );
    let other = "---\ntitle: x\n---\n# Top\n\nFirst[^1]. ^one\n\n## Part *two*\n\nSee [[#Top]] and [[n]].\n\n\
                 - item ^two\n- more\n\n### Below\n\nDeep.\n\n## Last\n\nEnd.\n\n[^1]: Told.\n";
    let path = dir.0.join("sub").join("Other note.md");
    std::fs::write(&path, other).unwrap();
    let at = dir.0.join("n.md");
    let read = |text: &str| {
        std::fs::write(&at, text).unwrap();
        parse(text, &at)
    };
    let show = |text: &str| drawn(&read(text), 60);

    let d = read("Mine[^1].\n\n![[other note]]\n\n# After\n\n[^1]: My own.");
    let lines = drawn(&d, 60);
    assert_eq!(lines[2..6], ["▎ ▾ Other note", "▎ Top", "▎", "▎ First²."]);
    assert!(lines.iter().all(|l| !l.contains("title")), "{lines:?}");
    let notes: Vec<_> = d.notes.iter().map(|n| (n.number, &*n.text)).collect();
    assert_eq!(notes, [(1, "My own."), (2, "Told.")]);
    // Its headings are none of this note's, and its links are its own.
    let headings = d
        .elements
        .iter()
        .filter(|e| matches!(e, DocumentElement::Heading { .. }));
    assert_eq!(headings.count(), 1);
    let links: Vec<String> = d
        .elements
        .iter()
        .filter_map(|e| match e {
            DocumentElement::Paragraph { runs } => Some(runs),
            _ => None,
        })
        .flatten()
        .filter_map(|r| r.meta.link.clone())
        .collect();
    assert_eq!(
        links,
        [format!("{}#Top", path.display()), at.display().to_string()]
    );
    let title = &d.extra.titles[&1][0];
    assert_eq!(title.meta.link, Some(path.display().to_string()));

    // A part, a block, a list item, and a name of its own.
    assert_eq!(
        show("![[Other note#Below]]"),
        ["▎ ▾ Other note › Below", "▎ Deep."]
    );
    assert_eq!(show("![[Other note#Part two]]").last().unwrap(), "▎ Deep.");
    assert_eq!(
        show("![[Other note#^one]]"),
        ["▎ ▾ Other note › one", "▎ First¹."]
    );
    assert_eq!(
        show("![[Other note#^two|A name]]"),
        ["▎ ▾ A name", "▎ item"]
    );
    assert_eq!(
        show("![](sub/Other%20note.md#last)"),
        ["▎ ▾ Other note › last", "▎ End."]
    );
    assert_eq!(show("- x ![[Other note#Last]]").last().unwrap(), "  ▎ End.");
    // What is not there is a link, and so is one in a table.
    assert_eq!(show("![[Other note#Nowhere]]"), ["Other note › Nowhere"]);
    assert_eq!(show("![[gone]]"), ["gone"]);
    let d = read("| a |\n|---|\n| ![[Other note]] |");
    assert!(matches!(d.elements[..], [DocumentElement::Table { .. }]));

    // Notes that show each other, or themselves, end.
    std::fs::write(&path, "Again ![[n]]").unwrap();
    let round = show("![[Other note]] ![[#Part]]\n\n# Part\n\nx ![[#Part]]");
    assert!(round.len() < 30, "{round:?}");
    std::fs::write(&path, "![[Other note]] ![[n]]\n".repeat(300)).unwrap();
    show(&"![[Other note]]\n\n".repeat(300));
}

#[test]
fn titles_and_notes_keep_their_links() {
    let d = read(
        "# See [w](https://x.org) @smith2020\n\n> [!note] On [y](https://y.org)\n> body\n\nText[^1]\n\n[^1]: A [paper](https://doi.org/1)\n\n    - item one\n    - item two\n\n    ```\n    code line\n    ```\n",
    );
    let full = super::super::view::with_notes(d.clone());
    let l = DocLayout::build(&full, 60, &LayoutOptions::default());
    let all: Vec<String> = l.lines.iter().map(line_text).collect();
    assert_eq!(all[0], "See w @smith2020");
    assert_eq!(
        l.links,
        ["https://x.org", "https://y.org", "https://doi.org/1"]
    );
    assert!(l
        .anchors
        .iter()
        .any(|a| a.kind == crate::layout::AnchorKind::Citation));
    // The anchor covers the link's own words.
    let first = l.anchors[0];
    assert_eq!((first.start.ch, first.end.ch), (4, 4));
    assert_eq!(d.notes[0].text, "A paper\nitem one\nitem two\ncode line");
    assert!(all.iter().any(|t| t == "¹ A paper"), "{all:?}");
}

#[test]
fn tabs_take_room() {
    let d = read("a\tb\n\n```go\n\tx\n  \ty\n```");
    assert_eq!(drawn(&d, 40), ["a b", "", "go", "    x", "    y"]);
    let DocumentElement::CodeBlock { text, .. } = &d.elements[1] else {
        panic!()
    };
    assert_eq!(text, "\tx\n  \ty", "copied as it is");
}

#[test]
fn html_titles_keep_their_spaces_and_text() {
    assert_eq!(
        show("<h1>My <b>Great</b> Tool</h1>\n\n<details open><summary>More <i>of</i> it</summary>\n\nx\n\n</details>"),
        ["My Great Tool", &"─".repeat(60), "", "▾ More of it", "x"]
    );
    assert_eq!(show("<h2>\nCut off\n\n</h2>\n\nText")[0], "Cut off");
}

#[test]
fn headings_in_quotes_can_be_named() {
    let d = read("> # Inside\n\nText");
    assert_eq!(d.extra.places["#inside"], (0, 0));
}

#[test]
fn hostile_nesting_does_no_harm() {
    let dir = Folder::new("md_deep", &["n.md"]);
    let path = dir.0.join("n.md");
    let stars = "*_".repeat(3000);
    let lists: String = (0..400)
        .map(|i| format!("{}- x\n", "  ".repeat(i)))
        .collect();
    for text in [
        format!("{}deep", ">".repeat(5000)),
        format!("{stars}deep{}", "_*".repeat(3000)),
        format!("{}deep{}", "[".repeat(5000), "](x)".repeat(5000)),
        format!("{lists}deep"),
        "<details>\n\n".repeat(2000) + "deep",
    ] {
        std::fs::write(&path, text).unwrap();
        let d = load(&path, ImageOptions::default()).unwrap();
        assert!(drawn(&d, 40).len() < 100_000);
        let l = DocLayout::build(&d, 40, &LayoutOptions::default());
        assert!(l.blocks.iter().any(|b| b.text.contains("deep")));
    }
}

/// `cargo test --release --lib -- --ignored large_file --nocapture`
#[test]
#[ignore]
fn reads_a_large_file_quickly() {
    let part = "## Part\n\nSome *words* with [[Methods]] and `code` and $x$ in a paragraph that goes on for a while, [@smith2020].\n\n- a\n- b\n\n```python\ndef f(x):\n    return x + 1\n```\n\n| a | b |\n|---|---|\n| 1 | two words |\n\n";
    let text = part.repeat(1_000_000 / part.len() + 1);
    read("```python\nx\n```");
    let time = |name: &str, f: &dyn Fn()| {
        let start = std::time::Instant::now();
        f();
        println!("{name}: {:?}", start.elapsed());
        start.elapsed()
    };
    time("comrak", &|| {
        let arena = Arena::new();
        parse_document(&arena, &text, &options());
    });
    time("without code", &|| drop(read(&text.replace("```", "~"))));
    let d = read(&text);
    time("layout", &|| {
        DocLayout::build(&d, 100, &LayoutOptions::default());
    });
    let all = time("read", &|| drop(read(&text)));
    assert!(all.as_millis() < 300);
}

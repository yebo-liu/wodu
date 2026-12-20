//! OMML (Office Math Markup Language) to LaTeX.
//!
//! docx-rs drops Word's equations, so the package pass in `prep` cuts each
//! `m:oMath` out of document.xml, converts it here, and leaves a marker at
//! its place.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::maths::symbols::{self, FUNCTIONS};

/// LaTeX for one `<m:oMath>...</m:oMath>` element, and its plain text as a
/// fallback.
pub(crate) fn convert_omml(element: &str) -> (String, String) {
    let math = read(element);
    let mut plain = String::new();
    math.plain(&mut plain);
    let latex = math.inside();
    match latex.trim() {
        "" => (plain.clone(), plain),
        latex => (latex.to_string(), plain),
    }
}

/// An element, with the text in it.
#[derive(Default)]
struct Element {
    name: String,
    /// Its `m:val`.
    value: Option<String>,
    text: String,
    children: Vec<Element>,
}

/// More than any equation has in each other; a broken file might.
const DEEPEST: usize = 200;

fn read(xml: &str) -> Element {
    let mut reader = Reader::from_str(xml);
    let decoder = reader.decoder();
    let start = |e: &BytesStart| Element {
        name: String::from_utf8_lossy(e.name().as_ref()).into_owned(),
        value: e
            .attributes()
            .flatten()
            .find(|a| a.key.as_ref() == b"m:val")
            .and_then(|a| a.decode_and_unescape_value(decoder).ok())
            .map(|value| value.into_owned()),
        ..Element::default()
    };
    let mut open = vec![Element::default()];
    let close = |open: &mut Vec<Element>| {
        if open.len() > 1 {
            let done = open.pop().unwrap_or_default();
            if let Some(parent) = open.last_mut() {
                parent.children.push(done);
            }
        }
    };
    let mut skipped = 0;
    loop {
        match reader.read_event() {
            Ok(Event::Start(_)) if skipped > 0 || open.len() > DEEPEST => skipped += 1,
            Ok(Event::End(_)) if skipped > 0 => skipped -= 1,
            Ok(Event::Start(e)) => open.push(start(&e)),
            Ok(Event::Empty(e)) => {
                if let Some(parent) = open.last_mut() {
                    parent.children.push(start(&e));
                }
            }
            Ok(Event::End(_)) => close(&mut open),
            Ok(Event::Text(t)) => {
                if let Some(parent) = open.last_mut().filter(|e| e.name == "m:t") {
                    parent.text.push_str(&t.unescape().unwrap_or_default());
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    while open.len() > 1 {
        close(&mut open);
    }
    open.remove(0)
}

impl Element {
    fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    /// Property `name` of it, such as the `m:chr` in its `m:accPr`.
    fn property(&self, name: &str) -> Option<&str> {
        let properties = self.child(&format!("{}Pr", self.name))?;
        Some(properties.child(name)?.value.as_deref().unwrap_or(""))
    }

    fn plain(&self, out: &mut String) {
        out.push_str(&self.text);
        self.children.iter().for_each(|c| c.plain(out));
    }

    /// The LaTeX of what is in it.
    fn inside(&self) -> String {
        self.children.iter().map(Element::latex).collect()
    }

    /// The LaTeX of its part `name`; "" when it has none.
    fn part(&self, name: &str) -> String {
        let part = self.child(name).map(Element::inside).unwrap_or_default();
        part.trim().to_string()
    }

    fn latex(&self) -> String {
        match self.name.as_str() {
            "m:r" => self.run(),
            "m:sSup" => format!("{}^{{{}}}", self.base(), self.part("m:sup")),
            "m:sSub" => format!("{}_{{{}}}", self.base(), self.part("m:sub")),
            "m:sSubSup" => format!(
                "{}_{{{}}}^{{{}}}",
                self.base(),
                self.part("m:sub"),
                self.part("m:sup")
            ),
            "m:sPre" => format!(
                "{{}}_{{{}}}^{{{}}}{}",
                self.part("m:sub"),
                self.part("m:sup"),
                self.part("m:e")
            ),
            "m:d" => self.fence(),
            "m:f" => {
                let (a, b) = (self.part("m:num"), self.part("m:den"));
                match self.property("m:type") {
                    Some("noBar") => format!("\\binom{{{a}}}{{{b}}}"),
                    Some("lin") => format!("{{{a}}}/{{{b}}}"),
                    _ => format!("\\frac{{{a}}}{{{b}}}"),
                }
            }
            "m:func" => {
                let name = self.child("m:fName").map(named).unwrap_or_default();
                format!("{name} {}", self.part("m:e"))
            }
            "m:limLow" | "m:limUpp" => {
                let (base, limit) = (self.part("m:e"), self.part("m:lim"));
                let function = base.starts_with(|c: char| c.is_ascii_alphabetic());
                let sign = if self.name == "m:limLow" { '_' } else { '^' };
                match function && FUNCTIONS.contains(&base.as_str()) {
                    true => format!("\\{base}{sign}{{{limit}}}"),
                    false if sign == '_' => format!("\\underset{{{limit}}}{{{base}}}"),
                    false => format!("\\overset{{{limit}}}{{{base}}}"),
                }
            }
            "m:rad" => match self.part("m:deg").as_str() {
                "" | "2" => format!("\\sqrt{{{}}}", self.part("m:e")),
                degree => format!("\\sqrt[{degree}]{{{}}}", self.part("m:e")),
            },
            "m:nary" => self.sum(),
            "m:acc" => {
                let of = self.part("m:e");
                let command = match self.property("m:chr") {
                    None | Some("\u{302}" | "^") => "hat",
                    Some("\u{303}" | "~") => "tilde",
                    Some("\u{304}" | "\u{305}" | "¯") => "bar",
                    Some("\u{20D7}" | "\u{20D1}" | "→") => "vec",
                    Some("\u{307}") => "dot",
                    Some("\u{308}") => "ddot",
                    Some("\u{30C}") => "check",
                    Some("\u{306}") => "breve",
                    Some("\u{301}") => "acute",
                    Some("\u{300}") => "grave",
                    Some(_) => return of,
                };
                format!("\\{command}{{{of}}}")
            }
            "m:bar" => {
                let command = match self.property("m:pos") {
                    Some("top") => "overline",
                    _ => "underline",
                };
                format!("\\{command}{{{}}}", self.part("m:e"))
            }
            "m:groupChr" => {
                let of = self.part("m:e");
                match self.property("m:chr") {
                    None | Some("⏟") => format!("\\underbrace{{{of}}}"),
                    Some("⏞") => format!("\\overbrace{{{of}}}"),
                    Some(sign) => match symbols::command(sign.chars().next().unwrap_or(' ')) {
                        Some(sign) => format!("\\overset{{{of}}}{{\\{sign}}}"),
                        None => of,
                    },
                }
            }
            "m:m" => {
                let cells = |row: &Element| {
                    let cells = row.children.iter().filter(|c| c.name == "m:e");
                    let cells: Vec<String> = cells.map(Element::inside).collect();
                    cells.join(" & ")
                };
                let rows = self.children.iter().filter(|c| c.name == "m:mr");
                let rows: Vec<String> = rows.map(cells).collect();
                format!("\\begin{{matrix}}{}\\end{{matrix}}", rows.join(" \\\\ "))
            }
            "m:eqArr" => {
                let rows = self.children.iter().filter(|c| c.name == "m:e");
                // Here "&" is where the rows line up.
                let rows: Vec<String> = rows.map(|e| e.inside().replace("\\&", "&")).collect();
                format!("\\begin{{aligned}}{}\\end{{aligned}}", rows.join(" \\\\ "))
            }
            "m:borderBox" => format!("\\boxed{{{}}}", self.part("m:e")),
            "w:del" | "w:moveFrom" | "w:rPr" => String::new(),
            name if name.starts_with("m:") && name.ends_with("Pr") => String::new(),
            _ => self.inside(),
        }
    }

    /// What has a script. One that has another already goes in a group.
    fn base(&self) -> String {
        let base = self.part("m:e");
        let scripted = self.child("m:e").is_some_and(|e| {
            let last = e.children.iter().rfind(|c| c.name != "m:ctrlPr");
            last.is_some_and(|c| c.name.starts_with("m:s"))
        });
        match scripted || base.is_empty() {
            true => format!("{{{base}}}"),
            false => base,
        }
    }

    fn fence(&self) -> String {
        let parts: Vec<&Element> = self.children.iter().filter(|c| c.name == "m:e").collect();
        let open = self.property("m:begChr").unwrap_or("(");
        let close = self.property("m:endChr").unwrap_or(")");
        // Two numbers over each other bring their own brackets.
        if let ([one], "(", ")") = (&parts[..], open, close) {
            let shown: Vec<&Element> = one
                .children
                .iter()
                .filter(|c| c.name != "m:ctrlPr")
                .collect();
            if let [only] = shown[..] {
                if only.name == "m:f" && only.property("m:type") == Some("noBar") {
                    return only.latex();
                }
            }
        }
        let bracket = |c: &str| match c {
            "" => ".".to_string(),
            "{" | "}" => format!("\\{c}"),
            "‖" | "∥" => "\\|".to_string(),
            c => match c.chars().next().and_then(symbols::command) {
                Some(name) => format!("\\{name} "),
                None => c.to_string(),
            },
        };
        let between = match self.property("m:sepChr") {
            None => "|".to_string(),
            Some(c) => c.chars().map(letter).collect(),
        };
        let parts: Vec<String> = parts.iter().map(|e| e.inside()).collect();
        format!(
            "\\left{}{}\\right{}",
            bracket(open),
            parts.join(&between).trim(),
            bracket(close)
        )
    }

    fn sum(&self) -> String {
        // Word writes the sign down only when it is not an integral.
        let sign = match self.property("m:chr") {
            None => "∫",
            Some(sign) => sign,
        };
        let mut out = match sign.chars().next().and_then(symbols::command) {
            Some(name) => format!("\\{name}"),
            None => sign.to_string(),
        };
        for (part, mark) in [("m:sub", '_'), ("m:sup", '^')] {
            let limit = self.part(part);
            if !limit.is_empty() {
                out.push_str(&format!("{mark}{{{limit}}}"));
            }
        }
        out.push(' ');
        out.push_str(&self.part("m:e"));
        out
    }

    /// A run of text in one style.
    fn run(&self) -> String {
        let text: String = self
            .children
            .iter()
            .filter(|c| c.name != "w:rPr" && c.name != "w:del")
            .map(|c| {
                let mut text = String::new();
                c.plain(&mut text);
                text
            })
            .collect();
        let style = |name: &str| self.child("m:rPr").and_then(|p| p.child(name));
        if style("m:nor").is_some() && text.chars().any(char::is_alphabetic) {
            let text = text.replace(['\\', '{', '}', '$'], "");
            return format!("\\text{{{text}}}");
        }
        let latex = with_functions(&text);
        match style("m:sty").and_then(|s| s.value.as_deref()) {
            _ if !text.chars().any(char::is_alphabetic) => latex,
            Some("b") => format!("\\mathbf{{{}}}", latex.trim()),
            Some("bi") => format!("\\boldsymbol{{{}}}", latex.trim()),
            // Words are upright; single letters often are by mistake.
            Some("p") if word(&text) => match FUNCTIONS.contains(&text.trim()) {
                true => format!("\\{} ", text.trim()),
                false => format!("\\mathrm{{{}}}", latex.trim()),
            },
            _ => latex,
        }
    }
}

/// `text` in LaTeX, "m cos(I)" with a function in it.
fn with_functions(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let end = rest.find(|c: char| !c.is_ascii_alphabetic());
        let (letters, more) = rest.split_at(end.unwrap_or(rest.len()));
        if letters.is_empty() {
            out.push_str(&letter(c));
            rest = &rest[c.len_utf8()..];
            continue;
        }
        match letters.len() > 2 && FUNCTIONS.contains(&letters) {
            true => out.push_str(&format!("\\{letters} ")),
            false => out.push_str(letters),
        }
        rest = more;
    }
    out
}

fn word(text: &str) -> bool {
    let text = text.trim();
    text.len() > 1 && text.chars().all(|c| c.is_ascii_alphabetic())
}

/// The name of a function, as a command.
fn named(name: &Element) -> String {
    let mut plain = String::new();
    name.plain(&mut plain);
    let plain = plain.trim();
    let only_text = name
        .children
        .iter()
        .all(|c| matches!(c.name.as_str(), "m:r" | "m:ctrlPr"));
    match only_text {
        true if FUNCTIONS.contains(&plain) => format!("\\{plain}"),
        true if word(plain) => format!("\\operatorname{{{plain}}}"),
        _ => name.inside().trim().to_string(),
    }
}

/// `c` of Word's text in LaTeX.
fn letter(c: char) -> String {
    match c {
        '\\' => "\\backslash ".into(),
        '{' | '}' | '%' | '&' | '#' | '$' | '_' => format!("\\{c}"),
        '^' => "\\wedge ".into(),
        '\u{a0}' => " ".into(),
        // It does nothing there but mark where a function is applied.
        '\u{2061}' | '\u{200b}' => String::new(),
        c => match symbols::command(c) {
            Some(name) => format!("\\{name} "),
            None => c.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(text: &str) -> String {
        format!("<m:r><w:rPr><w:b/></w:rPr><m:t xml:space=\"preserve\">{text}</m:t></m:r>")
    }

    fn latex(inner: &str) -> String {
        convert_omml(&format!("<m:oMath>{inner}</m:oMath>")).0
    }

    #[test]
    fn structures_in_each_other() {
        let half = |n: &str, d: &str| {
            format!("<m:f><m:fPr><m:ctrlPr/></m:fPr><m:num>{n}</m:num><m:den>{d}</m:den></m:f>")
        };
        let inner = half(&r("a"), &r("b"));
        assert_eq!(
            latex(&format!("{}{}", r("x="), half(&inner, &r("c")))),
            r"x=\frac{\frac{a}{b}}{c}"
        );
        let power =
            |e: &str, sup: &str| format!("<m:sSup><m:e>{e}</m:e><m:sup>{sup}</m:sup></m:sSup>");
        assert_eq!(
            latex(&power(&power(&r("x"), &r("2")), &power(&r("y"), &r("3")))),
            "{x^{2}}^{y^{3}}"
        );
    }

    #[test]
    fn brackets_signs_and_matrices() {
        let fence = |pr: &str, e: &str| format!("<m:d><m:dPr>{pr}</m:dPr>{e}</m:d>");
        let e = |t: &str| format!("<m:e>{t}</m:e>");
        assert_eq!(latex(&fence("", &e(&r("x")))), r"\left(x\right)");
        let square = "<m:begChr m:val=\"[\"/><m:endChr m:val=\"]\"/>";
        let row = |a: &str, b: &str| format!("<m:mr>{}{}</m:mr>", e(&r(a)), e(&r(b)));
        let matrix = format!("<m:m><m:mPr/>{}{}</m:m>", row("a", "b"), row("c", "d"));
        assert_eq!(
            latex(&fence(square, &e(&matrix))),
            r"\left[\begin{matrix}a & b \\ c & d\end{matrix}\right]"
        );
        let brace = "<m:begChr m:val=\"{\"/><m:endChr m:val=\"\"/>";
        let rows = format!(
            "<m:eqArr>{}{}</m:eqArr>",
            e(&r("x&amp;=1")),
            e(&r("y&amp;=2"))
        );
        assert_eq!(
            latex(&fence(brace, &e(&rows))),
            r"\left\{\begin{aligned}x&=1 \\ y&=2\end{aligned}\right."
        );
        // Without a sign of its own it is an integral.
        let limits = format!("<m:sub>{}</m:sub><m:sup/>", r("0"));
        assert_eq!(
            latex(&format!("<m:nary>{limits}{}</m:nary>", e(&r("x")))),
            r"\int_{0} x"
        );
        assert_eq!(
            latex(&format!("<m:acc><m:accPr/>{}</m:acc>", e(&r("ω")))),
            r"\hat{\omega}"
        );
    }

    #[test]
    fn words_vectors_and_functions() {
        let styled =
            |pr: &str, text: &str| format!("<m:r><m:rPr>{pr}</m:rPr><m:t>{text}</m:t></m:r>");
        assert_eq!(latex(&styled("<m:sty m:val=\"b\"/>", "v")), r"\mathbf{v}");
        assert_eq!(latex(&styled("<m:sty m:val=\"p\"/>", "max")), r"\max");
        assert_eq!(
            latex(&styled("<m:sty m:val=\"p\"/>", "crust")),
            r"\mathrm{crust}"
        );
        assert_eq!(latex(&styled("<m:nor/>", "if x")), r"\text{if x}");
        let name = styled("<m:sty m:val=\"p\"/>", "sin");
        assert_eq!(
            latex(&format!(
                "<m:func><m:fName>{name}</m:fName><m:e>{}</m:e></m:func>",
                r("x")
            )),
            r"\sin x"
        );
        assert_eq!(latex(&r("50%")), r"50\%");
        assert_eq!(latex(&r("m cos(I)")), r"m \cos (I)");
    }
}

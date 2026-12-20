//! LaTeX maths as a tree.

use super::symbols::{self, Class};
use super::Look;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Symbol {
        text: String,
        look: Look,
        class: Class,
    },
    Row(Vec<Node>),
    /// Columns asked for, such as by `\quad`.
    Space(usize),
    Fraction(Box<Node>, Box<Node>),
    /// Two numbers over each other, with no line: `\binom`.
    Choose(Box<Node>, Box<Node>),
    Root {
        degree: Option<Box<Node>>,
        of: Box<Node>,
    },
    Script {
        base: Box<Node>,
        sub: Option<Box<Node>>,
        sup: Option<Box<Node>>,
        /// Above and below, not beside, where there is room.
        limits: bool,
    },
    /// Between brackets as tall as what they hold. An empty one is not shown.
    Fence(String, Box<Node>, String),
    Grid {
        rows: Vec<Vec<Node>>,
        kind: Grid,
    },
    /// A mark over each letter, or over all of them.
    Accent(Accent, Box<Node>),
    /// A brace above or below, pointing to what is there.
    Brace {
        of: Box<Node>,
        above: bool,
    },
    Boxed(Box<Node>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grid {
    Matrix,
    /// Columns that start on the left.
    Cases,
    /// Equations lined up at their signs.
    Aligned,
    Centred,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accent {
    /// A combining character, for one letter.
    Mark(char),
    Over,
    Under,
}

/// The tree of `latex`; None when something in it is not known.
pub fn parse(latex: &str) -> Option<Node> {
    parse_in(latex, 0)
}

fn parse_in(latex: &str, depth: usize) -> Option<Node> {
    let mut p = Parser { rest: latex, depth };
    let (mut rows, kind) = p.rows()?;
    if !p.rest.is_empty() {
        return None;
    }
    let one = rows.len() == 1 && rows[0].len() == 1;
    let node = match one {
        true => rows.remove(0).remove(0),
        false => Node::Grid { rows, kind },
    };
    (!node.is_empty()).then_some(node)
}

/// How deep groups may go: no equation goes so far, a broken file might.
const DEEPEST: usize = 60;

struct Parser<'a> {
    rest: &'a str,
    /// How many things it is in.
    depth: usize,
}

fn symbol(text: impl Into<String>, class: Class) -> Node {
    Node::Symbol {
        text: text.into(),
        look: Look::default(),
        class,
    }
}

impl Node {
    pub fn is_empty(&self) -> bool {
        match self {
            Node::Row(nodes) => nodes.iter().all(Node::is_empty),
            Node::Space(_) => true,
            _ => false,
        }
    }

    pub fn class(&self) -> Class {
        match self {
            Node::Symbol { class, .. } => *class,
            Node::Script { base, .. } | Node::Accent(_, base) => base.class(),
            Node::Fraction(..) => Class::Inner,
            Node::Fence(..) => Class::Open,
            Node::Row(nodes) if nodes.len() == 1 => nodes[0].class(),
            _ => Class::Ord,
        }
    }

    /// Change the looks of the letters in it.
    fn restyle(&mut self, change: &dyn Fn(&mut String, &mut Look)) {
        match self {
            Node::Symbol { text, look, class } => {
                if matches!(class, Class::Ord | Class::Func) {
                    change(text, look)
                }
            }
            Node::Row(nodes) => nodes.iter_mut().for_each(|n| n.restyle(change)),
            Node::Space(_) => {}
            Node::Fraction(a, b) | Node::Choose(a, b) => {
                a.restyle(change);
                b.restyle(change);
            }
            Node::Root { degree, of } => {
                degree.iter_mut().for_each(|n| n.restyle(change));
                of.restyle(change);
            }
            Node::Script { base, sub, sup, .. } => {
                base.restyle(change);
                sub.iter_mut()
                    .chain(sup.iter_mut())
                    .for_each(|n| n.restyle(change));
            }
            Node::Grid { rows, .. } => {
                for n in rows.iter_mut().flatten() {
                    n.restyle(change);
                }
            }
            Node::Fence(_, n, _)
            | Node::Accent(_, n)
            | Node::Brace { of: n, .. }
            | Node::Boxed(n) => n.restyle(change),
        }
    }
}

impl Parser<'_> {
    fn skip_space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn eat(&mut self, text: &str) -> bool {
        self.skip_space();
        match self.rest.strip_prefix(text) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn next(&mut self) -> Option<char> {
        let c = self.rest.chars().next()?;
        self.rest = &self.rest[c.len_utf8()..];
        Some(c)
    }

    /// The name of a command, its `\` read: letters, or one other character.
    fn name(&mut self) -> Option<String> {
        let letters = self
            .rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(self.rest.len());
        if letters == 0 {
            return self.next().map(String::from);
        }
        let name = self.rest[..letters].to_string();
        self.rest = &self.rest[letters..];
        Some(name)
    }

    /// What is in the braces that follow, as it is written.
    fn verbatim(&mut self) -> Option<String> {
        if !self.eat("{") {
            return None;
        }
        let mut depth = 1;
        for (i, c) in self.rest.char_indices() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                let text = self.rest[..i].to_string();
                self.rest = &self.rest[i + 1..];
                return Some(text);
            }
        }
        None
    }

    /// Rows up to the end of what they are in: cells between `&`, rows
    /// between `\\`.
    fn rows(&mut self) -> Option<(Vec<Vec<Node>>, Grid)> {
        let mut rows = vec![Vec::new()];
        loop {
            let cell = self.row()?;
            rows.last_mut()?.push(cell);
            if self.eat("&") {
                continue;
            }
            if self.eat("\\\\") {
                // The space asked for below the row.
                if self.rest.starts_with('[') {
                    self.rest = &self.rest[self.rest.find(']')? + 1..];
                }
                rows.push(Vec::new());
                continue;
            }
            break;
        }
        if rows.len() > 1 && rows.last()?.iter().all(Node::is_empty) {
            rows.pop();
        }
        let aligned = rows.iter().any(|row| row.len() > 1);
        Some((
            rows,
            if aligned {
                Grid::Aligned
            } else {
                Grid::Centred
            },
        ))
    }

    /// Up to the end of a group, a cell or everything.
    fn row(&mut self) -> Option<Node> {
        let mut nodes: Vec<Node> = Vec::new();
        loop {
            self.skip_space();
            let ends = ["}", "&", "\\\\", "\\right", "\\end"];
            let at_end = ends.iter().any(|end| match self.rest.strip_prefix(end) {
                // `\rightarrow` is not the end of a bracket.
                Some(rest) if end.len() > 2 => !rest.starts_with(|c: char| c.is_alphabetic()),
                Some(_) => true,
                None => false,
            });
            if self.rest.is_empty() || at_end {
                break;
            }
            let c = self.rest.chars().next()?;
            match c {
                '^' | '_' => {
                    self.next();
                    let script = self.argument()?;
                    attach(&mut nodes, script, c == '^');
                }
                '\'' => {
                    let mut primes = String::new();
                    while self.eat("'") {
                        primes.push('′');
                    }
                    attach(&mut nodes, symbol(primes, Class::Ord), true);
                }
                _ => nodes.push(self.node()?),
            }
        }
        Some(match nodes.len() {
            1 => nodes.remove(0),
            _ => Node::Row(nodes),
        })
    }

    /// What a command or a script takes: a group, or one thing.
    fn argument(&mut self) -> Option<Node> {
        self.skip_space();
        if self.rest.starts_with(['}', '&', '^', '_']) {
            return None;
        }
        self.node()
    }

    fn boxed(&mut self) -> Option<Box<Node>> {
        self.argument().map(Box::new)
    }

    fn group(&mut self) -> Option<Node> {
        let (mut rows, _) = self.rows()?;
        let one = rows.len() == 1 && rows[0].len() == 1 && self.eat("}");
        one.then(|| rows.remove(0).remove(0))
    }

    fn node(&mut self) -> Option<Node> {
        if self.depth >= DEEPEST {
            return None;
        }
        self.depth += 1;
        let node = self.thing();
        self.depth -= 1;
        node
    }

    fn thing(&mut self) -> Option<Node> {
        let c = self.next()?;
        let upright = |text: String, class| Some(symbol(text, class));
        match c {
            '\\' => {
                let name = self.name()?;
                self.command(&name)
            }
            '{' => {
                let inner = self.group()?;
                // A group is one thing to what is beside it: {=} and {,}.
                Some(match inner {
                    Node::Symbol { text, look, class } if class != Class::Ord => Node::Symbol {
                        text,
                        look,
                        class: match class {
                            Class::Op | Class::Func => class,
                            _ => Class::Ord,
                        },
                    },
                    inner => inner,
                })
            }
            '0'..='9' => {
                // A number is one thing: 1,000.5.
                let mut number = String::from(c);
                let mut chars = self.rest.char_indices().peekable();
                let mut end = 0;
                while let Some((i, c)) = chars.next() {
                    let joins = matches!(c, '.' | ',')
                        && chars.peek().is_some_and(|(_, c)| c.is_ascii_digit())
                        && (c == '.' || thousands(&self.rest[i + 1..]));
                    if !(c.is_ascii_digit() || joins) {
                        break;
                    }
                    end = i + c.len_utf8();
                }
                number.push_str(&self.rest[..end]);
                self.rest = &self.rest[end..];
                upright(number, Class::Ord)
            }
            '+' => upright("+".into(), Class::Bin),
            '-' | '−' => upright("−".into(), Class::Bin),
            '*' | '∗' => upright("∗".into(), Class::Bin),
            '=' | '<' | '>' | ':' => upright(c.into(), Class::Rel),
            '(' | '[' => upright(c.into(), Class::Open),
            ')' | ']' | '!' => upright(c.into(), Class::Close),
            ',' | ';' => upright(c.into(), Class::Punct),
            '~' => Some(Node::Space(1)),
            '$' | '#' | '%' | '^' | '_' | '}' | '&' => None,
            c if c.is_ascii_alphabetic() => Some(Node::Symbol {
                text: c.into(),
                look: Look {
                    italic: true,
                    bold: false,
                },
                class: Class::Ord,
            }),
            c if c.is_control() => None,
            c => {
                let known = symbols::command(c).and_then(symbols::symbol);
                upright(c.into(), known.map_or(Class::Ord, |(_, class)| class))
            }
        }
    }

    fn command(&mut self, name: &str) -> Option<Node> {
        if let Some((text, class)) = symbols::symbol(name) {
            return Some(symbol(text, class));
        }
        if symbols::FUNCTIONS.contains(&name) {
            let name = match name {
                "limsup" => "lim sup",
                "liminf" => "lim inf",
                name => name,
            };
            return Some(symbol(name, Class::Func));
        }
        Some(match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" => Node::Fraction(self.boxed()?, self.boxed()?),
            "binom" | "dbinom" | "tbinom" => Node::Choose(self.boxed()?, self.boxed()?),
            "sqrt" => {
                let mut degree = None;
                if self.eat("[") {
                    let end = self.rest.find(']')?;
                    degree = Some(Box::new(parse_in(&self.rest[..end], self.depth)?));
                    self.rest = &self.rest[end + 1..];
                }
                let of = self.boxed()?;
                Node::Root { degree, of }
            }

            "mathbf" | "boldsymbol" | "bm" | "pmb" | "mathbfit" => {
                let mut of = self.argument()?;
                let upright = name == "mathbf";
                of.restyle(&|_, look| {
                    look.bold = true;
                    look.italic &= !upright;
                });
                of
            }
            "mathrm" | "mathsf" | "mathtt" | "mathnormal" | "mathit" => {
                let mut of = self.argument()?;
                let italic = matches!(name, "mathit" | "mathnormal");
                let letter = |text: &str| text.starts_with(|c: char| c.is_ascii_alphabetic());
                of.restyle(&|text, look| look.italic = italic && letter(text));
                of
            }
            "mathbb" | "mathcal" | "mathscr" | "mathfrak" => {
                let mut of = self.argument()?;
                of.restyle(&|text, look| {
                    let lettered = |c| symbols::lettered(name, c).unwrap_or(c);
                    *text = text.chars().map(lettered).collect();
                    look.italic = false;
                });
                of
            }
            "operatorname" => {
                self.eat("*");
                let name = self.verbatim()?;
                let plain = name.chars().all(|c| c.is_alphanumeric() || c == ' ');
                return plain.then(|| symbol(name, Class::Func));
            }
            "text" | "textrm" | "mbox" | "textnormal" | "textsf" | "textbf" | "textit" | "emph" => {
                let text = self.verbatim()?;
                if text.contains(['\\', '$', '{']) {
                    return None;
                }
                Node::Symbol {
                    text,
                    look: Look {
                        bold: name == "textbf",
                        italic: matches!(name, "textit" | "emph"),
                    },
                    class: Class::Ord,
                }
            }

            "hat" | "widehat" => self.accent(Accent::Mark('\u{302}'))?,
            "tilde" | "widetilde" => self.accent(Accent::Mark('\u{303}'))?,
            "vec" | "overrightarrow" => self.accent(Accent::Mark('\u{20D7}'))?,
            "dot" => self.accent(Accent::Mark('\u{307}'))?,
            "ddot" => self.accent(Accent::Mark('\u{308}'))?,
            "check" => self.accent(Accent::Mark('\u{30C}'))?,
            "breve" => self.accent(Accent::Mark('\u{306}'))?,
            "acute" => self.accent(Accent::Mark('\u{301}'))?,
            "grave" => self.accent(Accent::Mark('\u{300}'))?,
            "bar" | "overline" => self.accent(Accent::Over)?,
            "underline" => self.accent(Accent::Under)?,

            "left" => {
                let open = self.delimiter()?;
                let (mut rows, _) = self.rows()?;
                if rows.len() != 1 || rows[0].len() != 1 || !self.eat("\\right") {
                    return None;
                }
                let close = self.delimiter()?;
                Node::Fence(open, Box::new(rows.remove(0).remove(0)), close)
            }
            "middle" => symbol(self.delimiter()?, Class::Rel),
            "big" | "Big" | "bigg" | "Bigg" | "bigm" | "Bigm" | "biggm" | "Biggm" => {
                symbol(self.delimiter()?, Class::Ord)
            }
            "bigl" | "Bigl" | "biggl" | "Biggl" => symbol(self.delimiter()?, Class::Open),
            "bigr" | "Bigr" | "biggr" | "Biggr" => symbol(self.delimiter()?, Class::Close),
            "{" => symbol("{", Class::Open),
            "}" => symbol("}", Class::Close),
            "|" => symbol("‖", Class::Ord),
            "%" | "$" | "&" | "#" | "_" => symbol(name, Class::Ord),

            "," | ":" | ";" | " " | ">" | "\n" => Node::Space(1),
            "quad" => Node::Space(2),
            "qquad" => Node::Space(4),
            "hspace" | "vspace" => {
                self.eat("*");
                self.verbatim()?;
                Node::Space(1)
            }
            "!" | "displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle" | "limits"
            | "nolimits" | "nonumber" | "notag" | "allowbreak" => Node::Space(0),
            "label" => {
                self.verbatim()?;
                Node::Space(0)
            }
            "tag" => {
                self.eat("*");
                symbol(format!("    ({})", self.verbatim()?), Class::Ord)
            }
            "color" => {
                self.verbatim()?;
                Node::Space(0)
            }
            "textcolor" => {
                self.verbatim()?;
                self.argument()?
            }

            "overset" | "stackrel" | "underset" => {
                let mark = Some(self.boxed()?);
                let base = self.boxed()?;
                let (sub, sup) = match name {
                    "underset" => (mark, None),
                    _ => (None, mark),
                };
                Node::Script {
                    base,
                    sub,
                    sup,
                    limits: true,
                }
            }
            "underbrace" | "overbrace" => Node::Brace {
                of: self.boxed()?,
                above: name == "overbrace",
            },
            "xrightarrow" | "xleftarrow" => Node::Script {
                sup: Some(self.boxed()?),
                base: Box::new(symbol(
                    if name == "xrightarrow" { "⟶" } else { "⟵" },
                    Class::Rel,
                )),
                sub: None,
                limits: true,
            },
            "boxed" | "fbox" => Node::Boxed(self.boxed()?),
            "not" => {
                let Node::Symbol { text, look, .. } = self.argument()? else {
                    return None;
                };
                let text = match text.as_str() {
                    "=" => "≠".into(),
                    "∈" => "∉".into(),
                    "≡" => "≢".into(),
                    "⊂" => "⊄".into(),
                    text => format!("{text}\u{338}"),
                };
                Node::Symbol {
                    text,
                    look,
                    class: Class::Rel,
                }
            }
            "bmod" => symbol("mod", Class::Bin),
            "pmod" => {
                let of = self.argument()?;
                let inner = Node::Row(vec![symbol("mod", Class::Func), of]);
                let fence = Node::Fence("(".into(), Box::new(inner), ")".into());
                Node::Row(vec![Node::Space(2), fence])
            }
            "substack" => {
                if !self.eat("{") {
                    return None;
                }
                let (rows, kind) = self.rows()?;
                if !self.eat("}") {
                    return None;
                }
                Node::Grid { rows, kind }
            }
            "begin" => self.environment()?,
            _ => return None,
        })
    }

    fn accent(&mut self, accent: Accent) -> Option<Node> {
        Some(Node::Accent(accent, self.boxed()?))
    }

    /// A bracket after `\left` and the like; "" for none.
    fn delimiter(&mut self) -> Option<String> {
        self.skip_space();
        Some(match self.next()? {
            '.' => String::new(),
            '<' => "⟨".into(),
            '>' => "⟩".into(),
            '\\' => match self.name()?.as_str() {
                "{" => "{".into(),
                "}" => "}".into(),
                "|" => "‖".into(),
                name => symbols::symbol(name)?.0.into(),
            },
            c if c.is_alphanumeric() => return None,
            c => c.into(),
        })
    }

    fn environment(&mut self) -> Option<Node> {
        let name = self.verbatim()?;
        let kind = match name.trim_end_matches('*') {
            "matrix" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix"
            | "smallmatrix" => Some(Grid::Matrix),
            "array" => {
                let columns = self.verbatim()?;
                if !columns.chars().all(|c| "lcr ".contains(c)) {
                    return None;
                }
                Some(match columns.contains('c') {
                    true => Grid::Matrix,
                    false => Grid::Cases,
                })
            }
            "cases" => Some(Grid::Cases),
            "aligned" | "align" | "split" | "eqnarray" => Some(Grid::Aligned),
            "gathered" | "gather" | "multline" => Some(Grid::Centred),
            "equation" | "displaymath" => None,
            _ => return None,
        };
        let (mut rows, guess) = self.rows()?;
        if !self.eat("\\end") || self.verbatim()? != name {
            return None;
        }
        let one = rows.len() == 1 && rows[0].len() == 1;
        let grid = match kind {
            None if one => return Some(rows.remove(0).remove(0)),
            kind => Node::Grid {
                rows,
                kind: kind.unwrap_or(guess),
            },
        };
        let (open, close) = match name.as_str() {
            "pmatrix" => ("(", ")"),
            "bmatrix" => ("[", "]"),
            "Bmatrix" => ("{", "}"),
            "vmatrix" => ("|", "|"),
            "Vmatrix" => ("‖", "‖"),
            "cases" => ("{", ""),
            _ => return Some(grid),
        };
        Some(Node::Fence(open.into(), Box::new(grid), close.into()))
    }
}

/// Whether the three digits of a thousand follow a comma, and no more.
fn thousands(rest: &str) -> bool {
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    digits == 3
}

/// Give the last of `nodes` a script.
fn attach(nodes: &mut Vec<Node>, script: Node, above: bool) {
    while matches!(nodes.last(), Some(Node::Space(0))) {
        nodes.pop();
    }
    let base = match nodes.last() {
        None | Some(Node::Space(_)) => Node::Row(Vec::new()),
        Some(_) => nodes.remove(nodes.len() - 1),
    };
    let (base, mut sub, mut sup, limits) = match base {
        // The script that is still missing.
        Node::Script {
            base,
            sub,
            sup,
            limits,
        } if if above { sup.is_none() } else { sub.is_none() } => (base, sub, sup, limits),
        base => {
            let limits = match &base {
                Node::Symbol { text, class, .. } => match class {
                    Class::Op => !"∫∬∭∮".contains(text.as_str()),
                    Class::Func => {
                        symbols::RANGING.contains(&text.as_str()) || text.starts_with("lim ")
                    }
                    _ => false,
                },
                Node::Brace { .. } => true,
                _ => false,
            };
            (Box::new(base), None, None, limits)
        }
    };
    let slot = if above { &mut sup } else { &mut sub };
    *slot = Some(Box::new(script));
    nodes.push(Node::Script {
        base,
        sub,
        sup,
        limits,
    });
}

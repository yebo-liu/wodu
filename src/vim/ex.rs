//! The `:` command line: parsing and completion. Pure: the app runs the result.
//!
//! Command names follow vim's abbreviation rules (`:noh` is `:nohlsearch`) and
//! errors carry vim's numbers. See
//! `docs/superpowers/specs/2026-12-15-vim-plus-design.md`.

/// A parsed command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ex {
    /// `:q[uit][!]`, `:x[it]`, `:exi[t]`, `:wq`: close the tab.
    Quit,
    /// `:qa[ll][!]`, `:quita[ll]`, `:xa[ll]`, `:wqa[ll]`: quit.
    QuitAll,
    /// `:e[dit] {file}`: open a file in a tab.
    Edit(String),
    /// `:{N}`, `:$`
    Line(LineSpec),
    /// `:noh[lsearch]`
    NoHighlight,
    /// `:se[t] {args}`; empty for `:set` alone (show the changed options).
    Set(Vec<SetArg>),
    /// `:marks`
    Marks,
    /// `:delm[arks] {marks}`, ranges expanded (`a-c x` is `a b c x`).
    DelMarks(Vec<char>),
    /// `:delm!`
    DelAllMarks,
    /// `:foldc[lose][!]`; `!` closes every level.
    FoldClose { all: bool },
    /// `:foldo[pen][!]`; `!` opens every level.
    FoldOpen { all: bool },
    /// `:w[rite][!] {file}`; `!` overwrites.
    Write { path: String, force: bool },
    /// `:hi[ghlights][!] [file]`: the reader's highlights as Markdown, to the
    /// clipboard when no file is named.
    Highlights { path: String, force: bool },
    /// `:%y[ank]`
    YankAll,
    /// `:y[ank]`
    YankLine,
    /// `:outline`, `:toc`
    Outline,
    /// `:h[elp]`
    Help,
}

/// The line of `:{N}` (1-based as typed, not clamped) or `:$`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineSpec {
    Number(usize),
    Last,
}

/// One argument of `:set`. Option names are the long names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetArg {
    /// `opt` on a bool option.
    On(String),
    /// `noopt`
    Off(String),
    /// `opt!`, `invopt`
    Toggle(String),
    /// `opt=val`, `opt:val`; the value of a number option is a valid `usize`.
    Assign(String, String),
    /// `opt?`, or `opt` on a number option.
    Query(String),
    /// `all`
    All,
}

/// The type of an option's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptKind {
    Bool,
    Number,
    /// A word, such as `review=final`.
    Text,
}

/// An option `:set` knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionSpec {
    pub name: &'static str,
    /// The short name; the long name again when there is none.
    pub short: &'static str,
    pub kind: OptKind,
}

/// Every option `:set` knows.
pub const OPTIONS: &[OptionSpec] = &[
    opt("scrolloff", "so", OptKind::Number),
    opt("smoothscroll", "sms", OptKind::Bool),
    opt("textwidth", "tw", OptKind::Number),
    opt("images", "images", OptKind::Bool),
    opt("color", "color", OptKind::Bool),
    opt("whichkey", "wk", OptKind::Bool),
    opt("foldlevel", "fdl", OptKind::Number),
    opt("review", "rv", OptKind::Text),
    opt("background", "bg", OptKind::Text),
    opt("number", "nu", OptKind::Bool),
    opt("relativenumber", "rnu", OptKind::Bool),
    opt("latex", "latex", OptKind::Bool),
    opt("diagrams", "dia", OptKind::Bool),
];

const fn opt(name: &'static str, short: &'static str, kind: OptKind) -> OptionSpec {
    OptionSpec { name, short, kind }
}

/// The option with this long or short name.
pub fn option(name: &str) -> Option<&'static OptionSpec> {
    OPTIONS.iter().find(|o| o.name == name || o.short == name)
}

/// What a command name stands for, before its `!` and arguments are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Name {
    Quit,
    QuitAll,
    Edit,
    Nohlsearch,
    Set,
    Marks,
    Delmarks,
    Foldclose,
    Foldopen,
    Write,
    Highlights,
    Yank,
    Outline,
    Help,
}

/// Command names: the full name, the length of its shortest abbreviation,
/// and what it stands for.
const COMMANDS: &[(&str, usize, Name)] = &[
    ("quit", 1, Name::Quit),
    ("qall", 2, Name::QuitAll),
    ("quitall", 5, Name::QuitAll),
    ("xit", 1, Name::Quit),
    ("xall", 2, Name::QuitAll),
    ("exit", 3, Name::Quit),
    ("wq", 2, Name::Quit),
    ("wqall", 3, Name::QuitAll),
    ("edit", 1, Name::Edit),
    ("nohlsearch", 3, Name::Nohlsearch),
    ("set", 2, Name::Set),
    ("marks", 5, Name::Marks),
    ("delmarks", 4, Name::Delmarks),
    ("foldclose", 5, Name::Foldclose),
    ("foldopen", 5, Name::Foldopen),
    ("write", 1, Name::Write),
    ("highlights", 2, Name::Highlights),
    ("yank", 1, Name::Yank),
    ("outline", 7, Name::Outline),
    ("toc", 3, Name::Outline),
    ("help", 1, Name::Help),
];

/// The names [`complete`] offers.
const COMPLETIONS: &[&str] = &[
    "delmarks",
    "edit",
    "foldclose",
    "foldopen",
    "help",
    "highlights",
    "marks",
    "nohlsearch",
    "outline",
    "quit",
    "set",
    "toc",
    "write",
    "yank",
];

/// The command `name` abbreviates, if any.
fn command(name: &str) -> Option<Name> {
    COMMANDS
        .iter()
        .find(|(full, min, _)| name.len() >= *min && full.starts_with(name))
        .map(|&(_, _, cmd)| cmd)
}

/// Parse a command line, without the leading `:`. Surrounding whitespace is
/// ignored. A blank line gives `Err("")`: the app does nothing.
pub fn parse(line: &str) -> Result<Ex, String> {
    let line = line.trim();
    if line.is_empty() {
        return Err(String::new());
    }
    let not_a_command = || format!("E492: Not an editor command: {line}");
    let (whole, rest) = match line.strip_prefix('%') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, line),
    };
    // A range alone goes to its last line.
    if (whole && rest.is_empty()) || rest == "$" {
        return Ok(Ex::Line(LineSpec::Last));
    }
    if !whole && rest.bytes().all(|b| b.is_ascii_digit()) {
        // Too many digits for a usize: past the end, which the app clamps.
        let n = rest.parse().unwrap_or(usize::MAX);
        return Ok(Ex::Line(LineSpec::Number(n)));
    }

    let name_end = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    let cmd = command(&rest[..name_end]).ok_or_else(not_a_command)?;
    let (bang, args) = match rest[name_end..].strip_prefix('!') {
        Some(args) => (true, args.trim()),
        None => (false, rest[name_end..].trim()),
    };
    if whole && cmd != Name::Yank {
        return Err("E481: No range allowed".into());
    }
    let no_bang = || {
        if bang {
            Err(String::from("E477: No ! allowed"))
        } else {
            Ok(())
        }
    };
    let no_args = || match args {
        "" => Ok(()),
        _ => Err(format!("E488: Trailing characters: {args}")),
    };

    match cmd {
        Name::Quit => no_args().map(|_| Ex::Quit),
        Name::QuitAll => no_args().map(|_| Ex::QuitAll),
        Name::Edit if args.is_empty() => Err("E32: No file name".into()),
        Name::Edit => Ok(Ex::Edit(args.to_string())),
        Name::Nohlsearch => no_bang().and(no_args()).map(|_| Ex::NoHighlight),
        Name::Set => {
            no_bang()?;
            let args = args.split_whitespace().map(set_arg);
            args.collect::<Result<_, _>>().map(Ex::Set)
        }
        Name::Marks => no_bang().and(no_args()).map(|_| Ex::Marks),
        Name::Delmarks => match (bang, args.is_empty()) {
            (true, true) => Ok(Ex::DelAllMarks),
            (true, false) => Err("E474: Invalid argument".into()),
            (false, true) => Err("E471: Argument required".into()),
            (false, false) => mark_list(args).map(Ex::DelMarks),
        },
        Name::Foldclose => no_args().map(|_| Ex::FoldClose { all: bang }),
        Name::Foldopen => no_args().map(|_| Ex::FoldOpen { all: bang }),
        Name::Write if args.is_empty() => Err("E32: No file name".into()),
        // `:w !cmd` writes to a shell command in vim; not supported.
        Name::Write if args.starts_with('!') => Err(not_a_command()),
        Name::Write => Ok(Ex::Write {
            path: args.to_string(),
            force: bang,
        }),
        Name::Highlights => Ok(Ex::Highlights {
            path: args.to_string(),
            force: bang,
        }),
        Name::Yank => {
            no_bang().and(no_args())?;
            Ok(if whole { Ex::YankAll } else { Ex::YankLine })
        }
        Name::Outline => no_bang().and(no_args()).map(|_| Ex::Outline),
        // There is one help page, so a topic is ignored.
        Name::Help => no_bang().map(|_| Ex::Help),
    }
}

/// One `:set` argument.
fn set_arg(arg: &str) -> Result<SetArg, String> {
    let unknown = || format!("E518: Unknown option: {arg}");
    let invalid = || format!("E474: Invalid argument: {arg}");
    let bool_only = |opt: &OptionSpec, arg: fn(String) -> SetArg| match opt.kind {
        OptKind::Bool => Ok(arg(opt.name.to_string())),
        OptKind::Number | OptKind::Text => Err(invalid()),
    };

    if arg == "all" {
        return Ok(SetArg::All);
    }
    if let Some((name, value)) = arg.split_once(['=', ':']) {
        let opt = option(name).ok_or_else(unknown)?;
        return match opt.kind {
            OptKind::Bool => Err(invalid()),
            OptKind::Number => match value.parse::<usize>() {
                Ok(n) => Ok(SetArg::Assign(opt.name.to_string(), n.to_string())),
                Err(_) => Err(format!("E521: Number required after =: {arg}")),
            },
            OptKind::Text if value.is_empty() => Err(invalid()),
            OptKind::Text => Ok(SetArg::Assign(opt.name.to_string(), value.to_string())),
        };
    }
    if let Some(name) = arg.strip_suffix('?') {
        let opt = option(name).ok_or_else(unknown)?;
        return Ok(SetArg::Query(opt.name.to_string()));
    }
    if let Some(name) = arg.strip_suffix('!') {
        return bool_only(option(name).ok_or_else(unknown)?, SetArg::Toggle);
    }
    if let Some(opt) = option(arg) {
        return Ok(match opt.kind {
            OptKind::Bool => SetArg::On(opt.name.to_string()),
            OptKind::Number | OptKind::Text => SetArg::Query(opt.name.to_string()),
        });
    }
    if let Some(opt) = arg.strip_prefix("no").and_then(option) {
        return bool_only(opt, SetArg::Off);
    }
    if let Some(opt) = arg.strip_prefix("inv").and_then(option) {
        return bool_only(opt, SetArg::Toggle);
    }
    Err(unknown())
}

/// The marks `:delmarks` names, as vim reads them: letters with optional
/// `x-y` ranges, spaces optional between them. Duplicates dropped.
fn mark_list(args: &str) -> Result<Vec<char>, String> {
    let chars: Vec<char> = args.chars().collect();
    let mut marks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let from = chars[i];
        if from.is_whitespace() {
            i += 1;
            continue;
        }
        let (to, len) = match chars.get(i + 1) {
            Some('-') => (chars.get(i + 2).copied(), 3),
            _ => (Some(from), 1),
        };
        match to {
            Some(to) if from.is_ascii_lowercase() && to.is_ascii_lowercase() && from <= to => {
                for m in from..=to {
                    if !marks.contains(&m) {
                        marks.push(m);
                    }
                }
                i += len;
            }
            _ => {
                let rest: String = chars[i..].iter().collect();
                return Err(format!("E475: Invalid argument: {rest}"));
            }
        }
    }
    Ok(marks)
}

/// Tab completion. Returns whole replacement lines, sorted, for the app to
/// cycle through: command names while the first word is typed, option names
/// (and `no` forms of bool options) for the last word after `:set`. Empty
/// when nothing completes.
pub fn complete(line: &str) -> Vec<String> {
    let line = line.trim_start();
    let Some((cmd, _)) = line.split_once(char::is_whitespace) else {
        return COMPLETIONS
            .iter()
            .filter(|name| name.starts_with(line))
            .map(|name| name.to_string())
            .collect();
    };
    if command(cmd) != Some(Name::Set) {
        return Vec::new();
    }
    let head = line.trim_end_matches(|c: char| !c.is_whitespace());
    let word = &line[head.len()..];
    let mut names = Vec::new();
    for o in OPTIONS {
        if o.name.starts_with(word) || o.short == word {
            names.push(o.name.to_string());
        }
        if o.kind == OptKind::Bool && word.starts_with("no") {
            let name = format!("no{}", o.name);
            if name.starts_with(word) || word == format!("no{}", o.short) {
                names.push(name);
            }
        }
    }
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| format!("{head}{name}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(line: &str) -> Ex {
        parse(line).unwrap_or_else(|e| panic!("{line:?}: {e}"))
    }

    fn err(line: &str) -> String {
        match parse(line) {
            Ok(ex) => panic!("{line:?} parsed as {ex:?}"),
            Err(e) => e,
        }
    }

    fn set(line: &str) -> Vec<SetArg> {
        match ok(line) {
            Ex::Set(args) => args,
            ex => panic!("{line:?} parsed as {ex:?}"),
        }
    }

    fn s(x: &str) -> String {
        x.to_string()
    }

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn quit_forms() {
        for line in [
            "q", "qu", "quit", "q!", "quit!", "x", "xit", "exi", "exit", "wq", "wq!", " q ",
        ] {
            assert_eq!(ok(line), Ex::Quit, "{line}");
        }
        for line in [
            "qa", "qall", "qa!", "quita", "quitall", "xa", "wqa", "wqall",
        ] {
            assert_eq!(ok(line), Ex::QuitAll, "{line}");
        }
        assert_eq!(err("q now"), "E488: Trailing characters: now");
        assert_eq!(err("ex"), "E492: Not an editor command: ex");
    }

    #[test]
    fn edit_takes_the_rest_of_the_line() {
        assert_eq!(ok("e ~/a b.docx"), Ex::Edit(s("~/a b.docx")));
        assert_eq!(ok("edit x"), Ex::Edit(s("x")));
        assert_eq!(err("e"), "E32: No file name");
    }

    #[test]
    fn line_numbers() {
        assert_eq!(ok("42"), Ex::Line(LineSpec::Number(42)));
        assert_eq!(ok(" 7 "), Ex::Line(LineSpec::Number(7)));
        assert_eq!(ok("0"), Ex::Line(LineSpec::Number(0)));
        assert_eq!(ok("$"), Ex::Line(LineSpec::Last));
        assert_eq!(ok("%"), Ex::Line(LineSpec::Last));
        assert_eq!(
            ok("99999999999999999999999999"),
            Ex::Line(LineSpec::Number(usize::MAX))
        );
        assert_eq!(err("42y"), "E492: Not an editor command: 42y");
        assert_eq!(err("4 2"), "E492: Not an editor command: 4 2");
    }

    #[test]
    fn blank_line_does_nothing() {
        assert_eq!(err(""), "");
        assert_eq!(err("   "), "");
    }

    #[test]
    fn nohlsearch() {
        for line in ["noh", "nohl", "nohlsearch"] {
            assert_eq!(ok(line), Ex::NoHighlight, "{line}");
        }
        assert_eq!(err("no"), "E492: Not an editor command: no");
        assert_eq!(
            err("nohlsearchx"),
            "E492: Not an editor command: nohlsearchx"
        );
        assert_eq!(err("noh!"), "E477: No ! allowed");
    }

    #[test]
    fn set_alone_and_all() {
        assert_eq!(set("set"), vec![]);
        assert_eq!(set("se"), vec![]);
        assert_eq!(set("set all"), vec![SetArg::All]);
        assert_eq!(err("s"), "E492: Not an editor command: s");
    }

    #[test]
    fn set_bool_options() {
        assert_eq!(set("set sms"), vec![SetArg::On(s("smoothscroll"))]);
        assert_eq!(set("set smoothscroll"), vec![SetArg::On(s("smoothscroll"))]);
        assert_eq!(set("set nosms"), vec![SetArg::Off(s("smoothscroll"))]);
        assert_eq!(set("set nowhichkey"), vec![SetArg::Off(s("whichkey"))]);
        assert_eq!(set("set sms!"), vec![SetArg::Toggle(s("smoothscroll"))]);
        assert_eq!(set("set invwk"), vec![SetArg::Toggle(s("whichkey"))]);
        assert_eq!(set("set images"), vec![SetArg::On(s("images"))]);
        assert_eq!(set("set color!"), vec![SetArg::Toggle(s("color"))]);
        assert_eq!(set("set sms?"), vec![SetArg::Query(s("smoothscroll"))]);
    }

    #[test]
    fn set_number_options() {
        assert_eq!(set("set so"), vec![SetArg::Query(s("scrolloff"))]);
        assert_eq!(set("set so?"), vec![SetArg::Query(s("scrolloff"))]);
        assert_eq!(
            set("set so=5"),
            vec![SetArg::Assign(s("scrolloff"), s("5"))]
        );
        assert_eq!(
            set("set tw:80"),
            vec![SetArg::Assign(s("textwidth"), s("80"))]
        );
        assert_eq!(
            set("set foldlevel=007"),
            vec![SetArg::Assign(s("foldlevel"), s("7"))]
        );
        assert_eq!(
            set("set fdl=0"),
            vec![SetArg::Assign(s("foldlevel"), s("0"))]
        );
    }

    #[test]
    fn set_several_args() {
        assert_eq!(
            set("se  so=5 nosms   wk tw?"),
            vec![
                SetArg::Assign(s("scrolloff"), s("5")),
                SetArg::Off(s("smoothscroll")),
                SetArg::On(s("whichkey")),
                SetArg::Query(s("textwidth")),
            ]
        );
    }

    #[test]
    fn set_errors() {
        assert_eq!(err("set foo"), "E518: Unknown option: foo");
        assert_eq!(err("set nofoo"), "E518: Unknown option: nofoo");
        assert_eq!(err("set foo?"), "E518: Unknown option: foo?");
        assert_eq!(err("set foo!"), "E518: Unknown option: foo!");
        assert_eq!(err("set foo=1"), "E518: Unknown option: foo=1");
        assert_eq!(err("set so=x"), "E521: Number required after =: so=x");
        assert_eq!(err("set so="), "E521: Number required after =: so=");
        assert_eq!(err("set tw=-1"), "E521: Number required after =: tw=-1");
        assert_eq!(err("set noso"), "E474: Invalid argument: noso");
        assert_eq!(err("set invtw"), "E474: Invalid argument: invtw");
        assert_eq!(err("set so!"), "E474: Invalid argument: so!");
        assert_eq!(err("set sms=1"), "E474: Invalid argument: sms=1");
        // One bad argument fails the whole command.
        assert_eq!(err("set so=5 foo"), "E518: Unknown option: foo");
        assert_eq!(err("set! so"), "E477: No ! allowed");
    }

    #[test]
    fn text_options_take_a_word() {
        assert_eq!(
            parse("set review=final"),
            Ok(Ex::Set(vec![SetArg::Assign(
                "review".into(),
                "final".into()
            )]))
        );
        assert_eq!(
            parse("set rv=original"),
            Ok(Ex::Set(vec![SetArg::Assign(
                "review".into(),
                "original".into()
            )]))
        );
        assert_eq!(
            parse("set rv"),
            Ok(Ex::Set(vec![SetArg::Query("review".into())]))
        );
        assert_eq!(err("set norv"), "E474: Invalid argument: norv");
        assert_eq!(err("set review="), "E474: Invalid argument: review=");
    }

    #[test]
    fn options_by_long_or_short_name() {
        let names: Vec<_> = OPTIONS.iter().map(|o| (o.name, o.short, o.kind)).collect();
        assert_eq!(
            names,
            vec![
                ("scrolloff", "so", OptKind::Number),
                ("smoothscroll", "sms", OptKind::Bool),
                ("textwidth", "tw", OptKind::Number),
                ("images", "images", OptKind::Bool),
                ("color", "color", OptKind::Bool),
                ("whichkey", "wk", OptKind::Bool),
                ("foldlevel", "fdl", OptKind::Number),
                ("review", "rv", OptKind::Text),
                ("background", "bg", OptKind::Text),
                ("number", "nu", OptKind::Bool),
                ("relativenumber", "rnu", OptKind::Bool),
                ("latex", "latex", OptKind::Bool),
                ("diagrams", "dia", OptKind::Bool),
            ]
        );
        for o in OPTIONS {
            assert_eq!(option(o.name), Some(o));
            assert_eq!(option(o.short), Some(o));
        }
        assert_eq!(option("foo"), None);
        assert_eq!(option("scroll"), None);
    }

    #[test]
    fn marks() {
        assert_eq!(ok("marks"), Ex::Marks);
        assert_eq!(err("mark"), "E492: Not an editor command: mark");
        assert_eq!(err("marks a"), "E488: Trailing characters: a");
    }

    #[test]
    fn delmarks() {
        assert_eq!(ok("delm a"), Ex::DelMarks(vec!['a']));
        assert_eq!(ok("delmarks a-c x"), Ex::DelMarks(vec!['a', 'b', 'c', 'x']));
        assert_eq!(ok("delm abc"), Ex::DelMarks(vec!['a', 'b', 'c']));
        assert_eq!(ok("delm a-cx"), Ex::DelMarks(vec!['a', 'b', 'c', 'x']));
        assert_eq!(ok("delm a  b a"), Ex::DelMarks(vec!['a', 'b']));
        assert_eq!(ok("delma c"), Ex::DelMarks(vec!['c']));
        assert_eq!(ok("delm!"), Ex::DelAllMarks);
        assert_eq!(ok("delmarks!"), Ex::DelAllMarks);
        assert_eq!(err("delm"), "E471: Argument required");
        assert_eq!(err("delm! a"), "E474: Invalid argument");
        assert_eq!(err("delm c-a"), "E475: Invalid argument: c-a");
        assert_eq!(err("delm a A"), "E475: Invalid argument: A");
        assert_eq!(err("delm a-"), "E475: Invalid argument: a-");
        assert_eq!(err("delm a-B"), "E475: Invalid argument: a-B");
        assert_eq!(err("del a"), "E492: Not an editor command: del a");
    }

    #[test]
    fn folds() {
        assert_eq!(ok("foldc"), Ex::FoldClose { all: false });
        assert_eq!(ok("foldclose"), Ex::FoldClose { all: false });
        assert_eq!(ok("foldc!"), Ex::FoldClose { all: true });
        assert_eq!(ok("foldo"), Ex::FoldOpen { all: false });
        assert_eq!(ok("foldopen!"), Ex::FoldOpen { all: true });
        assert_eq!(err("fold"), "E492: Not an editor command: fold");
        assert_eq!(err("foldc 2"), "E488: Trailing characters: 2");
    }

    #[test]
    fn write() {
        let w = |path: &str, force| Ex::Write {
            path: s(path),
            force,
        };
        assert_eq!(ok("w out.md"), w("out.md", false));
        assert_eq!(ok("write! out.md"), w("out.md", true));
        assert_eq!(ok("wr ~/x.json"), w("~/x.json", false));
        assert_eq!(ok("w!  my file.txt "), w("my file.txt", true));
        assert_eq!(ok("w!out.csv"), w("out.csv", true));
        assert_eq!(err("w"), "E32: No file name");
        assert_eq!(err("w!"), "E32: No file name");
        assert_eq!(err("write   "), "E32: No file name");
        // Writing to a shell command is not supported.
        assert_eq!(err("w !pbcopy"), "E492: Not an editor command: w !pbcopy");
    }

    #[test]
    fn yank() {
        assert_eq!(ok("y"), Ex::YankLine);
        assert_eq!(ok("yank"), Ex::YankLine);
        assert_eq!(ok("%y"), Ex::YankAll);
        assert_eq!(ok("%yank"), Ex::YankAll);
        assert_eq!(ok("% ya"), Ex::YankAll);
        assert_eq!(err("y!"), "E477: No ! allowed");
        assert_eq!(err("y a"), "E488: Trailing characters: a");
        assert_eq!(err("%q"), "E481: No range allowed");
        assert_eq!(err("%foo"), "E492: Not an editor command: %foo");
    }

    #[test]
    fn outline_and_help() {
        assert_eq!(ok("outline"), Ex::Outline);
        assert_eq!(ok("toc"), Ex::Outline);
        assert_eq!(err("out"), "E492: Not an editor command: out");
        assert_eq!(err("to"), "E492: Not an editor command: to");
        for line in ["h", "he", "help", "help set"] {
            assert_eq!(ok(line), Ex::Help, "{line}");
        }
    }

    #[test]
    fn unknown_commands() {
        assert_eq!(err("foo"), "E492: Not an editor command: foo");
        assert_eq!(err("  foo bar "), "E492: Not an editor command: foo bar");
        assert_eq!(err("s/a/b/"), "E492: Not an editor command: s/a/b/");
        assert_eq!(err("Q"), "E492: Not an editor command: Q");
        assert_eq!(err("!ls"), "E492: Not an editor command: !ls");
    }

    #[test]
    fn every_completed_name_is_a_command() {
        for name in complete("") {
            if let Err(e) = parse(&name) {
                assert!(!e.starts_with("E492"), "{name}: {e}");
            }
        }
    }

    #[test]
    fn complete_command_names() {
        assert_eq!(
            complete(""),
            lines(&[
                "delmarks",
                "edit",
                "foldclose",
                "foldopen",
                "help",
                "highlights",
                "marks",
                "nohlsearch",
                "outline",
                "quit",
                "set",
                "toc",
                "write",
                "yank",
            ])
        );
        assert_eq!(complete("s"), lines(&["set"]));
        assert_eq!(complete("set"), lines(&["set"]));
        assert_eq!(complete("fo"), lines(&["foldclose", "foldopen"]));
        assert_eq!(complete("noh"), lines(&["nohlsearch"]));
        assert_eq!(complete(" q"), lines(&["quit"]));
        assert!(complete("x").is_empty());
        assert!(complete("%y").is_empty());
    }

    #[test]
    fn complete_option_names() {
        assert_eq!(
            complete("set s"),
            lines(&["set scrolloff", "set smoothscroll"])
        );
        assert_eq!(
            complete("se s"),
            lines(&["se scrolloff", "se smoothscroll"])
        );
        assert_eq!(
            complete("set "),
            lines(&[
                "set background",
                "set color",
                "set diagrams",
                "set foldlevel",
                "set images",
                "set latex",
                "set number",
                "set relativenumber",
                "set review",
                "set scrolloff",
                "set smoothscroll",
                "set textwidth",
                "set whichkey",
            ])
        );
        assert_eq!(
            complete("set no"),
            lines(&[
                "set nocolor",
                "set nodiagrams",
                "set noimages",
                "set nolatex",
                "set nonumber",
                "set norelativenumber",
                "set nosmoothscroll",
                "set nowhichkey",
            ])
        );
        assert_eq!(complete("set nos"), lines(&["set nosmoothscroll"]));
        // An exact short name completes to its long name.
        assert_eq!(complete("set so"), lines(&["set scrolloff"]));
        assert_eq!(complete("set nosms"), lines(&["set nosmoothscroll"]));
        assert_eq!(complete("set so=5 w"), lines(&["set so=5 whichkey"]));
        assert_eq!(complete("set  tw"), lines(&["set  textwidth"]));
    }

    #[test]
    fn nothing_to_complete() {
        assert!(complete("set so=").is_empty());
        assert!(complete("set x").is_empty());
        assert!(complete("set noso").is_empty());
        assert!(complete("write fo").is_empty());
        assert!(complete("noh x").is_empty());
        assert!(complete("sets x").is_empty());
    }
}

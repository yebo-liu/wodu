//! What Claude Code keeps of a conversation, one JSON value a line, read as
//! Markdown: each message typed is a heading with the answer below it. An
//! answer is what Claude wrote after its last tool call, as in Claude Code's
//! own focus view; thinking, tools and their output are left out.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use jiff::{tz::TimeZone, Timestamp};
use memchr::memmem;
use serde::Deserialize;
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

/// Longest prompt in a heading, in characters.
const LONGEST_HEADING: usize = 70;
/// Widest bold line taken for a heading, in columns.
const LONGEST_TITLE: usize = 80;

/// What [`Transcript::glance`] reads, in bytes.
const START: u64 = 256 << 10;
const END: u64 = 128 << 10;

/// What Claude Code puts in the user's place: none of it was typed.
const NOT_TYPED: &[&str] = &[
    "<local-command",
    "<bash-",
    "<system-reminder>",
    "Caveat:",
    "[Request interrupted",
];

/// A conversation, read as far as its file has been written.
pub struct Transcript {
    path: PathBuf,
    read_to: u64,
    /// The line each line came after, by their ids. Lines form a tree: a
    /// message sent again, changed, comes after the same line as the first.
    after: HashMap<Id, Option<Id>>,
    /// The last line of the conversation.
    last: Option<Id>,
    named: Option<String>,
    named_by_claude: Option<String>,
    folder: Option<String>,
    /// What Claude Code was started by: `cli`, or `sdk-…` for a program.
    started_by: Option<String>,
    /// Only parts of the file were read.
    glanced: bool,
    turns: Vec<Turn>,
    /// A `/command`, which is a message only when Claude answers it.
    command: Option<Turn>,
}

/// A line's id, shortened.
type Id = u64;

fn id(name: &str) -> Id {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    hasher.finish()
}

/// What places a line among the others.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Place<'a> {
    #[serde(borrow)]
    uuid: Option<Cow<'a, str>>,
    #[serde(borrow)]
    parent_uuid: Option<Cow<'a, str>>,
    /// In place of the parent where the conversation was summarised.
    #[serde(borrow)]
    logical_parent_uuid: Option<Cow<'a, str>>,
    #[serde(borrow, rename = "type")]
    kind: Option<Cow<'a, str>>,
    is_sidechain: Option<bool>,
}

struct Turn {
    /// A line that stays in the conversation as long as this does.
    at: Option<Id>,
    when: Option<Timestamp>,
    prompt: String,
    /// More than one when Claude went on by itself, as it does when work in
    /// the background ends.
    replies: Vec<Reply>,
}

#[derive(Default)]
struct Reply {
    when: Option<Timestamp>,
    /// What was written since the last tool call.
    text: Vec<String>,
}

impl Turn {
    fn new(at: Option<Id>, when: Option<Timestamp>, prompt: String) -> Self {
        let replies = vec![Reply::default()];
        Turn {
            at,
            when,
            prompt,
            replies,
        }
    }
}

impl Transcript {
    pub fn read(path: &Path) -> std::io::Result<Self> {
        let mut transcript = Transcript::unread(path);
        transcript.read_on()?;
        Ok(transcript)
    }

    fn unread(path: &Path) -> Self {
        Transcript {
            path: path.to_path_buf(),
            read_to: 0,
            after: HashMap::new(),
            last: None,
            named: None,
            named_by_claude: None,
            folder: None,
            started_by: None,
            glanced: false,
            turns: Vec::new(),
            command: None,
        }
    }

    /// Read enough to tell what a conversation is called: the start of a long
    /// file and its end, where Claude Code repeats the title.
    pub fn glance(path: &Path) -> std::io::Result<Self> {
        let mut file = std::fs::File::open(path)?;
        let length = file.metadata()?.len();
        if length <= START + END {
            return Transcript::read(path);
        }
        let mut transcript = Transcript::unread(path);
        let mut text = Vec::new();
        file.by_ref().take(START).read_to_end(&mut text)?;
        // The last line of the one and the first of the other are cut.
        let whole = text.iter().rposition(|b| *b == b'\n').unwrap_or(0);
        text.truncate(whole + 1);
        file.seek(SeekFrom::Start(length - END))?;
        let start = text.len();
        file.take(END).read_to_end(&mut text)?;
        for part in [&text[..start], &text[start..]] {
            for line in part.split_inclusive(|b| *b == b'\n') {
                transcript.take_line(line);
            }
        }
        transcript.glanced = true;
        Ok(transcript)
    }

    /// Read what was added to the file; false when nothing was.
    pub fn read_on(&mut self) -> std::io::Result<bool> {
        let mut file = std::fs::File::open(&self.path)?;
        let length = file.metadata()?.len();
        if length < self.read_to {
            *self = Transcript::unread(&self.path);
        }
        if length == self.read_to {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(self.read_to))?;
        let mut file = BufReader::with_capacity(1 << 20, file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = file.read_until(b'\n', &mut line)?;
            // A line without its end is still being written.
            if line.last() != Some(&b'\n') {
                return Ok(true);
            }
            self.read_to += n as u64;
            self.take_line(&line);
        }
    }

    fn take_line(&mut self, line: &[u8]) {
        let has = |what: &str| memmem::find(line, what.as_bytes()).is_some();
        let mut at = None;
        if has(r#""uuid""#) {
            let Ok(place) = serde_json::from_slice::<Place>(line) else {
                return;
            };
            if place.is_sidechain == Some(true) {
                return;
            }
            at = place.uuid.as_deref().map(id);
            if let Some(at) = at {
                // A resumed conversation may hold lines twice.
                if self.after.contains_key(&at) {
                    return;
                }
                let before = place.parent_uuid.or(place.logical_parent_uuid);
                // One that does not say follows what was there.
                self.after
                    .insert(at, before.as_deref().map(id).or(self.last));
                if matches!(place.kind.as_deref(), Some("user" | "assistant")) {
                    self.last = Some(at);
                }
            }
        }
        // Most of a file is tool output and records of no use here; those
        // are told without reading their JSON. Inside a string the quotes
        // would be escaped.
        let wanted = has(r#""type":"assistant""#)
            || has(r#"-title""#)
            || has(r#""queued_command""#)
            || (has(r#""type":"user""#) && !has(r#""type":"tool_result""#));
        if !wanted {
            return;
        }
        let Ok(line) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if line["isSidechain"] == true {
            return;
        }
        if let Some(folder) = line["cwd"].as_str() {
            // Claude goes to other folders too, and folders are renamed: the
            // one the conversation is kept under counts.
            let kept = super::kept_as(Path::new(folder));
            let here = self.path.parent().and_then(Path::file_name);
            if here.is_some_and(|h| h.to_string_lossy() == kept) {
                self.folder = Some(folder.to_string());
            } else {
                self.folder.get_or_insert_with(|| folder.to_string());
            }
        }
        if let Some(by) = line["entrypoint"].as_str() {
            self.started_by.get_or_insert_with(|| by.to_string());
        }
        let when = line["timestamp"].as_str().and_then(|t| t.parse().ok());
        match line["type"].as_str() {
            Some("custom-title") => self.named = words(&line["customTitle"]),
            Some("ai-title") => self.named_by_claude = words(&line["aiTitle"]),
            Some("user") => self.take_user(&line, at, when),
            Some("assistant") => self.take_assistant(&line["message"], when),
            Some("attachment") => {
                // Typed while Claude was at work, and given to it there.
                let it = &line["attachment"];
                if it["type"] == "queued_command" && it["commandMode"] == "prompt" && is_human(it) {
                    // What it was given after: it may have no line after it.
                    let at = at.and_then(|at| *self.after.get(&at)?);
                    self.take_prompt(&it["prompt"], at, when);
                }
            }
            _ => {}
        }
    }

    fn take_user(&mut self, line: &Value, at: Option<Id>, when: Option<Timestamp>) {
        let content = &line["message"]["content"];
        let typed = is_human(line) && !text_of(content).starts_with("<task-notification>");
        let added = line["isMeta"] == true;
        if !typed || (added && line["promptSource"] == "system") {
            self.command = None;
        }
        if !typed || added {
            // Claude goes on by itself, as when a scheduled task runs: what it
            // wrote before stays.
            if let Some(turn) = self.turns.last_mut() {
                if turn.replies.last().is_some_and(|r| !r.text.is_empty()) {
                    turn.replies.push(Reply::default());
                }
            }
        } else if line["isCompactSummary"] != true {
            self.take_prompt(content, at, when);
        }
    }

    fn take_prompt(&mut self, content: &Value, at: Option<Id>, when: Option<Timestamp>) {
        let text = text_of(content);
        if text.is_empty() || NOT_TYPED.iter().any(|n| text.starts_with(n)) {
            return;
        }
        if text.starts_with("<command-") {
            let name = between(&text, "<command-name>", "</command-name>").unwrap_or_default();
            let rest = between(&text, "<command-args>", "</command-args>").unwrap_or_default();
            let typed = format!("{name} {rest}").trim().to_string();
            self.command = Some(Turn::new(at, when, typed)).filter(|t| !t.prompt.is_empty());
            return;
        }
        self.command = None;
        self.turns.push(Turn::new(at, when, without_tags(&text)));
    }

    fn take_assistant(&mut self, message: &Value, when: Option<Timestamp>) {
        // What Claude Code writes itself when there is nothing to answer.
        if text_of(&message["content"]) == "No response requested." {
            return;
        }
        self.turns.extend(self.command.take());
        let Some(reply) = self.turns.last_mut().and_then(|t| t.replies.last_mut()) else {
            return;
        };
        for part in message["content"].as_array().into_iter().flatten() {
            match part["type"].as_str() {
                Some("text") => {
                    let text = part["text"].as_str().unwrap_or_default().trim();
                    if !text.is_empty() {
                        reply.text.push(text.to_string());
                        reply.when = when;
                    }
                }
                Some("tool_use") => reply.text.clear(),
                _ => {}
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The messages that are still part of the conversation: going back to
    /// one and sending another leaves out the first and all that followed.
    fn current(&self) -> Vec<&Turn> {
        let mut kept = HashSet::new();
        let mut line = self.last;
        while let Some(at) = line.filter(|at| kept.insert(*at)) {
            line = self.after.get(&at).copied().flatten();
        }
        // Lines that lead to one that was kept, by another way, were left.
        // Those that lead to none are of a part with no known place: it stays.
        let mut left: HashMap<Id, bool> = HashMap::new();
        let mut was_left = |at: Id| {
            let mut way = Vec::new();
            let mut line = Some(at);
            let answer = loop {
                let Some(at) = line else { break false };
                if kept.contains(&at) {
                    break !way.is_empty();
                }
                if let Some(known) = left.get(&at) {
                    break *known;
                }
                left.insert(at, false);
                way.push(at);
                line = self.after.get(&at).copied().flatten();
            };
            left.extend(way.into_iter().map(|at| (at, answer)));
            answer
        };
        let turns = self.turns.iter();
        turns.filter(|t| !t.at.is_some_and(&mut was_left)).collect()
    }

    /// How many messages the user sent.
    pub fn prompts(&self) -> usize {
        self.current().len()
    }

    /// Its name in Claude Code, else its first message.
    pub fn title(&self) -> String {
        self.named
            .clone()
            .or_else(|| self.named_by_claude.clone())
            .or_else(|| self.current().first().map(|t| heading_words(&t.prompt)))
            .unwrap_or_else(|| "Claude Code".into())
    }

    /// The folder it was held in.
    pub fn folder(&self) -> String {
        self.folder.as_deref().map_or(String::new(), from_home)
    }

    /// Whether anything was said, as far as it was read.
    pub fn is_held(&self) -> bool {
        self.prompts() > 0 || self.glanced
    }

    /// Whether a program had it with Claude, not a person.
    pub fn by_program(&self) -> bool {
        let by = self.started_by.as_deref();
        by.is_some_and(|b| b.starts_with("sdk"))
    }

    /// When the last message was sent.
    pub fn last_sent(&self, zone: &TimeZone) -> String {
        let turns = self.current();
        turns.last().map_or(String::new(), |t| clock(t.when, zone))
    }

    /// The heading of the newest message.
    pub fn newest(&self, zone: &TimeZone) -> Option<String> {
        self.current().last().map(|t| heading(t, zone))
    }

    /// The conversation as Markdown, its times those of `zone`.
    pub fn markdown(&self, zone: &TimeZone) -> String {
        let turns = self.current();
        let count = turns.len();
        let s = if count == 1 { "" } else { "s" };
        let mut out = format!("**{}** · {count} message{s}", plain(&self.title()));
        if let Some(folder) = &self.folder {
            let _ = write!(
                out,
                " · {}",
                plain(&from_home(folder)).replacen("\\~", "~", 1)
            );
        }
        out.push('\n');
        for (i, turn) in turns.into_iter().enumerate() {
            let _ = write!(out, "\n# {}\n\n", plain(&heading(turn, zone)));
            out.push_str(&quoted(&turn.prompt));
            let answers = turn.replies.iter().filter(|r| !r.text.is_empty());
            let mut none = true;
            for reply in answers {
                if !none {
                    let _ = write!(out, "\n*{}*\n", clock(reply.when, zone));
                }
                none = false;
                let _ = write!(out, "\n{}\n", below_heading(&reply.text.join("\n\n")));
            }
            if none && i + 1 == count {
                out.push_str("\n*No answer yet.*\n");
            } else if none {
                out.push_str("\n*No answer of its own.*\n");
            }
        }
        out
    }
}

/// Not said to come from anything but the user.
fn is_human(value: &Value) -> bool {
    value["origin"]["kind"].as_str().unwrap_or("human") == "human"
}

fn words(value: &Value) -> Option<String> {
    let text = value.as_str()?.split_whitespace().collect::<Vec<_>>();
    (!text.is_empty()).then(|| text.join(" "))
}

/// The text of a message, a picture told by a word.
fn text_of(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.trim().to_string();
    }
    let parts = content.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut text = parts
        .iter()
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    // Claude Code writes `[Image #1]` itself for those that were pasted.
    if !text.contains("[Image #") && parts.iter().any(|p| p["type"] == "image") {
        text.push_str("\n[Image]");
    }
    text.trim().to_string()
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(start)?;
    Some(rest.split_once(end)?.0.trim())
}

/// A message without what Claude Code puts around its parts: the reminders
/// go, and of pasted text only the tags.
fn without_tags(text: &str) -> String {
    let mut text = text.to_string();
    while let Some(start) = text.find("<system-reminder>") {
        let end = "</system-reminder>";
        let Some(length) = text[start..].find(end) else {
            break;
        };
        text.replace_range(start..start + length + end.len(), "");
    }
    for tag in ["<pasted_content", "</pasted_content"] {
        while let Some(start) = text.find(tag) {
            let Some(length) = text[start..].find('>') else {
                break;
            };
            text.replace_range(start..=start + length, "");
        }
    }
    text.trim().to_string()
}

pub fn clock(when: Option<Timestamp>, zone: &TimeZone) -> String {
    when.map_or(String::new(), |t| {
        let t = t.to_zoned(zone.clone());
        t.strftime("%-d %b %H:%M").to_string()
    })
}

fn heading(turn: &Turn, zone: &TimeZone) -> String {
    let (when, words) = (clock(turn.when, zone), heading_words(&turn.prompt));
    if when.is_empty() {
        words
    } else {
        format!("{when} · {words}")
    }
}

/// The first words of a message.
fn heading_words(prompt: &str) -> String {
    let text = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= LONGEST_HEADING {
        return text;
    }
    let cut: String = text.chars().take(LONGEST_HEADING - 1).collect();
    format!("{}…", cut.trim_end())
}

/// `text` for Markdown, its marks kept as they are.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "#*_`[]<>$\\=~^|&%!".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn from_home(folder: &str) -> String {
    let rest = dirs::home_dir().and_then(|h| {
        let rest = Path::new(folder).strip_prefix(h).ok()?;
        Some(Path::new("~").join(rest).display().to_string())
    });
    rest.unwrap_or_else(|| folder.to_string())
}

/// Follows the code blocks of a text, line by line.
#[derive(Default)]
struct Fence(Option<(char, usize)>);

impl Fence {
    /// Whether `line` is code, or begins or ends it.
    fn holds(&mut self, line: &str) -> bool {
        let line = line.trim_start();
        let mark = line.chars().next().filter(|c| "`~".contains(*c));
        let length = mark.map_or(0, |m| line.chars().take_while(|c| *c == m).count());
        match self.0 {
            None if length >= 3 => self.0 = mark.map(|m| (m, length)),
            None => return false,
            Some((m, n)) => {
                let ends = mark == Some(m) && length >= n && line[length..].trim().is_empty();
                if ends {
                    self.0 = None;
                }
            }
        }
        true
    }

    /// What ends a block that the text left open.
    fn end(&self) -> Option<String> {
        self.0.map(|(m, n)| m.to_string().repeat(n))
    }
}

/// A message as a quotation, its lines as they were typed.
fn quoted(prompt: &str) -> String {
    let mut fence = Fence::default();
    let mut out = String::new();
    for line in prompt.lines() {
        let code = fence.holds(line);
        let line = line.trim_end();
        if line.is_empty() {
            out.push_str(">\n");
        } else if code {
            let _ = writeln!(out, "> {line}");
        } else {
            // Their lines are lines.
            let _ = writeln!(out, "> {}  ", as_typed(line));
        }
    }
    out
}

/// A line of a message with what would vanish in Markdown: people write
/// `<name>` or `5%%` and mean it. Code between backticks stays as it is.
fn as_typed(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut code = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let link = c == '[' && chars.peek() == Some(&'[');
        if c == '`' {
            code = !code;
        } else if !code && ("<$%=".contains(c) || link) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The title in a line that is all bold, as Claude writes in place of a
/// heading: `**Where I looked:**`. `None` for a whole sentence in bold.
fn bold_title(line: &str) -> Option<&str> {
    let line = line.trim_end().trim_end_matches([':', '：']);
    let words = line.strip_prefix("**")?.strip_suffix("**")?;
    let title = words.trim_end_matches([':', '：']);
    let one = !title.contains("**") && title.trim() == title && !title.is_empty();
    (one && title.width() <= LONGEST_TITLE).then_some(title)
}

/// An answer, its headings one level down so that they go under the message's.
/// A bold line standing for a heading becomes one, under the last real one.
fn below_heading(answer: &str) -> String {
    let mut fence = Fence::default();
    let mut lines = Vec::new();
    let mut under = 1;
    let mut after_blank = true;
    let end = answer.trim_end().lines().count();
    for (i, line) in answer.lines().enumerate() {
        let level = line.chars().take_while(|c| *c == '#').count();
        let code = fence.holds(line);
        let heading = !code && (1..6).contains(&level) && line[level..].starts_with(' ');
        // With nothing below it, it is the answer's last word.
        let title = bold_title(line).filter(|_| !code && after_blank && i + 1 < end);
        after_blank = line.trim().is_empty();
        lines.push(if heading {
            under = level + 1;
            format!("#{line}")
        } else if let Some(title) = title {
            format!("{} {title}\n", "#".repeat((under + 1).min(6)))
        } else {
            line.to_string()
        });
    }
    // Left open, it would take in all that comes after.
    lines.extend(fence.end());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(text: &str) -> Value {
        json!({"type": "user", "timestamp": "2026-12-19T05:09:00.000Z", "cwd": "/work",
               "message": {"role": "user", "content": text}})
    }

    fn claude(parts: Value) -> Value {
        json!({"type": "assistant", "timestamp": "2026-12-19T05:12:00.000Z",
               "message": {"role": "assistant", "content": parts}})
    }

    fn says(text: &str) -> Value {
        claude(json!([{"type": "text", "text": text}]))
    }

    fn works() -> Value {
        claude(json!([{"type": "tool_use", "name": "Bash", "input": {}}]))
    }

    fn file(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("wodu-claude-{name}-{}.jsonl", std::process::id()))
    }

    fn lines(values: &[Value]) -> String {
        values.iter().map(|v| format!("{v}\n")).collect()
    }

    fn read(name: &str, values: &[Value]) -> Transcript {
        let path = file(name);
        std::fs::write(&path, lines(values)).unwrap();
        let transcript = Transcript::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        transcript
    }

    fn markdown(name: &str, values: &[Value]) -> String {
        read(name, values).markdown(&TimeZone::UTC)
    }

    #[test]
    fn messages_are_headings_and_answers_come_after_the_last_tool() {
        let text = markdown(
            "plain",
            &[
                user("What is this?"),
                claude(json!([{"type": "thinking", "thinking": "hm"}])),
                says("Let me look."),
                works(),
                json!({"type": "user", "message": {"content": [{"type": "tool_result", "content": "x"}]}}),
                says("A reader.\n\n# Parts\n\n```sh\n# not a heading\n```"),
            ],
        );
        assert_eq!(
            text,
            "**What is this?** · 1 message · /work\n\n\
             # 19 Dec 05:09 · What is this?\n\n> What is this?  \n\n\
             A reader.\n\n## Parts\n\n```sh\n# not a heading\n```\n"
        );
    }

    #[test]
    fn what_nobody_typed_is_left_out() {
        let mut meta = user("Continue from where you left off.");
        meta["isMeta"] = json!(true);
        let mut summary = user("This session is being continued");
        summary["isCompactSummary"] = json!(true);
        let mut aside = user("Look for the file");
        aside["isSidechain"] = json!(true);
        let t = read(
            "typed",
            &[
                user("Hello"),
                says("Hi."),
                meta,
                summary,
                aside,
                user("<local-command-stdout>ok</local-command-stdout>"),
                user("[Request interrupted by user]"),
                says("No response requested."),
            ],
        );
        assert_eq!(t.prompts(), 1);
        assert!(t.markdown(&TimeZone::UTC).ends_with("\nHi.\n"));
    }

    #[test]
    fn a_message_sent_while_claude_works_counts() {
        let queued = json!({"type": "attachment", "attachment": {"type": "queued_command",
            "commandMode": "prompt", "prompt": "And the colours?", "origin": {"kind": "human"}}});
        let told = json!({"type": "attachment", "attachment": {"type": "queued_command",
            "commandMode": "task-notification", "prompt": "<task-notification>"}});
        let text = markdown(
            "queued",
            &[user("Fix it"), works(), told, queued, says("Both done.")],
        );
        assert!(text.contains("2 messages"), "{text}");
        assert!(text.contains("> Fix it  \n\n*No answer of its own.*\n\n# And the colours?"));
        assert!(text.ends_with("> And the colours?  \n\nBoth done.\n"));
    }

    #[test]
    fn what_claude_adds_by_itself_goes_below_its_answer() {
        let mut ended = user("<task-notification>done</task-notification>");
        ended["origin"] = json!({"kind": "task-notification"});
        let text = markdown(
            "goes-on",
            &[
                user("Release it"),
                says("Building."),
                ended,
                works(),
                says("It is out."),
            ],
        );
        assert!(
            text.ends_with("\nBuilding.\n\n*19 Dec 05:12*\n\nIt is out.\n"),
            "{text}"
        );
    }

    #[test]
    fn a_scheduled_task_leaves_the_answer_before_it() {
        let mut task = user("Look whether the ferry runs.");
        task["isMeta"] = json!(true);
        task["promptSource"] = json!("system");
        let text = markdown(
            "scheduled",
            &[
                user("List the boats"),
                works(),
                says("| Boat | Berth |\n|---|---|\n| Heron | 4 |"),
                task,
                works(),
                says("The ferry runs."),
            ],
        );
        assert!(text.contains("| Heron | 4 |"), "{text}");
        assert!(text.ends_with("\nThe ferry runs.\n"), "{text}");
        assert!(!text.contains("Look whether"), "{text}");
    }

    #[test]
    fn a_command_is_a_message_when_claude_answers_it() {
        let command = |name: &str, args: &str| {
            user(&format!(
                "<command-message>x</command-message>\n<command-name>{name}</command-name>\n\
                 <command-args>{args}</command-args>"
            ))
        };
        let t = read(
            "command",
            &[
                command("/model", ""),
                command("/review", "the last commit"),
                says("It is fine."),
                command("/cost", ""),
            ],
        );
        assert_eq!(t.prompts(), 1);
        assert_eq!(
            t.newest(&TimeZone::UTC).unwrap(),
            "19 Dec 05:09 · /review the last commit"
        );
    }

    #[test]
    fn lines_that_come_twice_are_read_once() {
        let mut hello = user("Hello");
        hello["uuid"] = json!("a");
        let mut again = hello.clone();
        again["version"] = json!("2");
        assert_eq!(read("twice", &[hello, again]).prompts(), 1);
    }

    #[test]
    fn a_message_changed_and_sent_again_replaces_the_first() {
        let line = |mut value: Value, id: &str, after: Option<&str>| {
            value["uuid"] = json!(id);
            value["parentUuid"] = json!(after);
            value
        };
        let mut lines = vec![
            line(user("Hello"), "a", None),
            line(says("Hi."), "b", Some("a")),
            line(user("Fix teh bug"), "c", Some("b")),
            line(says("Which?"), "d", Some("c")),
            line(user("This one"), "e", Some("d")),
        ];
        assert_eq!(read("before", &lines).prompts(), 3);
        lines.push(line(user("Fix the bug"), "f", Some("b")));
        lines.push(line(says("Done."), "g", Some("f")));
        let text = markdown("changed", &lines);
        assert!(
            text.contains("2 messages") && !text.contains("teh"),
            "{text}"
        );
        assert!(text.contains("Hi.") && text.ends_with("Done.\n"));
        // A summary starts a new tree, and says what it goes on from; what
        // does not say goes on from the last line.
        let mut summary = line(json!({"type": "system"}), "h", None);
        summary["logicalParentUuid"] = json!("g");
        lines.push(summary);
        lines.push(line(user("Next"), "i", Some("h")));
        assert_eq!(read("summed", &lines).prompts(), 3);
        lines.push(line(user("Elsewhere"), "j", None));
        assert_eq!(read("apart", &lines).prompts(), 4);
    }

    #[test]
    fn it_is_called_what_claude_code_calls_it() {
        let by_claude = json!({"type": "ai-title", "aiTitle": "Say hello"});
        let by_user = json!({"type": "custom-title", "customTitle": "greeting"});
        let hello = user("Hello *there*");
        assert_eq!(
            read("t1", std::slice::from_ref(&hello)).title(),
            "Hello *there*"
        );
        assert_eq!(
            read("t2", &[hello.clone(), by_claude.clone()]).title(),
            "Say hello"
        );
        assert_eq!(read("t3", &[hello, by_user, by_claude]).title(), "greeting");
    }

    #[test]
    fn a_growing_file_is_read_on() {
        let path = file("grows");
        let whole = lines(&[user("Hello"), says("Hi."), user("More")]);
        let (first, rest) = whole.split_at(whole.len() - 20);
        std::fs::write(&path, first).unwrap();
        let mut t = Transcript::read(&path).unwrap();
        assert_eq!(t.prompts(), 1, "the last line is not whole yet");
        std::fs::write(&path, format!("{first}{rest}")).unwrap();
        assert!(t.read_on().unwrap());
        assert_eq!(t.prompts(), 2);
        assert!(!t.read_on().unwrap());
        // Written anew, and shorter.
        std::fs::write(&path, lines(&[user("Other")])).unwrap();
        assert!(t.read_on().unwrap());
        assert_eq!(t.title(), "Other");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn messages_show_as_typed() {
        let pasted = "see <name>\nand\n\n<pasted_content id=\"1\">\nlog\n</pasted_content>";
        assert_eq!(
            quoted(&without_tags(pasted)),
            "> see \\<name>  \n> and  \n>\n>\n> log  \n"
        );
    }

    #[test]
    fn signs_in_a_message_stay() {
        assert_eq!(
            as_typed("a <b> `c <d>` $5 ==e== [[f]]"),
            r"a \<b> `c <d>` \$5 \=\=e\=\= \[[f]]"
        );
    }

    #[test]
    fn bold_lines_are_headings() {
        assert_eq!(
            below_heading("Yes.\n\n**Where I looked:**\n- the shed\n\n**What next?**\n\nDig."),
            "Yes.\n\n## Where I looked\n\n- the shed\n\n## What next?\n\n\nDig."
        );
        // Under the last real heading.
        assert_eq!(
            below_heading("# Beds\n\n**North**:\nPeas."),
            "## Beds\n\n### North\n\nPeas."
        );
        // Not in a paragraph, in code, at the end, in part or at length.
        let long = format!("**{}**\n\nSo.", "water ".repeat(20).trim());
        for text in [
            "Peas\n**and beans**\nare in.",
            "```\n\n**a**\nb\n```",
            "Done.\n\n**Shall I dig?**",
            "**Peas** and **beans**\n\nAre in.",
            "- **Peas**\n- beans",
            "****\n\na",
            &long,
        ] {
            assert_eq!(below_heading(text), text);
        }
    }

    #[test]
    fn code_left_open_ends_with_the_answer() {
        assert_eq!(below_heading("````\n# a\n```"), "````\n# a\n```\n````");
    }
}

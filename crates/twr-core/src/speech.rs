//! Reading the orchestrator's messages aloud (`docs/read-aloud.md`): which turns may speak,
//! how a message's Markdown becomes the sentences a voice reads, and the wire types of the
//! hub's `speech.*` methods, which the hub, the speaker (`twr speak`, the TUI's own) and the
//! `twr speech feed` proxy share.
//!
//! - **Faithful reading.** [`utterances`] keeps a message's own words in order and only
//!   drops or replaces markup: emphasis, heading marks and quotes go; a link in the prose
//!   reads as its text, a link that is only a reference is not read ([`drop_references`]),
//!   nor is a bare URL (`https://…`, `www.…`); a code block is announced ([`CodeMode`]); a long
//!   path reads as its last two parts ([`PathMode`]); a separator standing alone (`·`, `•`,
//!   `|`, `/`, a dash) is a pause, never named; control, bidirectional and zero-width
//!   characters, emoji and box drawing are dropped. No model rewrites anything.
//! - **Chunks.** Utterances are at most [`CHUNK_MAX`] characters, cut at a sentence end, then
//!   at a comma or semicolon, then at a space: stop, pause and skip act within one chunk on
//!   any engine, and an engine that cannot pause restarts the chunk. A message's first chunk
//!   ends at a clause when its first sentence is long ([`first_clause_cut`]), so its first
//!   audio is made sooner.
//! - **As it is written** ([`Streamed`]): a text being streamed, cut into pieces that read
//!   by themselves (whole blocks or sentences, never inside an open code block), for a
//!   follow (`speech.request` with `follow`, [`SpeechItem::Follow`], [`SpeechItem::Part`]).
//! - **Which turns speak** ([`speakable_turn`]): conversation turns, never maintenance (a
//!   handoff, a compaction).
//! - **Announcements** ([`announcement`]): with [`ReadKind::Attention`], the hub also says
//!   when an attention item is raised, in a fixed sentence naming the thread (`api needs
//!   your permission`); the item's summary, command or anything an agent wrote is never in it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::event::{TurnFrom, TurnStarted};

/// The longest utterance, in characters.
pub const CHUNK_MAX: usize = 300;

/// The most text of one message a speaker gets, in bytes (cut on a character boundary, the
/// message then `truncated`).
pub const TEXT_MAX: usize = 64 * 1024;

/// Messages retained for one follow, including any currently playing.
pub const FOLLOW_BUFFER_MESSAGES: usize = 64;

/// UTF-8 text bytes retained for one follow.
pub const FOLLOW_BUFFER_BYTES: usize = 256 * 1024;

/// The most messages `speech.request` reads.
pub const REQUEST_MAX: u32 = 50;

/// The most watermarks a speaker sends.
pub const WATERMARKS_MAX: usize = 512;

/// The longest catch-up a speaker may ask for, in seconds (a day).
pub const CATCHUP_MAX: u64 = 86_400;

/// Words per minute an estimate assumes when the speaker's rate is the engine's default.
pub const DEFAULT_WPM: u32 = 175;

/// Inline code up to this many characters reads as its text; longer, as `code`.
const INLINE_CODE_MAX: usize = 40;

/// The keys of `turn.started` `ext.twr` that mark a turn as maintenance, never read aloud:
/// a handoff to a new orchestrator (and the old one's summary turn before it), the handoff
/// prompt, a context compaction (the user's, an offer's or the hub's idle one alike). A new
/// kind of maintenance turn must be added here.
///
/// Not `runtime_handoff`: a thread moved to another runtime or account carries it on the turn
/// of the message that runs next (the handoff only goes before that message's prompt), so
/// that turn is a message like any other and its reply is read.
pub const SILENT_MARKERS: &[&str] = &["handoff", "handoff_prompt", "compact"];

/// Whether a turn's texts may be read aloud: a turn the user, the orchestrator (a notice) or
/// the runtime (a follow-up) started, unless it carries one of [`SILENT_MARKERS`] (set to
/// anything but `null` or `false`).
pub fn speakable_turn(t: &TurnStarted) -> bool {
    let allowed = matches!(
        t.from,
        TurnFrom::User | TurnFrom::Orchestrator | TurnFrom::Runtime
    );
    let twr = t.ext.as_ref().and_then(|m| m.get("twr"));
    let marked = SILENT_MARKERS.iter().any(|k| {
        twr.and_then(|v| v.get(*k))
            .is_some_and(|v| !v.is_null() && v != &Value::Bool(false))
    });
    // A part of `ext` still in the blob store (not hydrated) could hold a marker: silent.
    let unread = |m: Option<&serde_json::Map<String, Value>>| {
        m.is_some_and(|m| {
            m.keys()
                .any(|k| k.ends_with("_ref") || k == crate::blob::CAPPED_KEY)
        })
    };
    let hidden = unread(t.ext.as_ref()) || unread(twr.and_then(Value::as_object));
    allowed && !marked && !hidden
}

/// Whether a turn is one the user started (`[speech] turn_from = "mine"`).
pub fn turn_is_users(t: &TurnStarted) -> bool {
    t.from == TurnFrom::User
}

/// `[speech] code`: what a fenced code block reads as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodeMode {
    /// `code block, 12 lines, rust`.
    #[default]
    Announce,
    /// Its lines, one sentence each.
    Read,
    /// Nothing.
    Skip,
}

/// `[speech] paths`: how a file path reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PathMode {
    /// A path of three parts or more reads as its last two: `twr/app.rs, line 120`.
    #[default]
    Short,
    /// As written.
    Full,
}

/// How [`utterances`] reads a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpeakOpts {
    /// Code blocks.
    pub code: CodeMode,
    /// Paths.
    pub paths: PathMode,
}

/// `text` with every character a voice should never get removed: C0 controls (tabs and line
/// breaks become spaces), DEL, C1 controls, bidirectional controls, zero-width characters and
/// variation selectors.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\t' | '\n' | '\r' => Some(' '),
            c if invisible(c) => None,
            c => Some(c),
        })
        .collect()
}

/// A character never spoken and never shown to an engine.
fn invisible(c: char) -> bool {
    let u = c as u32;
    c.is_control()
        || (0x200B..=0x200F).contains(&u)
        || (0x202A..=0x202E).contains(&u)
        || (0x2060..=0x206F).contains(&u)
        || (0xFE00..=0xFE0F).contains(&u)
        || u == 0xFEFF
        || u == 0x061C
        || (0xE0000..=0xE007F).contains(&u)
        || c == LINK_OPEN
        || c == LINK_CLOSE
}

/// A symbol dropped from speech: box drawing, block elements, geometric shapes, dingbats,
/// emoji and pictographs.
fn pictograph(c: char) -> bool {
    let u = c as u32;
    (0x2500..=0x25FF).contains(&u)
        || (0x2600..=0x27BF).contains(&u)
        || (0x2B00..=0x2BFF).contains(&u)
        || (0x1F000..=0x1FAFF).contains(&u)
        || u == 0x20E3
}

/// The sentences of a message, as a voice should read them, in chunks of at most
/// [`CHUNK_MAX`] characters (see the module documentation). Empty for a message with
/// nothing to say.
pub fn utterances(markdown: &str, opts: &SpeakOpts) -> Vec<String> {
    chunk(&sentences(markdown, opts))
}

/// The sentences of a message, before chunking: one per paragraph, heading, list item, table
/// row or code announcement.
pub fn sentences(markdown: &str, opts: &SpeakOpts) -> Vec<String> {
    use pulldown_cmark::{CodeBlockKind, Event as Md, Options, Parser, Tag, TagEnd};
    let markdown = &unwrap_sections(markdown);

    let mut r = Reader {
        opts: *opts,
        out: Vec::new(),
        buf: String::new(),
    };
    // Lists' next numbers (None: a bullet list).
    let mut lists: Vec<Option<u64>> = Vec::new();
    // Inside a code block: its language and lines.
    let mut code: Option<(String, String)> = None;
    // Inside a link: its target and the text so far.
    let mut link: Option<(String, String)> = None;
    // Inside a table: its rows, and the cells of the row so far.
    let mut table: Option<(usize, Vec<String>)> = None;
    let mut cell = String::new();
    let mut in_cell = false;
    let mut image_depth = 0usize;

    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for ev in Parser::new_ext(markdown, options) {
        match ev {
            Md::Start(Tag::CodeBlock(kind)) => {
                r.flush();
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => {
                        l.split_whitespace().next().unwrap_or("").to_string()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                code = Some((lang, String::new()));
            }
            Md::End(TagEnd::CodeBlock) => {
                if let Some((lang, body)) = code.take() {
                    r.code_block(&lang, &body);
                }
            }
            Md::Text(t) if code.is_some() => {
                if let Some((_, body)) = code.as_mut() {
                    body.push_str(&t);
                }
            }
            Md::Start(Tag::Table(_)) => {
                r.flush();
                table = Some((0, Vec::new()));
            }
            Md::End(TagEnd::Table) => {
                if let Some((rows, lines)) = table.take() {
                    let noun = if rows == 1 { "row" } else { "rows" };
                    r.out.push(format!("Table, {rows} {noun}."));
                    for line in lines {
                        r.push_sentence(&line);
                    }
                }
            }
            Md::Start(Tag::TableHead) | Md::Start(Tag::TableRow) => {
                if let Some((_, lines)) = table.as_mut() {
                    lines.push(String::new());
                }
            }
            Md::End(TagEnd::TableHead) => {}
            Md::End(TagEnd::TableRow) => {
                if let Some((rows, _)) = table.as_mut() {
                    *rows += 1;
                }
            }
            Md::Start(Tag::TableCell) => {
                in_cell = true;
                cell.clear();
            }
            Md::End(TagEnd::TableCell) => {
                in_cell = false;
                let text = squash(&cell);
                if let Some((_, lines)) = table.as_mut() {
                    if let Some(line) = lines.last_mut() {
                        if !text.is_empty() {
                            if !line.is_empty() {
                                line.push_str(", ");
                            }
                            line.push_str(&text);
                        }
                    }
                }
            }
            Md::Start(Tag::Link { dest_url, .. }) => {
                link = Some((dest_url.to_string(), String::new()));
            }
            Md::End(TagEnd::Link) => {
                if let Some((url, text)) = link.take() {
                    let text = squash(&text);
                    // A label that is no more than a URL (`<https://...>`, or the URL written
                    // out) is not read; any other is read as words, a URL in it left out.
                    let bare = !text.contains(' ') && text.contains("://");
                    let said = if text.is_empty() || text == url || bare {
                        String::new()
                    } else {
                        squash(&unmark(&r.words(&text)))
                    };
                    // Marked as a link, for [`drop_references`] (a cell's are read as words).
                    let said = if in_cell {
                        said
                    } else {
                        format!("{LINK_OPEN}{said}{LINK_CLOSE}")
                    };
                    r.inline(&said, &mut cell, in_cell);
                }
            }
            Md::Start(Tag::Image { .. }) => {
                image_depth += 1;
                // "image", then its alt text (the image's own `Text` events), in a link's label
                // when it is inside one.
                match link.as_mut() {
                    Some((_, text)) => text.push_str(" image "),
                    None => r.inline(" image ", &mut cell, in_cell),
                }
            }
            Md::End(TagEnd::Image) => {
                image_depth = image_depth.saturating_sub(1);
            }
            Md::Text(t) => {
                let words = r.words(&t);
                if let Some((_, text)) = link.as_mut() {
                    // Cleaned now; the label is read as words when the link ends.
                    text.push_str(&clean(&t));
                } else {
                    r.inline(&words, &mut cell, in_cell);
                }
            }
            Md::Code(c) => {
                let c = clean(&c);
                let said =
                    if c.chars().count() <= INLINE_CODE_MAX && c.split_whitespace().count() <= 4 {
                        r.words(&c)
                    } else {
                        "code".to_string()
                    };
                if let Some((_, text)) = link.as_mut() {
                    text.push_str(&said);
                } else {
                    r.inline(&said, &mut cell, in_cell);
                }
            }
            Md::SoftBreak | Md::HardBreak => {
                if let Some((_, text)) = link.as_mut() {
                    text.push(' ');
                } else {
                    r.inline(" ", &mut cell, in_cell);
                }
            }
            Md::Start(Tag::List(start)) => {
                r.flush();
                lists.push(start);
            }
            Md::End(TagEnd::List(_)) => {
                r.flush();
                lists.pop();
            }
            Md::Start(Tag::Item) => {
                r.flush();
                if let Some(Some(n)) = lists.last_mut() {
                    r.buf.push_str(&format!("{n}. "));
                    *n += 1;
                }
            }
            Md::TaskListMarker(done) => {
                r.buf.push_str(if done { "Done: " } else { "To do: " });
            }
            Md::End(TagEnd::Item)
            | Md::End(TagEnd::Paragraph)
            | Md::End(TagEnd::Heading(_))
            | Md::End(TagEnd::BlockQuote(_)) => r.flush(),
            Md::Start(Tag::Paragraph) | Md::Start(Tag::Heading { .. }) => {
                if !in_cell {
                    r.flush();
                }
            }
            Md::Rule => r.flush(),
            // An HTML block holds text too (Markdown takes the lines after a tag, up to a
            // blank line, as part of it): read without its tags.
            Md::Start(Tag::HtmlBlock) => r.flush(),
            Md::End(TagEnd::HtmlBlock) => r.flush(),
            Md::Html(h) => {
                let words = r.words(&strip_tags(&h));
                r.inline(&words, &mut cell, in_cell);
                r.inline(" ", &mut cell, in_cell);
            }
            // Inline tags, footnotes, math and metadata: not read.
            _ => {}
        }
    }
    r.flush();
    let _ = image_depth;
    r.out
}

/// The orchestrator's thread sections, as the TUI draws them in a box each: a line that is
/// only `<thread name="api">` opens one, a line that is only `</thread>` closes it. Markdown
/// would take those lines for HTML and drop what follows up to a blank line; here they become
/// the thread's name as a paragraph of its own (`api:`) and a blank line, and the section's
/// text is read as any other.
fn unwrap_sections(markdown: &str) -> String {
    if !markdown.contains("<thread") && !markdown.contains("</thread>") {
        return markdown.to_string();
    }
    let mut out = String::with_capacity(markdown.len());
    for line in markdown.split('\n') {
        let t = line.trim();
        let name = t
            .strip_prefix("<thread name=\"")
            .and_then(|r| r.strip_suffix("\">"))
            .map(str::trim)
            .filter(|n| !n.is_empty() && !n.contains('"'));
        if let Some(name) = name {
            out.push('\n');
            out.push_str(&name.replace(['*', '_', '`', '[', ']', '<', '>', '#'], " "));
            out.push_str(":\n\n");
        } else if t == "</thread>" {
            out.push_str("\n\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// `html` without its tags (`<...>`) and comments; what is between them stays.
fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let after = &rest[i..];
        // A tag starts `<` and a letter, `/`, `!` or `?`; any other `<` is text (`a < 5`).
        let tag = after[1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'));
        if !tag {
            out.push('<');
            rest = &after[1..];
            continue;
        }
        let end = if after.starts_with("<!--") {
            after.find("-->").map(|e| e + 3)
        } else {
            after.find('>').map(|e| e + 1)
        };
        match end {
            Some(e) => {
                out.push(' ');
                rest = &after[e..];
            }
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// What [`sentences`] builds.
struct Reader {
    opts: SpeakOpts,
    out: Vec<String>,
    buf: String,
}

impl Reader {
    /// Appends inline words to the sentence being built (or the table cell).
    fn inline(&mut self, words: &str, cell: &mut String, in_cell: bool) {
        if in_cell {
            cell.push_str(words);
        } else {
            self.buf.push_str(words);
        }
    }

    /// Ends the sentence being built.
    fn flush(&mut self) {
        let s = std::mem::take(&mut self.buf);
        self.push_sentence(&drop_references(&s));
    }

    /// Adds `s` as a sentence, its spaces collapsed and a full stop added when it ends in no
    /// punctuation. Nothing for one without a letter or digit.
    fn push_sentence(&mut self, s: &str) {
        let s = pauses(&unmark(s));
        if !s.chars().any(char::is_alphanumeric) {
            return;
        }
        let ends = s
            .chars()
            .last()
            .is_some_and(|c| matches!(c, '.' | '!' | '?' | ':' | ';' | '…'));
        self.out.push(if ends { s } else { format!("{s}.") });
    }

    /// A code block as [`CodeMode`] says.
    fn code_block(&mut self, lang: &str, body: &str) {
        let lines = body.lines().filter(|l| !l.trim().is_empty()).count();
        match self.opts.code {
            CodeMode::Skip => {}
            CodeMode::Read => {
                for line in body.lines() {
                    let w = self.words(line);
                    self.push_sentence(&w);
                }
            }
            CodeMode::Announce => {
                let noun = if lines == 1 { "line" } else { "lines" };
                let lang = squash(&clean(lang));
                let lang: String = lang
                    .chars()
                    .filter(|c| c.is_alphanumeric() || "+#-_".contains(*c))
                    .take(20)
                    .collect();
                if lang.is_empty() {
                    self.out.push(format!("Code block, {lines} {noun}."));
                } else {
                    self.out
                        .push(format!("Code block, {lines} {noun}, {lang}."));
                }
            }
        }
    }

    /// Plain text as words to say: control characters out, URLs dropped, paths read short,
    /// arrows as "to", pictographs dropped.
    fn words(&self, text: &str) -> String {
        let text = clean(text);
        let mut out = String::with_capacity(text.len());
        let mut first = true;
        // Keep the text's own leading and trailing space so adjacent inline pieces join.
        if text.starts_with(' ') {
            out.push(' ');
        }
        for token in text.split(' ').filter(|t| !t.is_empty()) {
            if !first {
                out.push(' ');
            }
            first = false;
            out.push_str(&self.token(token));
        }
        if text.ends_with(' ') && !text.trim().is_empty() {
            out.push(' ');
        }
        out
    }

    /// One whitespace-free token as said.
    fn token(&self, token: &str) -> String {
        if matches!(token, "→" | "->" | "⇒" | "=>" | "⟶") {
            return "to".to_string();
        }
        // A separator between items ("Longvie · Domec · Bosch", "a | b") is a pause, never a
        // word: a voice would name it ("punto medio", "vertical bar").
        if token.chars().all(separator) {
            return ",".to_string();
        }
        let lead = token
            .find(|c: char| !matches!(c, '(' | '[' | '"' | '\'' | '<' | '«' | '“' | '‘'))
            .unwrap_or(token.len());
        let (pre, rest) = token.split_at(lead);
        let core_end = rest
            .trim_end_matches(|c: char| {
                matches!(
                    c,
                    '.' | ','
                        | ';'
                        | ':'
                        | '!'
                        | '?'
                        | ')'
                        | ']'
                        | '"'
                        | '\''
                        | '>'
                        | '»'
                        | '”'
                        | '’'
                )
            })
            .len();
        let (core, post) = rest.split_at(core_end);
        if is_url(core) {
            // Not read, but marked as a link ([`drop_references`]); a sentence's own
            // punctuation after it stays (`see https://x.dev.`).
            let post: String = post
                .chars()
                .filter(|c| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'))
                .collect();
            return format!("{LINK_OPEN}{LINK_CLOSE}{post}");
        }
        let said = if self.opts.paths == PathMode::Short && is_path(core) {
            short_path(core)
        } else {
            core.replace(['→', '⇒', '⟶'], " to ")
        };
        let said: String = said.chars().filter(|c| !pictograph(*c)).collect();
        format!("{pre}{said}{post}")
            .chars()
            .filter(|c| !pictograph(*c))
            .collect()
    }
}

/// Around a link's words in a sentence being built, so [`drop_references`] can tell links from
/// prose; [`clean`] drops both from a message's own text.
const LINK_OPEN: char = '\u{E000}';
const LINK_CLOSE: char = '\u{E001}';

/// `s` without its link marks.
fn unmark(s: &str) -> String {
    s.replace([LINK_OPEN, LINK_CLOSE], "")
}

/// Words that introduce a reference (`Source:`, `see`), alone or before `:`.
const REFERENCE_LEADS: &[&str] = &[
    "see",
    "see also",
    "source",
    "sources",
    "ref",
    "refs",
    "reference",
    "references",
    "via",
    "cf",
    "cf.",
    "more",
    "more info",
    "read more",
    "docs",
    "link",
    "links",
    "ver",
    "véase",
    "ver también",
    "fuente",
    "fuentes",
    "referencia",
    "referencias",
    "más info",
    "más información",
    "enlace",
    "enlaces",
];

/// A sentence being built (its links marked) without the links that are only references, as
/// they would be read as a list of names that says nothing: a link in the prose ("I checked
/// [Longvie](…) and it's open") stays. A reference is
/// - a parenthesis of links and at most a lead word: `(see [docs](…))`, `([X](…), [Y](…))`;
/// - the links that end a paragraph or list item after its last sentence, with a lead word
///   before them if there is one: `Done. [PR](…)`, `Source: [X](…)`, a list item or paragraph
///   that is only links.
fn drop_references(s: &str) -> String {
    if !s.contains(LINK_OPEN) {
        return s.to_string();
    }
    // Parentheses first: a sentence that ends in one may then end in links.
    let mut s = s.to_string();
    let toks = tokens(&s);
    let mut cuts = Vec::new();
    let mut open = None;
    for (i, t) in toks.iter().enumerate() {
        match t.text(&s) {
            "(" => open = Some(i),
            ")" => {
                if let Some(o) = open.take() {
                    let inner = &toks[o + 1..i];
                    if inner.iter().any(|t| t.link) && reference_words(inner, &s) {
                        cuts.push((toks[o].start, toks[i].end));
                    }
                }
            }
            _ => {}
        }
    }
    for (start, end) in cuts.into_iter().rev() {
        let start = s[..start].trim_end().len();
        s.replace_range(start..end, "");
    }

    let toks = tokens(&s);
    // The trailing links: back from the end, past its final punctuation, over links and
    // what stands between them.
    let mut k = toks.len();
    while k > 0 && !toks[k - 1].link && filler(toks[k - 1].text(&s)) {
        k -= 1;
    }
    let end = k;
    let mut start = None;
    while k > 0 {
        let t = &toks[k - 1];
        let text = t.text(&s);
        if t.link || (filler(text) && !ends_sentence(text)) {
            k -= 1;
            continue;
        }
        if filler(text) || ends_sentence(text) {
            // The sentence before ends here (`Done. [PR](…)`).
            start = Some(k);
            break;
        }
        // A lead word (`Source: [X](…)`) at the sentence's start.
        start = (1..=3.min(k)).find_map(|n| {
            let lead = &toks[k - n..k];
            let at_start = k - n == 0 || ends_sentence(toks[k - n - 1].text(&s));
            (at_start && reference_words(lead, &s)).then_some(k - n)
        });
        break;
    }
    if k == 0 {
        start = Some(0);
    }
    let Some(start) = start.filter(|&i| toks[i..end].iter().any(|t| t.link)) else {
        return s;
    };
    let from = if start == 0 {
        0
    } else {
        s[..toks[start].start].trim_end().len()
    };
    let mut kept = s[..from].to_string();
    // What a list item's number or task mark would say alone.
    let bare = kept.trim();
    if bare == "Done:" || bare == "To do:" || bare.trim_end_matches('.').parse::<u64>().is_ok() {
        kept.clear();
    }
    kept
}

/// A word, punctuation or parenthesis, or a link, of a sentence being built: its byte range.
struct Tok {
    start: usize,
    end: usize,
    link: bool,
}

impl Tok {
    fn text<'a>(&self, s: &'a str) -> &'a str {
        &s[self.start..self.end]
    }
}

/// `s`'s words (parentheses apart) and marked links.
fn tokens(s: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut word: Option<usize> = None;
    let mut link: Option<usize> = None;
    for (i, c) in s.char_indices() {
        if let Some(l) = link {
            if c == LINK_CLOSE {
                out.push(Tok {
                    start: l,
                    end: i + c.len_utf8(),
                    link: true,
                });
                link = None;
            }
            continue;
        }
        let ends_word = c.is_whitespace() || matches!(c, '(' | ')' | LINK_OPEN);
        if ends_word {
            if let Some(w) = word.take() {
                out.push(Tok {
                    start: w,
                    end: i,
                    link: false,
                });
            }
        }
        match c {
            LINK_OPEN => link = Some(i),
            '(' | ')' => out.push(Tok {
                start: i,
                end: i + 1,
                link: false,
            }),
            c if c.is_whitespace() => {}
            _ => {
                word.get_or_insert(i);
            }
        }
    }
    if let Some(w) = word {
        out.push(Tok {
            start: w,
            end: s.len(),
            link: false,
        });
    }
    out
}

/// Punctuation or a joining word between links (`·`, `,`, `and`, `y`).
fn filler(word: &str) -> bool {
    word.chars()
        .all(|c| !c.is_alphanumeric() && !matches!(c, '(' | ')'))
        || matches!(
            word.to_lowercase().as_str(),
            "and" | "or" | "y" | "o" | "e" | "u"
        )
}

/// A word that ends a sentence (`Done.`, `really?`).
fn ends_sentence(word: &str) -> bool {
    word.ends_with(['.', '!', '?', '…'])
}

/// Whether the words in `toks` (links aside) are only fillers and at most one lead.
fn reference_words(toks: &[Tok], s: &str) -> bool {
    let words: Vec<&str> = toks
        .iter()
        .filter(|t| !t.link)
        .map(|t| t.text(s))
        .filter(|w| !filler(w))
        .collect();
    if words.is_empty() {
        return true;
    }
    let lead = words.join(" ").to_lowercase();
    let lead = lead.trim_end_matches(':');
    REFERENCE_LEADS.contains(&lead)
}

/// Whether a token is a web address, never read: `http://…`, `https://…` or `www.…`.
fn is_url(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || (lower.starts_with("www.") && lower.len() > 4)
}

/// Whether a token looks like a file path of three parts or more.
fn is_path(token: &str) -> bool {
    if token.contains("://") || token.starts_with("//") {
        return false;
    }
    let path = strip_line(token).0;
    let parts = path.split('/').filter(|p| !p.is_empty()).count();
    parts >= 3 && path.contains('/') && !path.contains(char::is_whitespace)
}

/// A path's `:line[:col]` suffix split off: (`path`, `Some(line)`).
fn strip_line(token: &str) -> (&str, Option<&str>) {
    let name = token.rfind('/').map(|i| i + 1).unwrap_or(0);
    let Some(colon) = token[name..].find(':') else {
        return (token, None);
    };
    let (path, rest) = token.split_at(name + colon);
    let nums: Vec<&str> = rest[1..].split(':').collect();
    let digits = |n: &&str| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit());
    if nums.len() <= 2 && nums.iter().all(digits) {
        (path, Some(nums[0]))
    } else {
        (token, None)
    }
}

/// A path as its last two parts, and its line.
fn short_path(token: &str) -> String {
    let (path, line) = strip_line(token);
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let tail = parts[parts.len().saturating_sub(2)..].join("/");
    match line {
        Some(n) => format!("{tail}, line {n}"),
        None => tail,
    }
}

/// A character that only separates items when it stands alone: a middle dot, bullet, bar,
/// slash or dash.
fn separator(c: char) -> bool {
    matches!(
        c,
        '·' | '•' | '∙' | '⋅' | '‧' | '|' | '¦' | '‖' | '/' | '-' | '–' | '—'
    )
}

/// `s` squashed ([`squash`]) with its pauses (a separator read as `,`, [`Reader::token`])
/// attached to the word before: at most one, none first or last, none after other punctuation.
fn pauses(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in s.split_whitespace() {
        if word == "," {
            if !out.is_empty() && !out.ends_with([',', '.', '!', '?', ':', ';', '…']) {
                out.push(',');
            }
            continue;
        }
        // Punctuation left standing alone (after a URL that is not read) ends the word before.
        if word
            .chars()
            .all(|c| matches!(c, '.' | ';' | ':' | '!' | '?'))
        {
            if !out.is_empty() {
                out = out.trim_end_matches(',').to_string();
                if !out.ends_with(['.', '!', '?', ':', ';', '…']) {
                    out.push_str(word);
                }
            }
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out.trim_end_matches(',').to_string()
}

/// `s` with runs of whitespace as one space, trimmed.
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A message's first sentence longer than this many characters has its first chunk cut at a
/// clause ([`chunk`]): a voice that makes a sentence before it plays it (twr's own) starts
/// sooner.
pub const FIRST_SENTENCE_LONG: usize = 80;

/// The shortest first clause [`chunk`] cuts off by itself, and the least it leaves after it,
/// in characters.
const FIRST_CLAUSE_MIN: usize = 12;

/// Sentences joined into utterances of at most [`CHUNK_MAX`] characters ([`chunk_more`]),
/// the first one cut at a clause when the message's first sentence is longer than
/// [`FIRST_SENTENCE_LONG`] ([`first_clause_cut`]): its first audio is made sooner. Every word
/// stays, in order.
pub fn chunk(sentences: &[String]) -> Vec<String> {
    let mut out = chunk_more(sentences);
    if let Some(cut) = out.first().and_then(|c| first_clause_cut(c)) {
        let first = std::mem::take(&mut out[0]);
        let (head, tail) = first.split_at(cut);
        out[0] = head.trim().to_string();
        out.insert(1, tail.trim().to_string());
    }
    out
}

/// The utterances of more of a message already being read ([`SpeechItem::Part`]): as
/// [`utterances`], without the first chunk's cut (only a message's first chunk is cut).
pub fn utterances_more(markdown: &str, opts: &SpeakOpts) -> Vec<String> {
    chunk_more(&sentences(markdown, opts))
}

/// Where the first chunk of a message is cut ([`chunk`]), as a byte index into `chunk`: when
/// its first sentence (up to a `.`, `!`, `?` or `…` followed by a space) is longer than
/// [`FIRST_SENTENCE_LONG`] characters, after the last clause mark (`,` `;` `:`, their
/// full-width forms, or before a Spanish `¿` / `¡` or a spaced dash) that leaves a head of
/// [`FIRST_CLAUSE_MIN`] to [`FIRST_SENTENCE_LONG`] characters, else after the first one past
/// that which still leaves [`FIRST_CLAUSE_MIN`] after it. Never inside brackets or quotes,
/// between two numbers (`1, 2`), or after a token that looks like a URL, a path or code.
/// `None`: no cut.
pub fn first_clause_cut(chunk: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = chunk.char_indices().collect();
    let n = chars.len();
    // The first sentence's end, in characters.
    let mut end = n;
    for i in 0..n {
        let c = chars[i].1;
        if matches!(c, '.' | '!' | '?' | '…' | '。' | '！' | '？')
            && chars.get(i + 1).is_none_or(|(_, n)| n.is_whitespace())
        {
            end = i + 1;
            break;
        }
    }
    if end <= FIRST_SENTENCE_LONG {
        return None;
    }
    let total = n;
    // Each clause mark of the first sentence: (characters in the head, byte index of the cut).
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    let mut depth = 0i32;
    let mut quoted = false;
    for i in 0..end {
        let c = chars[i].1;
        match c {
            '(' | '[' | '{' | '«' | '“' => depth += 1,
            ')' | ']' | '}' | '»' | '”' => depth -= 1,
            '"' => quoted = !quoted,
            _ => {}
        }
        if depth != 0 || quoted {
            continue;
        }
        let next = chars.get(i + 1).map(|(_, c)| *c);
        let after = chars.get(i + 2).map(|(_, c)| *c);
        let at = if matches!(c, ',' | ';' | ':' | '，' | '；' | '：' | '、')
            && next.is_some_and(char::is_whitespace)
        {
            // Not "1, 2", nor after something a voice reads as code, a URL or a path.
            let prev = i.checked_sub(1).map(|p| chars[p].1);
            let numbers = prev.is_some_and(|p| p.is_ascii_digit())
                && after.is_some_and(|a| a.is_ascii_digit());
            let start = chars[..i]
                .iter()
                .rposition(|(_, c)| c.is_whitespace())
                .map_or(0, |p| p + 1);
            let token: String = chars[start..i].iter().map(|(_, c)| *c).collect();
            if numbers || prev.is_none_or(|p| !p.is_alphanumeric()) || codeish(&token) {
                continue;
            }
            Some(i + 1)
        } else if c.is_whitespace()
            && (matches!(next, Some('¿' | '¡'))
                || (matches!(next, Some('—' | '–')) && after.is_some_and(char::is_whitespace)))
            && i > 0
            && chars[i - 1].1.is_alphanumeric()
        {
            Some(i)
        } else {
            None
        };
        if let Some(head) = at {
            let byte = chars.get(head).map_or(chunk.len(), |(b, _)| *b);
            cuts.push((head, byte));
        }
    }
    let fits = |h: usize| h >= FIRST_CLAUSE_MIN && total - h >= FIRST_CLAUSE_MIN;
    cuts.iter()
        .rev()
        .find(|(h, _)| *h <= FIRST_SENTENCE_LONG && fits(*h))
        .or_else(|| {
            cuts.iter()
                .find(|(h, _)| *h > FIRST_SENTENCE_LONG && fits(*h))
        })
        .map(|(_, b)| *b)
}

/// Whether a token reads as code, a URL or a path: a clause mark after it is no pause of
/// the sentence's.
fn codeish(token: &str) -> bool {
    token.contains("://")
        || token.contains("::")
        || token.contains("->")
        || token.chars().any(|c| {
            matches!(
                c,
                '/' | '\\'
                    | '='
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '<'
                    | '>'
                    | '`'
                    | '$'
                    | '_'
                    | '@'
            )
        })
}

/// Sentences joined into utterances of at most [`CHUNK_MAX`] characters: whole sentences
/// while they fit, a longer one cut at a sentence end, a comma or semicolon, a space, or
/// (a word longer than a chunk) anywhere.
pub fn chunk_more(sentences: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for s in sentences {
        for piece in split_long(s) {
            let len = cur.chars().count();
            if len == 0 {
                cur = piece;
            } else if len + 1 + piece.chars().count() <= CHUNK_MAX {
                cur.push(' ');
                cur.push_str(&piece);
            } else {
                out.push(std::mem::take(&mut cur));
                cur = piece;
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `s` in pieces of at most [`CHUNK_MAX`] characters.
fn split_long(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while rest.chars().count() > CHUNK_MAX {
        let window_end = rest
            .char_indices()
            .nth(CHUNK_MAX)
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        let window = &rest[..window_end];
        let cut = last_cut(window, &[". ", "! ", "? ", "… "])
            .or_else(|| last_cut(window, &[", ", "; ", ": "]))
            .or_else(|| window.rfind(' ').filter(|&i| i > 0).map(|i| i + 1))
            .unwrap_or(window_end);
        let (head, tail) = rest.split_at(cut);
        let head = head.trim();
        if !head.is_empty() {
            out.push(head.to_string());
        }
        rest = tail.trim_start();
    }
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}

/// The byte index just after the last of `marks` in `window` (keeping the mark's punctuation
/// with the head), if any is past its first quarter.
fn last_cut(window: &str, marks: &[&str]) -> Option<usize> {
    marks
        .iter()
        .filter_map(|m| window.rfind(m).map(|i| i + m.len() - 1))
        .filter(|&i| i >= window.len() / 4)
        .max()
}

// ---- Reading a text as it is written ----

/// Abbreviations a `.` after does not end a sentence in (lowercase, without the dot).
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "sr", "sra", "srta", "st", "vs", "etc", "approx", "no", "nr", "núm",
    "pág", "ud", "uds", "ej", "eg", "ie", "cf", "fig",
];

/// A text being written (a message's deltas), cut into pieces that read by themselves: each
/// piece is whole Markdown blocks or whole sentences of a paragraph, so [`utterances`] reads it
/// as it would read it inside the whole text (`docs/read-aloud.md`, "As it is written").
///
/// - **Where it cuts:** after a block (a blank line; a heading's, a closed code block's or a
///   thread section tag's line; before a line that starts a new top-level list item, or one
///   that ends a paragraph), and inside a plain paragraph after a sentence (`.`, `!`, `?`, `…`
///   followed by a space or a line break, not after an abbreviation, an initial or a number)
///   where no inline markup is open (code, emphasis, a link, an autolink).
/// - **Never** inside a code block whose fence is not closed yet, nor inside a list item, a
///   table, a quote or an HTML block: those wait for their end.
/// - **The whole text** ([`Streamed::finish`]): what was not handed out yet, when the
///   final text goes on from what was (whitespace aside); `None` when it doesn't (the text
///   changed): nothing more of it is read.
/// - **At most [`TEXT_MAX`] bytes** are kept, as a speaker gets at most of a final text: the
///   delta that reaches it is cut there, and what was not handed out yet of those bytes is
///   handed out with it, whatever it is in (an open code block, a table), as one last piece;
///   it is then [exhausted](Streamed::exhausted) and nothing more is taken.
/// - **Each line is read once**: what was read of the lines written whole is kept, and only
///   the line being written is read again with a new delta (a long one, past
///   [`LONG_LINE`] bytes, only once it grew by a quarter, or ended).
#[derive(Debug, Clone, Default)]
pub struct Streamed {
    text: String,
    /// Bytes of `text` handed out.
    said: usize,
    /// What was read of the lines written whole.
    scan: Scan,
    /// `text`'s length when the line being written was last read.
    scanned: usize,
    /// It reached [`TEXT_MAX`].
    full: bool,
}

/// A line being written this long is read again only once it grew by a quarter.
const LONG_LINE: usize = 4096;

/// Where [`safe_cut`] reads on: a line's start, with what the lines before it say.
#[derive(Debug, Clone, Copy, Default)]
struct Scan {
    pos: usize,
    /// The block being read (`None`: between blocks).
    kind: Option<Block>,
    block_start: usize,
    /// An open code fence: its character and length, and the block it is in (a list item's).
    fence: Option<(char, usize, Option<Block>)>,
    /// A paragraph's inline state, from its start.
    inline: Inline,
    /// The latest place to cut found, and the start of the block it is in.
    best: (usize, usize),
}

/// What a block is, as its first line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    /// A plain paragraph: cut after its sentences.
    Para,
    /// A list: cut before its next top-level item.
    List,
    /// A table, a quote, an HTML block, indented code: cut at its end only.
    Other,
}

impl Streamed {
    /// Nothing written yet.
    pub fn new() -> Streamed {
        Streamed::default()
    }

    /// The text written so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What was handed out.
    pub fn said(&self) -> &str {
        &self.text[..self.said]
    }

    /// Whether it reached [`TEXT_MAX`]: everything kept was handed out, and nothing more is
    /// taken.
    pub fn exhausted(&self) -> bool {
        self.full
    }

    /// Adds `delta`; the piece that can be read now (from where the last one ended to the
    /// latest place to cut), if there is one with something to say. The delta that reaches
    /// [`TEXT_MAX`] is cut there, and the piece is then all that was not handed out yet
    /// ([`Streamed::exhausted`]).
    pub fn push(&mut self, delta: &str) -> Option<String> {
        if self.full {
            return None;
        }
        let room = TEXT_MAX - self.text.len();
        let delta = if delta.len() > room {
            self.full = true;
            let mut end = room;
            while !delta.is_char_boundary(end) {
                end -= 1;
            }
            &delta[..end]
        } else {
            delta
        };
        self.text.push_str(delta);
        let cut = if self.full {
            self.text.len()
        } else {
            // The line being written, long and grown by little: not read again yet.
            let line = self.text.len() - self.scan.pos;
            let grown = self.text.len() - self.scanned;
            if line > LONG_LINE && grown < line / 4 && !delta.contains('\n') {
                return None;
            }
            self.scanned = self.text.len();
            safe_cut(&self.text, &mut self.scan)
        };
        if cut <= self.said {
            return None;
        }
        let mut piece = &self.text[self.said..cut];
        if self.full {
            // As a piece found to cut never starts with the blank lines before it.
            let lead = &piece[..piece.len() - piece.trim_start().len()];
            if let Some(i) = lead.rfind('\n') {
                piece = &piece[i + 1..];
            } else {
                piece = piece.trim_start();
            }
        }
        let piece = piece.to_string();
        self.said = cut;
        piece.chars().any(char::is_alphanumeric).then_some(piece)
    }

    /// The final text `full`: what of it was not handed out yet, if it goes on from what was
    /// (leading and trailing whitespace aside); `None` when it doesn't. Either way nothing
    /// more is handed out after it.
    pub fn finish(&mut self, full: &str) -> Option<String> {
        let said = self.said().trim();
        let start = full.len() - full.trim_start().len();
        let rest = if said.is_empty() {
            Some(full)
        } else {
            full[start..].strip_prefix(said)
        };
        // A piece never starts with the blank lines or spaces between it and the one before
        // (an indented line after a line break keeps its indent).
        let rest = rest.map(|rest| {
            let lead = &rest[..rest.len() - rest.trim_start().len()];
            match lead.rfind('\n') {
                Some(i) => rest[i + 1..].to_string(),
                None => rest.trim_start().to_string(),
            }
        });
        self.text = full.to_string();
        self.said = full.len();
        self.scan = Scan {
            pos: full.len(),
            block_start: full.len(),
            best: (full.len(), full.len()),
            ..Scan::default()
        };
        self.scanned = full.len();
        rest
    }
}

/// The latest place to cut `text` ([`Streamed`]), read on from `scan`: the lines written
/// whole are read once (what they say is kept in `scan`), the line being written each time.
fn safe_cut(text: &str, scan: &mut Scan) -> usize {
    let Scan {
        mut pos,
        mut kind,
        mut block_start,
        mut fence,
        mut inline,
        mut best,
    } = *scan;
    let cut = |best: &mut (usize, usize), at: usize, block: usize| {
        if at > best.0 {
            *best = (at, block);
        }
    };
    loop {
        // At a line's start, every line before it whole: what they say is kept (not after
        // the line being written).
        if pos == scan.pos || text.as_bytes().get(pos.wrapping_sub(1)) == Some(&b'\n') {
            *scan = Scan {
                pos,
                kind,
                block_start,
                fence,
                inline,
                best,
            };
        }
        if pos >= text.len() {
            break;
        }
        let (line, complete, next) = match text[pos..].find('\n') {
            Some(i) => (&text[pos..pos + i], true, pos + i + 1),
            None => (&text[pos..], false, text.len()),
        };
        if let Some((fc, flen, inside)) = fence {
            if complete && closes_fence(line, fc, flen) {
                fence = None;
                kind = inside;
                if inside.is_none() {
                    block_start = next;
                    cut(&mut best, next, next);
                }
            }
            pos = next;
            continue;
        }
        let blank = line.trim().is_empty();
        // A line that ends what comes before it, or starts a block of its own.
        let starts = line_block(line);
        match kind {
            Some(_) if blank => {
                if complete {
                    kind = None;
                    block_start = next;
                    cut(&mut best, next, next);
                }
                pos = next;
                continue;
            }
            Some(Block::List) if starts == Some(LineKind::Item) && !line.starts_with(' ') => {
                cut(&mut best, pos, pos);
                block_start = pos;
                pos = next;
                continue;
            }
            // A code block inside a list item or another block: nothing is cut in it.
            Some(k @ (Block::List | Block::Other)) => {
                if let Some(LineKind::Fence(c, n)) = starts {
                    if !complete {
                        break;
                    }
                    fence = Some((c, n, Some(k)));
                }
                pos = next;
                continue;
            }
            Some(Block::Para) if starts.is_some_and(LineKind::interrupts) => {
                cut(&mut best, pos, pos);
                kind = None;
                block_start = pos;
                // This line starts the next block: looked at again below.
            }
            Some(_) => {}
            None => {}
        }
        if kind.is_none() {
            if blank {
                if complete {
                    block_start = next;
                    cut(&mut best, next, next);
                }
                pos = next;
                continue;
            }
            block_start = pos;
            inline = Inline::default();
            match starts {
                Some(LineKind::Fence(c, n)) => {
                    // A fence is known once its line is whole (the info string may follow).
                    if !complete {
                        break;
                    }
                    fence = Some((c, n, None));
                    pos = next;
                    continue;
                }
                Some(LineKind::Heading | LineKind::Section | LineKind::Rule) => {
                    if complete {
                        block_start = next;
                        cut(&mut best, next, next);
                    }
                    pos = next;
                    continue;
                }
                Some(LineKind::Item) => kind = Some(Block::List),
                Some(LineKind::Other) => kind = Some(Block::Other),
                None => kind = Some(Block::Para),
            }
        }
        if kind == Some(Block::Para) {
            if let Some(at) = inline.sentence_ends(text, pos, pos + line.len(), complete) {
                cut(&mut best, at, block_start);
            }
        }
        pos = next;
    }
    best.0
}

/// What a line starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineKind {
    /// A code fence: its character and length.
    Fence(char, usize),
    /// An ATX heading.
    Heading,
    /// A thread section's tag (`<thread name="api">`, `</thread>`).
    Section,
    /// A thematic break.
    Rule,
    /// A list item.
    Item,
    /// A table row, a quote, an HTML block, indented code.
    Other,
}

impl LineKind {
    /// Whether a line of this kind ends a paragraph before it (an indented line, a table's or
    /// a quote's goes on with it here: cut at the paragraph's end).
    fn interrupts(self) -> bool {
        !matches!(self, LineKind::Other)
    }
}

/// What `line` starts, if it starts anything but a paragraph's text.
fn line_block(line: &str) -> Option<LineKind> {
    let t = line.trim_start();
    let indent = line.len() - t.len();
    for fc in ['`', '~'] {
        let n = t.chars().take_while(|&c| c == fc).count();
        if n >= 3 {
            return Some(LineKind::Fence(fc, n));
        }
    }
    if indent >= 4 || line.starts_with('\t') {
        return Some(LineKind::Other);
    }
    let tt = t.trim_end();
    if (tt.starts_with("<thread name=\"") && tt.ends_with("\">")) || tt == "</thread>" {
        return Some(LineKind::Section);
    }
    if t.starts_with('#') && t.trim_start_matches('#').starts_with([' ', '\t']) || t == "#" {
        return Some(LineKind::Heading);
    }
    let bare: String = tt.chars().filter(|c| !c.is_whitespace()).collect();
    if bare.len() >= 3
        && (bare.chars().all(|c| c == '-')
            || bare.chars().all(|c| c == '*')
            || bare.chars().all(|c| c == '_'))
    {
        return Some(LineKind::Rule);
    }
    if t.starts_with(['-', '*', '+']) && t[1..].starts_with([' ', '\t']) {
        return Some(LineKind::Item);
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) && t[digits..].starts_with(['.', ')']) {
        let rest = &t[digits + 1..];
        if rest.is_empty() || rest.starts_with([' ', '\t']) {
            return Some(LineKind::Item);
        }
    }
    if t.starts_with(['|', '>', '<']) {
        return Some(LineKind::Other);
    }
    None
}

/// Whether `line` closes a fence of `len` `fc`s.
fn closes_fence(line: &str, fc: char, len: usize) -> bool {
    let t = line.trim();
    t.chars().take_while(|&c| c == fc).count() >= len && t.chars().all(|c| c == fc)
}

/// A paragraph's inline markup open so far.
#[derive(Debug, Clone, Copy, Default)]
struct Inline {
    /// A code span's backticks.
    code: usize,
    /// `[` not yet closed.
    brackets: i32,
    /// Inside a link's `(destination)`: its parentheses.
    dest: i32,
    /// Inside `<...>`.
    angle: bool,
    /// Emphasis open: `*`, `**`, `_`, `__`, `~~`.
    em: bool,
    strong: bool,
    em_: bool,
    strong_: bool,
    strike: bool,
}

impl Inline {
    /// Whether nothing is open.
    fn closed(&self) -> bool {
        self.code == 0
            && self.brackets == 0
            && self.dest == 0
            && !self.angle
            && !(self.em || self.strong || self.em_ || self.strong_ || self.strike)
    }

    /// A run of `k` emphasis characters `c` opens or closes what it marks.
    fn run(&mut self, c: char, k: usize) {
        match c {
            '*' | '_' => {
                let (em, strong) = if c == '*' {
                    (&mut self.em, &mut self.strong)
                } else {
                    (&mut self.em_, &mut self.strong_)
                };
                if k % 2 == 1 {
                    *em = !*em;
                }
                if (k / 2) % 2 == 1 {
                    *strong = !*strong;
                }
            }
            '~' if k >= 2 => self.strike = !self.strike,
            _ => {}
        }
    }

    /// Reads `text[from..to]` (a line of a paragraph; `complete`: its line break follows),
    /// and the place after the last sentence end in it where nothing is open (after the
    /// space or line break that follows it), if any.
    fn sentence_ends(
        &mut self,
        text: &str,
        from: usize,
        to: usize,
        complete: bool,
    ) -> Option<usize> {
        let line = &text[from..to];
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let mut best = None;
        let mut i = 0;
        while i < chars.len() {
            let (_, c) = chars[i];
            let prev = i.checked_sub(1).map(|p| chars[p].1);
            let next = chars.get(i + 1).map(|(_, c)| *c);
            if c == '`' {
                let run = chars[i..].iter().take_while(|(_, c)| *c == '`').count();
                if self.code == 0 {
                    self.code = run;
                } else if self.code == run {
                    self.code = 0;
                }
                i += run;
                continue;
            }
            if self.code > 0 {
                i += 1;
                continue;
            }
            match c {
                '\\' => {
                    i += 2;
                    continue;
                }
                '[' => self.brackets += 1,
                ']' => {
                    self.brackets = (self.brackets - 1).max(0);
                    if next == Some('(') && self.brackets == 0 {
                        self.dest = 1;
                        i += 2;
                        continue;
                    }
                }
                '(' if self.dest > 0 => self.dest += 1,
                ')' if self.dest > 0 => self.dest -= 1,
                '<' if next.is_some_and(|n| n.is_ascii_alphabetic() || n == '/') => {
                    self.angle = true
                }
                '>' if self.angle => self.angle = false,
                '*' | '~' | '_' => {
                    let run = chars[i..].iter().take_while(|(_, x)| *x == c).count();
                    let after = chars.get(i + run).map(|(_, c)| *c);
                    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
                    // An underscore inside a word (`snake_case`) marks nothing.
                    if !(c == '_' && word(prev) && word(after)) {
                        self.run(c, run);
                    }
                    i += run;
                    continue;
                }
                _ => {}
            }
            if matches!(c, '.' | '!' | '?' | '…' | '。' | '！' | '？') && self.dest == 0 {
                // The mark's run and what closes after it (`**`, a quote, a parenthesis).
                let mut j = i + 1;
                while j < chars.len() && matches!(chars[j].1, '.' | '!' | '?' | '…') {
                    j += 1;
                }
                let mut probe = *self;
                while j < chars.len()
                    && matches!(
                        chars[j].1,
                        ')' | '"' | '\'' | '”' | '’' | '»' | '*' | '_' | '~'
                    )
                {
                    let c = chars[j].1;
                    let run = chars[j..].iter().take_while(|(_, x)| *x == c).count();
                    probe.run(c, run);
                    j += run;
                }
                let spaced = match chars.get(j) {
                    Some((_, w)) => w.is_whitespace(),
                    // The line's end: its line break, once it came.
                    None => complete,
                };
                if spaced && probe.closed() && sentence_word(&chars[..i]) {
                    // After the spaces that follow (a piece never starts with them).
                    let mut k = j;
                    while k < chars.len() && chars[k].1.is_whitespace() {
                        k += 1;
                    }
                    best = Some(match chars.get(k) {
                        Some((b, _)) => from + b,
                        None if complete => to + 1,
                        None => from + line.len(),
                    });
                }
            }
            i += 1;
        }
        best
    }
}

/// Whether the word before a `.` (the characters before it, back to a space) can end a
/// sentence: not empty, not an initial, a number, an abbreviation or a dotted word (`e.g`).
fn sentence_word(before: &[(usize, char)]) -> bool {
    let start = before
        .iter()
        .rposition(|(_, c)| c.is_whitespace())
        .map_or(0, |p| p + 1);
    let word: String = before[start..]
        .iter()
        .map(|(_, c)| *c)
        .filter(|c| {
            !matches!(
                c,
                '(' | '"' | '\'' | '“' | '‘' | '«' | '¿' | '¡' | '*' | '_'
            )
        })
        .collect();
    let letters = word.chars().filter(|c| c.is_alphanumeric()).count();
    if letters == 0 || word.contains('.') {
        return false;
    }
    if letters == 1 && word.chars().all(char::is_alphabetic) {
        return false;
    }
    if word.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    !ABBREVIATIONS.contains(&word.to_lowercase().as_str())
}

/// About how long `chunks` take to say at `wpm` words per minute (0: [`DEFAULT_WPM`]), in
/// seconds.
pub fn estimate_secs(chunks: &[String], wpm: u32) -> u64 {
    let wpm = if wpm == 0 { DEFAULT_WPM } else { wpm } as u64;
    let words: u64 = chunks
        .iter()
        .map(|c| c.split_whitespace().count() as u64)
        .sum();
    words * 60 / wpm.max(1)
}

/// The languages [`language`] tells apart, as `[speech] voices` names them.
pub const LANGUAGES: &[&str] = &["en", "es"];

/// The most common words of each of [`LANGUAGES`] that the other rarely uses: a message's
/// language is the one whose words it has more of ([`language`]).
const MARKERS: &[(&str, &[&str])] = &[
    (
        "en",
        &[
            "the", "and", "is", "are", "was", "were", "you", "your", "it", "this", "that", "of",
            "to", "in", "for", "with", "on", "have", "has", "not", "be", "will", "can", "do",
            "what", "which", "there", "they", "we", "i", "if", "or", "but", "so", "all", "now",
            "want", "need", "should", "would", "from", "at", "by", "an", "my", "me", "its",
        ],
    ),
    (
        "es",
        &[
            "el", "la", "los", "las", "y", "es", "son", "está", "están", "que", "de", "del", "en",
            "un", "una", "por", "para", "con", "no", "se", "su", "sus", "lo", "al", "como", "pero",
            "más", "ya", "hay", "este", "esta", "eso", "esto", "tu", "te", "mi", "yo", "quieres",
            "puedo", "puedes", "ahora", "también", "muy", "cuando", "donde", "qué",
        ],
    ),
];

/// The language of `text`, one of [`LANGUAGES`], when its words make it clear: the language
/// with the most of its [`MARKERS`] among them, counting `¿`, `¡` and `ñ` as Spanish, if it
/// leads by enough. `None` for text too short, mixed or in another language: the speaker's
/// default voice says it. Words a code block or a path left (`code`, file names) count for
/// neither.
pub fn language(text: &str) -> Option<&'static str> {
    let mut scores = [0u32; 2];
    for c in text.chars() {
        if matches!(c, '¿' | '¡' | 'ñ' | 'Ñ') {
            scores[1] += 2;
        }
    }
    let mut words = 0u32;
    for word in text
        .split(|c: char| !c.is_alphabetic() && c != '\'')
        .filter(|w| !w.is_empty())
    {
        words += 1;
        let w = word.to_lowercase();
        for (i, (_, list)) in MARKERS.iter().enumerate() {
            if list.contains(&w.as_str()) {
                scores[i] += 1;
            }
        }
    }
    let (best, other) = if scores[0] >= scores[1] {
        (0, scores[1])
    } else {
        (1, scores[0])
    };
    let lead = scores[best];
    // Two marker words at least, and twice the other language's: "no" or "a" alone is both.
    (words >= 3 && lead >= 2 && lead >= 2 * other.max(1)).then(|| MARKERS[best].0)
}

/// `text` cut to at most `max` bytes on a character boundary; whether it was cut.
pub fn cap_text(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_string(), false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

// ---- Wire types of `speech.*` ----

/// `[speech] read`: which of the orchestrator's texts a speaker gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadKind {
    /// The last text of a turn.
    Replies,
    /// A text before the turn's last one (before a tool call).
    Commentary,
    /// Announcements of attention items as they are raised ([`SpeechItem::Announce`]): a
    /// fixed sentence naming the thread, never what the item says. A hub older than this
    /// kind refuses an attach that names it (`unknown variant`); the speaker's link then
    /// attaches again without it.
    Attention,
}

/// `[speech] turn_from`: whose turns are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TurnsRead {
    /// Every conversation turn: yours, the orchestrator's notices, runtime follow-ups.
    #[default]
    All,
    /// Turns you started.
    Mine,
}

/// The default of `read`: both kinds.
pub fn default_read() -> Vec<ReadKind> {
    vec![ReadKind::Replies, ReadKind::Commentary]
}

/// `speech.attach` params: a speaker attaches to the hub.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechAttachParams {
    /// The speaker's device: one per machine (1-64 of `[A-Za-z0-9_-]`). A second speaker of
    /// a device attached meanwhile is `conflict`.
    pub device: String,
    /// What the speaker is called (`/read status`, `--on`): at most 64 printable characters.
    pub name: String,
    /// Its engine (`say`, `spd`, `avspeech`, `command`, `text`).
    pub engine: String,
    /// Its voice, if one is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// Whether live reading is on on this speaker for this hub.
    #[serde(default)]
    pub live: bool,
    /// Which texts it reads.
    #[serde(default = "default_read")]
    pub read: Vec<ReadKind>,
    /// Whose turns it reads.
    #[serde(default)]
    pub turn_from: TurnsRead,
    /// The last seq it read (spoken or skipped) per thread id. A thread without one starts at
    /// its head: nothing older is sent.
    #[serde(default)]
    pub watermarks: BTreeMap<String, u64>,
    /// Messages older than this many seconds after a watermark are counted (`missed`), not
    /// sent.
    #[serde(default = "default_catchup")]
    pub catchup_secs: u64,
    /// A request-only speaker (`twr speak --request-only`): it plays only what a request
    /// naming it (`speaker` or `attachment`) sends, so a request or follow naming no speaker
    /// never reaches it, and it has no feed (nothing live, no catch-up, `missed` or
    /// `orchestrator`; its ack names no orchestrator). Absent when false; a hub older than it refuses the attach (an
    /// unknown field), and the speaker stays unattached there rather than be sent requests
    /// meant for every speaker.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub request_only: bool,
}

/// The default catch-up span, in seconds.
pub fn default_catchup() -> u64 {
    120
}

impl SpeechAttachParams {
    /// Why these params are refused, if they are.
    pub fn error(&self) -> Option<String> {
        if self.device.is_empty()
            || self.device.len() > 64
            || !self
                .device
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Some("device: 1-64 of letters, digits, `_` and `-`".into());
        }
        if let Some(e) = name_error("name", &self.name, 64) {
            return Some(e);
        }
        if let Some(e) = name_error("engine", &self.engine, 32) {
            return Some(e);
        }
        if let Some(v) = &self.voice {
            if let Some(e) = name_error("voice", v, 128) {
                return Some(e);
            }
        }
        if self.watermarks.len() > WATERMARKS_MAX {
            return Some(format!("watermarks: at most {WATERMARKS_MAX}"));
        }
        if self.catchup_secs > CATCHUP_MAX {
            return Some(format!("catchup_secs: at most {CATCHUP_MAX}"));
        }
        if self.read.is_empty() {
            return Some("read: at least one of replies, commentary, attention".into());
        }
        None
    }
}

/// Why `value` is no good as `what` (1 to `max` characters, none of them a control or
/// invisible one), if it isn't.
pub fn name_error(what: &str, value: &str, max: usize) -> Option<String> {
    if value.trim().is_empty() || value.chars().count() > max || value.chars().any(invisible) {
        Some(format!("{what}: 1-{max} printable characters"))
    } else {
        None
    }
}

/// The ack of `speech.attach`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SpeechAttachAck {
    /// The orchestrator thread the feed follows, if there is one (never for a request-only
    /// speaker, which has no feed).
    pub orchestrator: Option<String>,
    /// Its head when the feed began.
    pub head: u64,
    /// This registration of the speaker: new each time a hub attaches it (again after each
    /// reconnect), never shared by another speaker, even one of the same device. A request
    /// or control naming it (`attachment`) reaches only this registration, or fails once it
    /// is gone. Absent from an older hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<String>,
}

/// What a message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MsgKind {
    /// The turn's last text.
    Reply,
    /// A text before the turn's last one.
    Commentary,
    /// Either (not told apart: the speaker reads both).
    Message,
}

/// Why a message was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// It was just said.
    Live,
    /// It was said while the speaker was away, after its watermark and within its catch-up.
    Catchup,
    /// The user asked for it (`speech.request`).
    Request,
}

/// A control sent to a speaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CtlOp {
    /// Stop now and empty the queue.
    Stop,
    /// Pause.
    Pause,
    /// Resume.
    Resume,
    /// End the current message.
    Skip,
    /// Stop, empty the queue, then read the request messages of batch `value.batch`
    /// (`value.count` of them); those of any other batch are dropped.
    Replace,
    /// Live reading on (`value: true`) or off for this hub.
    Live,
    /// Use the voice `value`.
    Voice,
    /// Speak at `value` words per minute.
    Rate,
}

/// One item of a `speech.attach` stream (`{"stream": "speech", "item": {...}}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "item", rename_all = "lowercase")]
pub enum SpeechItem {
    /// A message to read.
    Msg {
        /// Its thread.
        thread: String,
        /// The seq of its final `agent.text`.
        seq: u64,
        /// Its turn.
        turn: Option<u64>,
        /// When it was said (RFC 3339).
        ts: String,
        /// What it is.
        kind: MsgKind,
        /// Its text, as written (Markdown), at most [`TEXT_MAX`] bytes.
        text: String,
        /// Not all of it: the rest could not be loaded, or was past [`TEXT_MAX`].
        #[serde(default)]
        truncated: bool,
        /// Why it was sent.
        origin: Origin,
        /// The `speech.request` batch it belongs to (request messages only).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        batch: Option<u64>,
    },
    /// A control.
    Ctl {
        /// What to do.
        op: CtlOp,
        /// Its value (`replace`: `{batch, count}`; `live`: a bool; `voice`: a name; `rate`: words per
        /// minute).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
    /// Messages of `thread` older than the catch-up span, after the speaker's watermark: not
    /// sent, counted.
    Missed {
        /// The thread.
        thread: String,
        /// How many.
        count: u64,
        /// The newest one's seq (what the watermark moves to once this is handled).
        upto: u64,
    },
    /// The feed now follows another orchestrator thread (`/orch`, `/clear`).
    Orchestrator {
        /// The new orchestrator thread.
        thread: String,
    },
    /// Something needs the user: a fixed sentence of the hub's naming a thread
    /// ([`announcement`]), sent live only to a speaker that reads [`ReadKind::Attention`]
    /// (never in a catch-up, never counted in `missed`, no watermark). One waiting with the
    /// same `key` on the speaker is replaced by it.
    Announce {
        /// What it is about (the hub sends its thread's id): an announcement waiting with this
        /// key is replaced, and a [`SpeechItem::Retract`] of it drops it.
        key: String,
        /// What to say, at most [`ANNOUNCE_MAX`] characters.
        text: String,
    },
    /// What the announcement `key` said is no longer true (every item it was about was
    /// answered or withdrawn): dropped if it waits, left to end if it is being said.
    Retract {
        /// The announcement's key.
        key: String,
    },
    /// A follow (`speech.request` with `follow`) begins: stop, empty the queue and read its
    /// messages next, as their [`SpeechItem::Part`]s come (batch `batch`, as a `replace` of
    /// it would; a speaker older than follows skips this and its parts). Sent as the hub takes
    /// the request, before anything the feed sends after it: a live message of the turn
    /// coming later is the follow's to read, not read again. The follow lasts until its
    /// [`SpeechItem::FollowEnd`], a `stop`, or another request (or follow) to the speaker.
    Follow {
        /// The thread.
        thread: String,
        /// The turn followed.
        turn: u64,
        /// Its batch.
        batch: u64,
    },
    /// More of message `n` (from 0) of follow `batch`: Markdown that reads by itself (whole
    /// blocks, or whole sentences of a paragraph, never inside a code block: [`Streamed`]), in
    /// order. A message's first part starts it, after the follow's messages before it.
    Part {
        /// The follow's batch.
        batch: u64,
        /// Which of its messages.
        n: u32,
        /// The seq of the message's first delta, then of its final text once stored.
        seq: u64,
        /// The text (may be empty: an `end` alone).
        #[serde(default)]
        text: String,
        /// Nothing more of this message comes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        end: bool,
        /// With `end`: not all of it was sent (the text changed from what was read, or was too
        /// long); the speaker says so.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        truncated: bool,
        /// With `end`: what of it was not said yet is dropped (the user took the turn back).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        drop: bool,
    },
    /// Follow `batch` is over: nothing more of it comes (the turn ended, was taken back or
    /// is not read, its thread stopped, or the follow timed out). Its messages that came
    /// are still read. Not sent once a `stop` or another request replaced the follow.
    #[serde(rename = "follow_end")]
    FollowEnd {
        /// The follow's batch.
        batch: u64,
    },
}

/// The longest announcement ([`SpeechItem::Announce`]), in characters.
pub const ANNOUNCE_MAX: usize = 160;

/// The longest thread name an announcement says, in characters.
pub const ANNOUNCE_NAME_MAX: usize = 64;

/// What an announcement says when `what` needs the user on the thread called `who`
/// (`hub`: the hub's own thread, whose questions are "which thread did you mean?" and the
/// orchestrator's proposals): a fixed sentence and the name, cleaned ([`clean`]) and cut to
/// [`ANNOUNCE_NAME_MAX`], never the item's own words. `api needs your permission`, `twr has a
/// question for you`.
pub fn announcement(what: crate::notify::NotifyEvent, who: &str, hub: bool) -> String {
    use crate::notify::NotifyEvent as N;
    if hub {
        return match what {
            N::Offline => "twr has no internet connection".into(),
            _ => "twr has a question for you".into(),
        };
    }
    let name: String = clean(who).trim().chars().take(ANNOUNCE_NAME_MAX).collect();
    let name = if name.trim().is_empty() {
        "a thread".to_string()
    } else {
        name.trim().to_string()
    };
    let says = match what {
        N::Permission => "needs your permission",
        N::Question | N::Confirm => "has a question",
        N::Error => "failed",
        N::Review => "needs your review",
        N::Hung => "seems hung",
        N::Offline => "has no internet connection",
        N::Stalled => "is stalled",
        N::Report => "finished",
        N::Reply => "replied",
    };
    let text = format!("{name} {says}");
    text.chars().take(ANNOUNCE_MAX).collect()
}

/// What a speaker is playing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Playing {
    /// The message's thread.
    pub thread: String,
    /// The message's seq.
    pub seq: u64,
    /// The utterance being said, from 1.
    pub chunk: u32,
    /// Of how many.
    pub of: u32,
    /// The utterance's words, for this machine's own observers (`twr speak --control
    /// stdio`, a phone's speaker): never sent to a hub, nor read from one.
    #[serde(skip)]
    pub text: Option<String>,
}

/// `speech.state` params: what a speaker reports about itself, on the connection it attached
/// on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechStateParams {
    /// What it plays from this hub, if anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playing: Option<Playing>,
    /// Messages of this hub waiting.
    #[serde(default)]
    pub queued: u32,
    /// The position in the batch `/read N` asked for, if it plays one: (n, of).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<(u32, u32)>,
    /// Paused.
    #[serde(default)]
    pub paused: bool,
    /// Live reading on for this hub.
    #[serde(default)]
    pub live: bool,
    /// Its voice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// Its rate, words per minute (0: the engine's default).
    #[serde(default)]
    pub rate: u32,
    /// What went wrong, one line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// A follow of this hub is under way ([`SpeechItem::Follow`]): from the moment the speaker
    /// got it until it is over ([`SpeechItem::FollowEnd`], a `stop`, another request) and
    /// what came of it was said, also while nothing plays between two of its messages.
    /// Absent when false (only a hub that follows ever makes it true).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub following: bool,
    /// The follow (its batch) that ended on the speaker before its end came, by anything but
    /// this hub: the user stopped it on the speaker itself (`s` in `twr speak`, `stop` on its
    /// control input), another hub's request, follow or stop replaced it, or the engine
    /// failed. The hub sends it nothing more of it.
    /// The last one stopped so, until the speaker detaches; absent before. Only a speaker sent
    /// a follow ever reports it (so only to a hub that follows), and `speech.status` never
    /// shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_follow: Option<u64>,
}

/// `speech.request` params: read messages now.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechRequestParams {
    /// The thread (id, name or alias); the orchestrator by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// The last this many messages (1 to [`REQUEST_MAX`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<u32>,
    /// The message whose final `agent.text` has this seq.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// Only the speaker named so (its name or device).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

/// `speech.request` params as the hub takes them: [`SpeechRequestParams`]'s, and following a
/// turn's answer as it is written (`follow`). A hub older than `follow` refuses it as an
/// unknown field (`bad_request`): a client then asks again once the answer is stored.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechReadParams {
    /// The thread (id, name or alias); the orchestrator by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// The last this many messages (1 to [`REQUEST_MAX`]). Not with `follow`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<u32>,
    /// The message whose final `agent.text` (or a delta of it) has this seq; with `follow`,
    /// the turn of the event with this seq.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// With `follow`: the turn to follow (one that has not started yet is waited for, up to
    /// [`FOLLOW_START_SECS`]). Without `turn` and `seq`: the thread's turn running now, else
    /// its last one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    /// With `follow`: stream only items that started after this sequence. Read items that
    /// started earlier whole if their final is past it, even if the turn already ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<u64>,
    /// Read the turn's answer as it is written ([`SpeechItem::Follow`]), from its start;
    /// once the turn ended, its answer as stored.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follow: bool,
    /// Only the speaker named so (its name or device).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    /// Only the speaker of this attachment ([`SpeechAttachAck::attachment`]), never another of
    /// the same device: once it is gone (detached, replaced), the request fails (`not_found`,
    /// "speaker is gone") and nothing is read anywhere. A hub without `attachment` in its
    /// `features` refuses it (an unknown field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<String>,
}

impl From<SpeechRequestParams> for SpeechReadParams {
    fn from(p: SpeechRequestParams) -> SpeechReadParams {
        SpeechReadParams {
            thread: p.thread,
            last: p.last,
            seq: p.seq,
            speaker: p.speaker,
            ..Default::default()
        }
    }
}

/// What a hub's `speech.*` does beyond the first version, as `speech.status` lists it
/// (`features`): `follow`, [`SpeechReadParams::follow`] and the items it sends;
/// `follow-after`, [`SpeechReadParams::after`];
/// `attachment`, [`SpeechAttachAck::attachment`] and requests and controls aimed at one
/// ([`SpeechReadParams::attachment`], [`SpeechControlParams::attachment`]).
pub const FEATURES: &[&str] = &["follow", "attachment", "follow-after"];

/// How long a follow waits for its turn to start, in seconds.
pub const FOLLOW_START_SECS: u64 = 120;

/// The longest a follow reads a turn for, in seconds: its end is sent then, the rest of the
/// answer not read.
pub const FOLLOW_MAX_SECS: u64 = 3600;

/// `speech.request`'s answer.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SpeechRequestResult {
    /// The messages sent (with `follow`: those of a turn that had ended; 0 while following).
    pub count: u32,
    /// The speakers they were (or a follow's are) sent to.
    pub speakers: u32,
    /// The thread read.
    pub thread: String,
    /// The turn followed (`follow` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    /// `follow` only: the turn had not ended, and the hub reads its answer as it comes,
    /// nothing more to ask; `false`, it had ended and `count` messages of its answer were sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub following: Option<bool>,
    /// Following, and the thread's runtime marks its answer as it streams (Codex): it is read
    /// from its first sentence on. `false`: the runtime tells its answer only once it is
    /// stored (the turn's last text), read then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streaming: Option<bool>,
}

/// `speech.control` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpeechControlParams {
    /// What to do (not `replace`: that is `speech.request`'s).
    pub op: CtlOp,
    /// Its value (`live`: a bool; `voice`: a name; `rate`: words per minute, 80-500).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// Only the speaker named so (its name or device).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    /// Only the speaker of this attachment, as [`SpeechReadParams::attachment`]: once it is
    /// gone, the control fails (`not_found`, "speaker is gone") and reaches no speaker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<String>,
}

impl SpeechControlParams {
    /// Why these params are refused, if they are.
    pub fn error(&self) -> Option<String> {
        match (self.op, &self.value) {
            (CtlOp::Replace, _) => Some("op: replace is speech.request's".into()),
            (CtlOp::Live, Some(Value::Bool(_))) => None,
            (CtlOp::Live, _) => Some("live takes value true or false".into()),
            (CtlOp::Voice, Some(Value::String(v))) => name_error("voice", v, 128),
            (CtlOp::Voice, _) => Some("voice takes a name".into()),
            (CtlOp::Rate, Some(v)) if v.as_u64().is_some_and(|r| (80..=500).contains(&r)) => None,
            (CtlOp::Rate, _) => Some("rate takes 80 to 500 words per minute".into()),
            (_, None) => None,
            (_, Some(_)) => Some("this op takes no value".into()),
        }
    }
}

/// `speech.control`'s answer.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SpeechControlResult {
    /// The speakers it was sent to.
    pub speakers: u32,
}

/// One attached speaker, as `speech.status` lists it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SpeakerStatus {
    /// Its device.
    pub device: String,
    /// Its name.
    pub name: String,
    /// Its engine.
    pub engine: String,
    /// When it attached (RFC 3339).
    pub since: String,
    /// What it last reported (live as it attached until then).
    #[serde(flatten)]
    pub state: SpeechStateParams,
}

/// `speech.status`'s answer.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SpeechStatus {
    /// The attached speakers, in the order they attached.
    pub speakers: Vec<SpeakerStatus>,
    /// The id of the workspace this hub serves (`default` for the root's), as a speaker
    /// names it (`twr speak --control stdio`'s `attached` line). Empty from an older hub.
    #[serde(default)]
    pub workspace: String,
}

/// A line of `twr speech feed --proto` on its stdout (what `twr speak --ssh` reads).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProxyOut {
    /// The first line: the proxy's version, its host and its workspaces.
    Hello {
        /// The proxy protocol (1).
        proxy: u32,
        /// The host's name.
        host: String,
        /// The workspaces it serves.
        workspaces: Vec<String>,
    },
    /// A workspace's hub is connected (again): attach to it now (a connection made before
    /// is gone).
    Up {
        /// The workspace.
        ws: String,
        /// Always true.
        up: bool,
    },
    /// A workspace's hub is not running (or went away): retried.
    Down {
        /// The workspace.
        ws: String,
        /// Always true.
        down: bool,
    },
    /// A line from a workspace's hub (a response or a stream item), as the hub sent it.
    Line {
        /// The workspace.
        ws: String,
        /// The line.
        msg: Value,
    },
}

/// A line `twr speak --ssh` writes to `twr speech feed --proto`'s stdin: a request for a
/// workspace's hub. Only `speech.attach` and `speech.state` are passed on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyIn {
    /// The workspace.
    pub ws: String,
    /// The request id.
    pub id: u64,
    /// The method.
    pub method: String,
    /// Its params.
    #[serde(default)]
    pub params: Value,
}

/// The methods the proxy passes on.
pub const PROXY_METHODS: &[&str] = &["speech.attach", "speech.state"];

/// The proxy protocol version.
pub const PROXY_VERSION: u32 = 1;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn says(md: &str) -> Vec<String> {
        sentences(md, &SpeakOpts::default())
    }

    #[test]
    fn a_messages_language_is_told_from_its_words() {
        let en = "I reviewed the change. The new speaker engine compiles on both platforms, \
                  and all seventy-four tests pass. Want me to fix both now?";
        let es = "Revisé el cambio. El nuevo motor de voz compila en las dos plataformas y \
                  pasan las setenta y cuatro pruebas. ¿Quieres que arregle ambas ahora?";
        assert_eq!(language(en), Some("en"));
        assert_eq!(language(es), Some("es"));
        // Short, Spanish by its marks alone.
        assert_eq!(language("¿Listo? Sí, mañana"), Some("es"));
        assert_eq!(
            language("Done. Tests pass and the build is green."),
            Some("en")
        );
        // Too short, mixed, or neither: the default voice.
        assert_eq!(language("ok"), None);
        assert_eq!(language("No"), None);
        assert_eq!(language("src/main.rs compiles"), None);
        assert_eq!(language("Le chat est sur la table, mais pas ici."), None);
        assert_eq!(
            language("The build is green. El script de instalación está listo."),
            None
        );
        // English words in a Spanish message (a file, a command) don't make it English.
        assert_eq!(
            language("Ya está: el script install-omarchy.sh descarga espeak y la app compila."),
            Some("es")
        );
    }

    fn turn(from: TurnFrom, twr: Option<Value>) -> TurnStarted {
        TurnStarted {
            prompt: "p".into(),
            from,
            ext: twr.map(|t| {
                let mut m = crate::event::JsonMap::new();
                m.insert("twr".into(), t);
                m
            }),
            ..Default::default()
        }
    }

    #[test]
    fn maintenance_turns_never_speak() {
        assert!(speakable_turn(&turn(TurnFrom::User, None)));
        assert!(speakable_turn(&turn(TurnFrom::Runtime, None)));
        assert!(speakable_turn(&turn(
            TurnFrom::Orchestrator,
            Some(json!({"notice": true, "watches_fired": ["w1"]}))
        )));
        for k in SILENT_MARKERS {
            let t = turn(
                TurnFrom::Orchestrator,
                Some(json!({ *k: true, "notice": true })),
            );
            assert!(!speakable_turn(&t), "{k}");
            let t = turn(TurnFrom::User, Some(json!({ *k: {"x": 1} })));
            assert!(!speakable_turn(&t), "{k} object");
        }
        // A marker present but null or false says nothing.
        assert!(speakable_turn(&turn(
            TurnFrom::User,
            Some(json!({"handoff": null, "compact": false}))
        )));
        // A moved thread's next message: its handoff goes before its prompt; it is a message.
        assert!(speakable_turn(&turn(
            TurnFrom::User,
            Some(json!({"runtime_handoff": "<twr-handoff>…</twr-handoff>", "resumes": "s1"}))
        )));
        // Not hydrated: a part of `ext` in the blob store could hide a marker.
        assert!(!speakable_turn(&turn(
            TurnFrom::User,
            Some(json!({"handoff_ref": "sha256:00"}))
        )));
        let mut t = turn(TurnFrom::User, None);
        let mut ext = crate::event::JsonMap::new();
        ext.insert("twr_ref".into(), json!("sha256:00"));
        t.ext = Some(ext);
        assert!(!speakable_turn(&t));
        assert!(turn_is_users(&turn(TurnFrom::User, None)));
        assert!(!turn_is_users(&turn(TurnFrom::Orchestrator, None)));
    }

    #[test]
    fn markup_goes_and_words_stay() {
        assert_eq!(
            says("## Done\n\nI **fixed** the _bug_ in `parse()`.\n\n> quoted text"),
            vec!["Done.", "I fixed the bug in parse().", "quoted text."]
        );
        assert_eq!(
            says("- one\n- two\n\n1. first\n2. second"),
            vec!["one.", "two.", "1. first.", "2. second."]
        );
        assert_eq!(
            says("- [x] build\n- [ ] test"),
            vec!["Done: build.", "To do: test."]
        );
    }

    #[test]
    fn separators_are_pauses_not_words() {
        assert_eq!(
            says("Miraría **Bosch**: Longvie · Domec · Bosch"),
            vec!["Miraría Bosch: Longvie, Domec, Bosch."]
        );
        assert_eq!(
            says("api | web • docs / tests — done"),
            vec!["api, web, docs, tests, done."]
        );
        assert_eq!(says("· first ·"), vec!["first."]);
        assert_eq!(says("Done. · Next"), vec!["Done. Next."]);
        // Inside a word or a number they stay: they are not separators there.
        assert_eq!(
            says("l·l and/or -5 well-known 3–4"),
            vec!["l·l and/or -5 well-known 3–4."]
        );
        // A table row's cells keep their commas.
        assert_eq!(
            says("| a | b |\n|---|---|\n| 1 | 2 |"),
            vec!["Table, 1 row.", "a, b.", "1, 2."]
        );
    }

    #[test]
    fn a_link_in_the_prose_reads_as_its_text() {
        assert_eq!(
            says("I checked [Longvie](https://www.longvie.com/hornos/) and it's open."),
            vec!["I checked Longvie and it's open."]
        );
        // Even when it ends the sentence, or more follows: it is part of what is said.
        assert_eq!(
            says("Mejor [Longvie](https://longvie.com) o [Domec](https://domec.com.ar). ¿Cuál?"),
            vec!["Mejor Longvie o Domec. ¿Cuál?"]
        );
        assert_eq!(
            says("Here are the stores: [A](https://a.dev), [B](https://b.dev)."),
            vec!["Here are the stores: A, B."]
        );
        // A list item that says more than its link.
        assert_eq!(
            says("- [Longvie](https://longvie.com): hornos\n- [Domec](https://domec.com.ar) is cheaper"),
            vec!["Longvie: hornos.", "Domec is cheaper."]
        );
        // A parenthesis that says more than a reference.
        assert_eq!(
            says("Buy one (I like [Bosch](https://bosch.com)) today."),
            vec!["Buy one (I like Bosch) today."]
        );
        // A label with words and a URL keeps its words; an image reads as "image" and its alt.
        assert_eq!(
            says("Then [Retry https://api.example first](https://docs.example) now."),
            vec!["Then Retry first now."]
        );
        assert_eq!(
            says("The [![CI](b.svg)](https://u.dev) badge"),
            vec!["The image CI badge."]
        );
        assert_eq!(says("![logo](x.png) Done"), vec!["image logo Done."]);
        // A link's label is cleaned like any text: no controls, invisibles or pictographs.
        let s = says("Say [ok\u{202E}evil\u{200B} 🚀 \u{7}go](https://x.dev) now");
        assert_eq!(s, vec!["Say okevil go now."]);
        // A table cell's link reads as its text.
        assert_eq!(
            says("| a |\n|---|\n| [X](https://x.dev) |"),
            vec!["Table, 1 row.", "a.", "X."]
        );
    }

    #[test]
    fn a_trailing_reference_link_is_not_read() {
        // A parenthesis of links, with a lead word or none.
        assert_eq!(
            says("The oven is open on Sundays (see [docs](https://x.dev/a))."),
            vec!["The oven is open on Sundays."]
        );
        assert_eq!(
            says("Prices rose ([Clarín](https://c.ar), [La Nación](https://ln.ar)) this year."),
            vec!["Prices rose this year."]
        );
        // After the last sentence, with or without a lead word.
        assert_eq!(
            says("Longvie is open. Source: [Longvie](https://longvie.com)"),
            vec!["Longvie is open."]
        );
        assert_eq!(
            says("Done. [PR #12](https://github.com/x/y/pull/12)"),
            vec!["Done."]
        );
        assert_eq!(
            says(
                "Miraría **Bosch**. [Longvie](https://www.longvie.com/hornos/) · \
                 [Domec](https://domec.com.ar/) · [Bosch](https://www.bosch-home.com/ar/)"
            ),
            vec!["Miraría Bosch."]
        );
        assert_eq!(
            says("It works.\n\nSee also: [docs](https://a.dev) and [FAQ](https://b.dev)."),
            vec!["It works."]
        );
        assert_eq!(
            says("Fuentes: [Clarín](https://c.ar)"),
            Vec::<String>::new()
        );
        // A list of links, bulleted or numbered.
        assert_eq!(
            says("Options are below.\n\n- [Longvie](https://a.dev)\n- [Domec](https://b.dev)"),
            vec!["Options are below."]
        );
        assert_eq!(
            says("Read:\n\n1. [One](https://a.dev)\n2. [Two](https://b.dev)"),
            vec!["Read:"]
        );
    }

    #[test]
    fn links_urls_and_paths_read_short() {
        // A bare URL, an autolink or a link labelled with its own URL is not read; a
        // sentence's punctuation after it stays.
        assert_eq!(
            says("Go to https://www.github.com/x/y?q=1 for it."),
            vec!["Go to for it."]
        );
        assert_eq!(says("<https://mosh.org/#faq>"), Vec::<String>::new());
        assert_eq!(
            says("Docs: https://x.dev/a, then (www.longvie.com/hornos). Done"),
            vec!["Docs: then. Done."]
        );
        assert_eq!(
            says("Mira [Longvie](https://www.longvie.com/hornos/) en <https://longvie.com> hoy."),
            vec!["Mira Longvie en hoy."]
        );
        assert_eq!(
            says("Ok. [https://a.dev/x](https://a.dev/x) and [www.b.dev](https://www.b.dev) HTTPS://C.DEV"),
            vec!["Ok."]
        );
        // Not URLs: a bare `www`, a domain without `www.`.
        assert_eq!(says("www and longvie.com"), vec!["www and longvie.com."]);
        assert_eq!(
            says("Edited /home/me/code/twr/crates/twr-tui/src/app.rs:1301 and src/lib.rs."),
            vec!["Edited src/app.rs, line 1301 and src/lib.rs."]
        );
        assert_eq!(
            says("in crates/twr-core/src/speech.rs:12:5"),
            vec!["in src/speech.rs, line 12."]
        );
        let full = SpeakOpts {
            paths: PathMode::Full,
            ..Default::default()
        };
        assert_eq!(sentences("in /a/b/c/d.rs", &full), vec!["in /a/b/c/d.rs."]);
        assert_eq!(says("api → web"), vec!["api to web."]);
    }

    #[test]
    fn code_is_announced_read_or_skipped() {
        let md = "Run this:\n\n```rust\nfn main() {}\n\nlet x = 1;\n```\n\nThen `cargo test --workspace --locked --no-fail-fast -- something`.";
        assert_eq!(
            says(md),
            vec!["Run this:", "Code block, 2 lines, rust.", "Then code."]
        );
        let read = SpeakOpts {
            code: CodeMode::Read,
            ..Default::default()
        };
        assert_eq!(
            sentences(md, &read),
            vec!["Run this:", "fn main() {}.", "let x = 1;", "Then code."]
        );
        let skip = SpeakOpts {
            code: CodeMode::Skip,
            ..Default::default()
        };
        assert_eq!(sentences(md, &skip), vec!["Run this:", "Then code."]);
    }

    #[test]
    fn thread_sections_read_with_their_names() {
        let md = "Two updates.\n<thread name=\"api\">\nThe build passed.\nAll green.\n</thread>\n<thread name=\"web\">\n\nDeployed.\n\n</thread>\nThat's all.";
        assert_eq!(
            says(md),
            vec![
                "Two updates.",
                "api:",
                "The build passed. All green.",
                "web:",
                "Deployed.",
                "That's all."
            ]
        );
        // Only a tag alone on its line is one.
        assert_eq!(
            says("it said <thread name=\"x\"> inline"),
            vec!["it said inline."]
        );
        // A `<` that starts no tag is text.
        assert_eq!(
            says("<details>\n<summary>Why</summary>\nlatency < 5 ms when warm\n</details>"),
            vec!["Why latency < 5 ms when warm."]
        );
        // Any other HTML block is read without its tags, the text after it too.
        assert_eq!(
            says("<details>\nThe summary <!-- hidden --> stays.\n</details>\n\nNext."),
            vec!["The summary stays.", "Next."]
        );
    }

    #[test]
    fn tables_read_row_by_row() {
        let md = "| thread | state |\n|---|---|\n| api | done |\n| web | running |";
        assert_eq!(
            says(md),
            vec![
                "Table, 2 rows.",
                "thread, state.",
                "api, done.",
                "web, running."
            ]
        );
    }

    #[test]
    fn invisible_and_pictographs_are_dropped() {
        let md = "ok\u{202E}evil\u{200B} ✅ done ━━━ \u{1b}[31mred\u{7} 🚀";
        let s = says(md);
        assert_eq!(s.len(), 1);
        let s = &s[0];
        assert!(
            !s.chars()
                .any(|c| c.is_control() || invisible(c) || pictograph(c)),
            "{s:?}"
        );
        assert!(
            s.contains("evil") && s.contains("done") && s.contains("red"),
            "{s:?}"
        );
        assert_eq!(clean("a\tb\nc\u{0}d\u{9b}e"), "a b cde");
        assert!(says("━━━ 🚀 ✅").is_empty());
    }

    #[test]
    fn chunks_are_bounded_and_keep_every_word() {
        let long = "word ".repeat(400) + "end.";
        let sentence = format!("First sentence. {long} Second, with a comma; and more.");
        let chunks = utterances(&sentence, &SpeakOpts::default());
        assert!(chunks.len() > 1);
        for c in &chunks {
            assert!(c.chars().count() <= CHUNK_MAX, "{}", c.len());
            assert!(!c.is_empty());
        }
        let words: Vec<&str> = chunks.iter().flat_map(|c| c.split_whitespace()).collect();
        let want: Vec<&str> = sentence.split_whitespace().collect();
        assert_eq!(words, want);
        // A word longer than a chunk is cut anywhere, on a char boundary.
        let huge = "é".repeat(CHUNK_MAX * 2 + 7);
        let c = chunk(std::slice::from_ref(&huge));
        assert_eq!(c.concat(), huge);
        assert!(c.iter().all(|x| x.chars().count() <= CHUNK_MAX));
        // Short sentences share a chunk.
        assert_eq!(
            chunk(&["One.".into(), "Two.".into()]),
            vec!["One. Two.".to_string()]
        );
    }

    /// A long first sentence's first chunk is cut at a clause; a short one, numbers, URLs,
    /// paths and code are not cut; later chunks are as before.
    #[test]
    fn a_long_first_sentence_is_cut_at_a_clause() {
        let es = "Revisé el módulo de pagos que mencionaste ayer por la tarde, y encontré dos errores en la validación de tarjetas. Ya los arreglé.";
        let c = utterances(es, &SpeakOpts::default());
        assert_eq!(
            c[0],
            "Revisé el módulo de pagos que mencionaste ayer por la tarde,"
        );
        assert_eq!(
            c[1],
            "y encontré dos errores en la validación de tarjetas. Ya los arreglé."
        );
        let words: Vec<&str> = c.iter().flat_map(|c| c.split_whitespace()).collect();
        assert_eq!(words, es.split_whitespace().collect::<Vec<_>>());
        // Short first sentence: whole chunks, as before.
        let short = "Listo, ya está. Ahora reviso el resto de los archivos, uno por uno, y te aviso cuando termine con todos ellos.";
        assert_eq!(utterances(short, &SpeakOpts::default()), vec![short]);
        // Spanish marks: before an opening ¿, after a semicolon.
        let q = "Terminé de revisar los cambios del instalador para Omarchy y del script de arranque ¿quieres que los publique ahora?";
        let c = chunk(&[q.to_string()]);
        assert_eq!(
            c[0],
            "Terminé de revisar los cambios del instalador para Omarchy y del script de arranque"
        );
        assert!(c[1].starts_with("¿quieres"));
        let semi = "Ya revisé las pruebas del paquete de voz; fallan dos de ellas por un tiempo de espera demasiado corto.";
        assert_eq!(
            chunk(&[semi.to_string()])[0],
            "Ya revisé las pruebas del paquete de voz;"
        );
        // Never between numbers, inside parentheses, or after code, a URL or a path.
        for s in [
            "The totals for the three runs were 1, 2 and 3 seconds which is far below the budget we set for it.",
            "The new build (which compiles on macOS, Linux and Omarchy too) passes every test that we have in the suite.",
            "I changed src/speech.rs, crates/twr-core/src/lib.rs and the docs so that the first chunk is shorter.",
            "Call speak(text, prefs), then wait for the future to end before you start the next chunk of the reply.",
        ] {
            let c = chunk(&[s.to_string()]);
            assert!(
                !c[0].ends_with("1,")
                    && !c[0].ends_with("macOS,")
                    && !c[0].ends_with("speech.rs,")
                    && !c[0].ends_with("prefs),"),
                "{c:?}"
            );
        }
        // A cut needs a clause of some length on both sides.
        let tiny = "Sí, the change you asked for is in and every test passes on both platforms that we support now";
        assert_eq!(chunk(&[tiny.to_string()]).len(), 1);
    }

    /// Feeds `deltas` to a [`Streamed`]; the pieces handed out.
    fn stream(deltas: &[&str]) -> (Streamed, Vec<String>) {
        let mut s = Streamed::new();
        let out = deltas.iter().filter_map(|d| s.push(d)).collect();
        (s, out)
    }

    /// One character at a time, as a runtime may stream it.
    fn by_char(text: &str) -> Vec<String> {
        text.chars().map(String::from).collect()
    }

    /// A code block that never closes (or one huge table) is no place to cut: at most
    /// [`TEXT_MAX`] bytes of it are kept, as of a final text, and handed out as one last
    /// piece once it is reached; nothing more is taken.
    #[test]
    fn a_streamed_text_keeps_at_most_text_max() {
        for open in ["```rust\n", "| a | b |\n|---|---|\n"] {
            let mut s = Streamed::new();
            let mut pieces = Vec::new();
            pieces.extend(s.push("Here it is. \n\n"));
            pieces.extend(s.push(open));
            let line = if open.starts_with('|') {
                "| x. y | z. w |\n"
            } else {
                "let x = 1; // one. Two.\n"
            };
            let mut n = 0;
            while !s.exhausted() {
                if let Some(p) = s.push(line) {
                    pieces.push(p);
                }
                n += 1;
                assert!(n < TEXT_MAX, "never exhausted");
            }
            assert_eq!(s.text().len(), TEXT_MAX);
            assert_eq!(pieces.len(), 2, "{open}");
            assert_eq!(pieces[0], "Here it is. \n\n");
            assert!(pieces[1].starts_with(open), "{open}");
            assert_eq!(pieces.concat().len(), TEXT_MAX);
            assert_eq!(s.said().len(), TEXT_MAX);
            assert_eq!(s.push(line), None);
            assert_eq!(s.push("\n```\n\nMore. "), None);
            assert_eq!(s.text().len(), TEXT_MAX, "nothing more is taken");
        }
        // The delta that reaches it is cut on a character boundary.
        let mut s = Streamed::new();
        s.push("```\n");
        s.push(&"a".repeat(TEXT_MAX - 5));
        assert!(!s.exhausted());
        let piece = s.push("ñññ").unwrap();
        assert!(s.exhausted());
        assert_eq!(s.text().len(), TEXT_MAX - 1);
        assert!(piece.ends_with('a'));
    }

    /// Each line is read once, and a long line being written only as it grows by a quarter:
    /// a text of [`TEXT_MAX`] bytes streamed a few bytes at a time is read in time linear in
    /// it, not once per delta.
    #[test]
    fn a_long_streamed_text_is_read_in_bounded_time() {
        let texts = [
            // An open code block.
            format!("```\n{}", "x = 1 # a. b\n".repeat(TEXT_MAX / 14)),
            // One long line with no sentence end in it.
            format!("Start {}", "word, ".repeat(TEXT_MAX / 6)),
            // A long list item.
            format!("- {}", "item text and more, ".repeat(TEXT_MAX / 20)),
        ];
        let begun = std::time::Instant::now();
        for text in &texts {
            let mut s = Streamed::new();
            let bytes = text.as_bytes();
            let mut at = 0;
            while at < bytes.len() && !s.exhausted() {
                let mut end = (at + 3).min(bytes.len());
                while !text.is_char_boundary(end) {
                    end += 1;
                }
                s.push(&text[at..end]);
                at = end;
            }
        }
        // Re-reading from the block's start with each delta took 30 s here (debug build).
        assert!(
            begun.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            begun.elapsed()
        );
        // A long line's sentence end is still found, once it grew, or at its end.
        let mut s = Streamed::new();
        let long = "word ".repeat(LONG_LINE / 5 + 10);
        assert_eq!(s.push(&long), None);
        assert_eq!(s.push("end. Then"), None, "grown by little: not read yet");
        let piece = s.push(" more\n").unwrap();
        assert!(piece.ends_with("end. "), "{piece}");
    }

    #[test]
    fn a_streamed_text_is_cut_after_whole_sentences() {
        let (_, p) = stream(&["Hello", " world. This", " is more"]);
        assert_eq!(p, vec!["Hello world. "]);
        let (mut s, p) = stream(&["Done. ", "Next"]);
        assert_eq!(p, vec!["Done. "]);
        assert_eq!(s.finish("Done. Next one.").as_deref(), Some("Next one."));
        // Abbreviations, initials, numbers and versions are no sentence end.
        for t in [
            "Use e.g. this one",
            "Ask J. Smith now",
            "Use v1.2. Then",
            "See no. 4 here",
        ] {
            let (_, p) = stream(&[t, " and"]);
            assert!(p.is_empty(), "{t}: {p:?}");
        }
        // Not inside open markup.
        for t in [
            "Run `a. b` now. ",
            "It **is. done** now. ",
            "See [the docs. here](https://x.dev/a. b) now. ",
        ] {
            let (_, p) = stream(&[t, "x"]);
            assert_eq!(p, vec![t.to_string()], "{t}");
        }
        let (_, p) = stream(&["It **is. done", " still"]);
        assert!(p.is_empty(), "{p:?}");
        // A sentence end needs the space after it.
        let (_, p) = stream(&["Hello."]);
        assert!(p.is_empty());
        let (_, p) = stream(&["Hello.", "\n"]);
        assert_eq!(p, vec!["Hello.\n"]);
        // Spanish.
        let (_, p) = stream(&["¿Listo? Sí, ", "ya está"]);
        assert_eq!(p, vec!["¿Listo? "]);
    }

    #[test]
    fn a_streamed_code_block_is_never_cut_open() {
        let text = "Run this:\n\n```sh\ncargo test. It works.\n\nmore\n```\n\nThen go.";
        let mut s = Streamed::new();
        let mut pieces = Vec::new();
        let mut open_at = Vec::new();
        for d in by_char(text) {
            if let Some(p) = s.push(&d) {
                open_at.push(s.said().matches("```").count());
                pieces.push(p);
            }
        }
        // Every piece ends with its fences closed.
        assert!(open_at.iter().all(|n| n % 2 == 0), "{pieces:?}");
        assert_eq!(pieces[0], "Run this:\n\n");
        assert!(pieces
            .iter()
            .any(|p| p.contains("```sh") && p.contains("more\n```")));
        assert_eq!(s.finish(text).as_deref(), Some("Then go."));
        // The pieces read as the whole does.
        let whole = utterances_more(text, &SpeakOpts::default());
        let mut parts: Vec<String> = pieces
            .iter()
            .flat_map(|p| utterances_more(p, &SpeakOpts::default()))
            .collect();
        parts.extend(utterances_more("Then go.", &SpeakOpts::default()));
        assert_eq!(parts.join(" "), whole.join(" "));
    }

    #[test]
    fn a_streamed_list_is_cut_between_items() {
        let text =
            "Found two:\n\n1. The parser. It fails.\n2. The docs\n   - nested. item\n3. Last";
        let (_, p) = stream(&by_char(text).iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(
            p,
            vec![
                "Found two:\n\n",
                "1. The parser. It fails.\n",
                "2. The docs\n   - nested. item\n"
            ]
        );
        // Each piece reads as it would in the whole message.
        let said: Vec<String> = p
            .iter()
            .flat_map(|x| sentences(x, &SpeakOpts::default()))
            .collect();
        assert_eq!(
            said,
            vec![
                "Found two:",
                "1. The parser. It fails.",
                "2. The docs.",
                "nested. item."
            ]
        );
        // Headings and thread sections end at their line; tables and quotes at their end.
        let (_, p) = stream(&["## Title\n", "Text. ", "x"]);
        assert_eq!(p, vec!["## Title\n", "Text. "]);
        let (_, p) = stream(&["## Title", " here. More"]);
        assert!(p.is_empty(), "a heading ends at its line: {p:?}");
        let (_, p) = stream(&["<thread name=\"api\">\n", "Built. ", "x"]);
        assert_eq!(p, vec!["<thread name=\"api\">\n", "Built. "]);
        // A piece is everything up to the latest place to cut.
        let (_, p) = stream(&["## Title\nText. ", "x"]);
        assert_eq!(p, vec!["## Title\nText. "]);
        let (_, p) = stream(&["| a | b |\n|---|---|\n| 1. x | y. |\n", "| 2"]);
        assert!(p.is_empty(), "{p:?}");
        let (_, p) = stream(&["Para line\n    still para. ", "x"]);
        assert_eq!(p, vec!["Para line\n    still para. "]);
    }

    #[test]
    fn a_final_that_differs_reads_nothing_more() {
        let (mut s, p) = stream(&["One. Two", "."]);
        assert_eq!(p, vec!["One. "]);
        // Whitespace aside, it goes on from what was read.
        assert_eq!(
            s.finish("  One. Two. Three.").as_deref(),
            Some("Two. Three.")
        );
        let (mut s, _) = stream(&["One. Two"]);
        assert_eq!(s.finish("Uno. Dos."), None);
        // Nothing read yet: all of it.
        let (mut s, _) = stream(&["Hel"]);
        assert_eq!(s.finish("Hello.").as_deref(), Some("Hello."));
    }

    #[test]
    fn follow_params_and_items() {
        let p: SpeechReadParams = serde_json::from_value(
            json!({"thread": "o", "turn": 3, "after": 0, "follow": true, "speaker": "d"}),
        )
        .unwrap();
        assert!(p.follow);
        assert_eq!(p.turn, Some(3));
        assert_eq!(p.after, Some(0));
        assert_eq!(serde_json::to_value(p).unwrap()["after"], 0);
        for after in [json!(-1), json!(1.5), json!("2")] {
            assert!(serde_json::from_value::<SpeechReadParams>(
                json!({"follow": true, "turn": 3, "after": after})
            )
            .is_err());
        }
        // An older request is the same as before.
        let old: SpeechReadParams = serde_json::from_value(json!({"seq": 4})).unwrap();
        assert_eq!(
            old,
            SpeechRequestParams {
                seq: Some(4),
                ..Default::default()
            }
            .into()
        );
        assert!(
            serde_json::from_value::<SpeechRequestParams>(json!({"seq": 4, "follow": true}))
                .unwrap_err()
                .to_string()
                .contains("unknown field `follow`")
        );
        // What an older client reads of a follow's answer.
        let r = SpeechRequestResult {
            count: 0,
            speakers: 1,
            thread: "o".into(),
            turn: Some(3),
            following: Some(true),
            streaming: Some(true),
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(
            v,
            json!({"count": 0, "speakers": 1, "thread": "o", "turn": 3, "following": true, "streaming": true})
        );
        let plain = SpeechRequestResult::default();
        assert_eq!(
            serde_json::to_value(&plain).unwrap(),
            json!({"count": 0, "speakers": 0, "thread": ""})
        );
        for it in [
            SpeechItem::Follow {
                thread: "o".into(),
                turn: 3,
                batch: 7,
            },
            SpeechItem::Part {
                batch: 7,
                n: 0,
                seq: 12,
                text: "Hi. ".into(),
                end: false,
                truncated: false,
                drop: false,
            },
            SpeechItem::FollowEnd { batch: 7 },
        ] {
            let v = serde_json::to_value(&it).unwrap();
            assert_eq!(serde_json::from_value::<SpeechItem>(v).unwrap(), it);
        }
        assert_eq!(
            serde_json::to_value(SpeechItem::FollowEnd { batch: 7 }).unwrap(),
            json!({"item": "follow_end", "batch": 7})
        );
        // A speaker's state says `following` only while it follows: an older hub never sees it.
        let idle = SpeechStateParams::default();
        assert!(serde_json::to_value(&idle)
            .unwrap()
            .get("following")
            .is_none());
        let following = SpeechStateParams {
            following: true,
            ..Default::default()
        };
        let v = serde_json::to_value(&following).unwrap();
        assert_eq!(v["following"], true);
        assert_eq!(
            serde_json::from_value::<SpeechStateParams>(v).unwrap(),
            following
        );
        assert_eq!(
            serde_json::to_value(SpeechItem::Part {
                batch: 7,
                n: 1,
                seq: 20,
                text: String::new(),
                end: true,
                truncated: false,
                drop: false,
            })
            .unwrap(),
            json!({"item": "part", "batch": 7, "n": 1, "seq": 20, "text": "", "end": true})
        );
    }

    #[test]
    fn faithful_words_in_order() {
        let md = "The **api** thread finished: tests pass (12/12), and I pushed `main`.";
        assert_eq!(
            says(md),
            vec!["The api thread finished: tests pass (12/12), and I pushed main."]
        );
    }

    #[test]
    fn cap_and_estimate() {
        assert_eq!(cap_text("abc", 5), ("abc".into(), false));
        assert_eq!(cap_text("aé", 2), ("a".into(), true));
        let chunks = vec!["word ".repeat(350)];
        assert_eq!(estimate_secs(&chunks, 0), 120);
        assert_eq!(estimate_secs(&chunks, 350), 60);
    }

    #[test]
    fn params_are_checked() {
        let mut p = SpeechAttachParams {
            device: "ab-12".into(),
            name: "macbook".into(),
            engine: "say".into(),
            voice: None,
            live: true,
            read: default_read(),
            turn_from: TurnsRead::All,
            watermarks: BTreeMap::new(),
            catchup_secs: 120,
            request_only: false,
        };
        assert_eq!(p.error(), None);
        // Request-only is sent only when it is one: an older hub (which refuses an unknown
        // field) attaches every other speaker as before.
        let wire = serde_json::to_value(&p).unwrap();
        assert!(wire.get("request_only").is_none(), "{wire}");
        p.request_only = true;
        let wire = serde_json::to_value(&p).unwrap();
        assert_eq!(wire["request_only"], true);
        let back: SpeechAttachParams = serde_json::from_value(wire).unwrap();
        assert!(back.request_only);
        p.request_only = false;
        p.device = "a b".into();
        assert!(p.error().is_some());
        p.device = "ab".into();
        p.name = "x\u{202E}".into();
        assert!(p.error().is_some());
        p.name = "x".into();
        p.read.clear();
        assert!(p.error().is_some());
        // Announcements alone are something to read.
        p.read = vec![ReadKind::Attention];
        assert_eq!(p.error(), None);
        let v: SpeechAttachParams = serde_json::from_value(
            json!({"device": "d", "name": "n", "engine": "say", "read": ["replies", "attention"]}),
        )
        .unwrap();
        assert_eq!(v.read, vec![ReadKind::Replies, ReadKind::Attention]);
        assert_eq!(
            serde_json::to_value(ReadKind::Attention).unwrap(),
            json!("attention")
        );
        // What an older hub says of it (its `ReadKind` has no `attention`): the speaker's link
        // looks for these words.
        assert!(serde_json::from_value::<ReadKind>(json!("attentions"))
            .unwrap_err()
            .to_string()
            .contains("unknown variant `attentions`"));
        let v: SpeechAttachParams =
            serde_json::from_value(json!({"device": "d", "name": "n", "engine": "say"})).unwrap();
        assert_eq!(v.read, default_read());
        assert_eq!(v.catchup_secs, 120);
        assert!(serde_json::from_value::<SpeechAttachParams>(
            json!({"device": "d", "name": "n", "engine": "say", "extra": 1})
        )
        .is_err());

        let c = |op, value: Option<Value>| SpeechControlParams {
            op,
            value,
            speaker: None,
            attachment: None,
        };
        assert_eq!(c(CtlOp::Stop, None).error(), None);
        assert!(c(CtlOp::Stop, Some(json!(1))).error().is_some());
        assert!(c(CtlOp::Replace, Some(json!(1))).error().is_some());
        assert_eq!(c(CtlOp::Live, Some(json!(true))).error(), None);
        assert!(c(CtlOp::Live, None).error().is_some());
        assert_eq!(c(CtlOp::Rate, Some(json!(200))).error(), None);
        assert!(c(CtlOp::Rate, Some(json!(20))).error().is_some());
        assert_eq!(c(CtlOp::Voice, Some(json!("Ava"))).error(), None);
    }

    #[test]
    fn announcements_are_fixed_sentences_naming_the_thread() {
        use crate::notify::NotifyEvent as N;
        assert_eq!(
            announcement(N::Offline, "twr", true),
            "twr has no internet connection"
        );
        assert_eq!(
            announcement(N::Question, "twr", true),
            "twr has a question for you"
        );
        assert_eq!(
            announcement(N::Permission, "api", false),
            "api needs your permission"
        );
        assert_eq!(
            announcement(N::Question, "docs", false),
            "docs has a question"
        );
        assert_eq!(announcement(N::Stalled, "api", false), "api is stalled");
        assert_eq!(announcement(N::Hung, "api", false), "api seems hung");
        assert_eq!(announcement(N::Error, "api", false), "api failed");
        assert_eq!(
            announcement(N::Review, "api", false),
            "api needs your review"
        );
        // The hub's own items, whatever they are.
        assert_eq!(
            announcement(N::Question, "twr", true),
            "twr has a question for you"
        );
        assert_eq!(
            announcement(N::Confirm, "twr", true),
            "twr has a question for you"
        );
        // A name is cleaned and cut; an empty one is "a thread".
        assert_eq!(
            announcement(N::Permission, "a\u{202E}pi\n", false),
            "api needs your permission"
        );
        let long = announcement(N::Question, &"n".repeat(500), false);
        assert_eq!(
            long,
            format!("{} has a question", "n".repeat(ANNOUNCE_NAME_MAX))
        );
        assert!(long.chars().count() <= ANNOUNCE_MAX);
        assert_eq!(
            announcement(N::Error, " \u{200B}", false),
            "a thread failed"
        );
    }

    #[test]
    fn items_round_trip() {
        let items = vec![
            SpeechItem::Msg {
                thread: "t".into(),
                seq: 4,
                turn: Some(2),
                ts: "2026-10-27T12:00:00.000Z".into(),
                kind: MsgKind::Reply,
                text: "hi".into(),
                truncated: false,
                origin: Origin::Live,
                batch: None,
            },
            SpeechItem::Ctl {
                op: CtlOp::Replace,
                value: Some(json!({"batch": 1, "count": 3})),
            },
            SpeechItem::Missed {
                thread: "t".into(),
                count: 2,
                upto: 9,
            },
            SpeechItem::Orchestrator { thread: "o".into() },
            SpeechItem::Announce {
                key: "t".into(),
                text: "api needs your permission".into(),
            },
            SpeechItem::Retract { key: "t".into() },
        ];
        for it in items {
            let v = serde_json::to_value(&it).unwrap();
            assert!(v["item"].is_string());
            assert_eq!(serde_json::from_value::<SpeechItem>(v).unwrap(), it);
        }
        assert_eq!(
            serde_json::to_value(SpeechItem::Retract { key: "t".into() }).unwrap(),
            json!({"item": "retract", "key": "t"})
        );
        let hello: ProxyOut =
            serde_json::from_value(json!({"proxy": 1, "host": "h", "workspaces": ["default"]}))
                .unwrap();
        assert!(matches!(hello, ProxyOut::Hello { .. }));
        let up: ProxyOut = serde_json::from_value(json!({"ws": "w", "up": true})).unwrap();
        assert!(matches!(up, ProxyOut::Up { .. }));
        let down: ProxyOut = serde_json::from_value(json!({"ws": "w", "down": true})).unwrap();
        assert!(matches!(down, ProxyOut::Down { .. }));
        let line: ProxyOut =
            serde_json::from_value(json!({"ws": "w", "msg": {"id": 1, "result": {}}})).unwrap();
        assert!(matches!(line, ProxyOut::Line { .. }));
    }
}

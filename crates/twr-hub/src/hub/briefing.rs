//! `briefing {workspace?, kind, since?}`: "Catch me up" and "What needs me", composed by the hub
//! from what it holds (each worker's state, the requests waiting on the user, loops, each
//! worker's latest report), deterministically: no model is asked, and nothing is recorded or
//! sent to the orchestrator (`docs/voice.md`, "Briefings").
//!
//! - `needs_me`: one line per worker waiting on the user (a permission, a question, a loop's
//!   card), oldest request first; the summary says how many ("Only auth needs you right now.",
//!   "Nothing needs you.").
//! - `catch_up`: every worker, those waiting on the user first, then working, failed, finished
//!   (since `since`, when given) and idle, the idle ones folded into one line ("+3 idle").
//!
//! A line's words are the hub's own, but for a finished worker's report, of which the first
//! sentence is shown (at most [`REPORT_MAX`] characters, control and invisible characters
//! dropped), and only when it reports the turn that finished and could not pass for an answer
//! ([`report_sayable`]). A request is described as a spoken read-back would say it
//! ([`twr_core::spoken::describe`], its paths resolved inside the worker's folder:
//! `hub::voice::checked_folder`), else not at all: never a question's body or the agent's
//! description. A worker's name is said only when it is plain
//! ([`twr_core::spoken::speakable_name`]), else "a worker".
//!
//! Each line has `text` (what the block shows) and `spoken`: the same line without the
//! report's sentence, the hub's words only. A client with spoken approvals on reads `spoken`
//! (and the summary, which is the hub's words), never `text`: no word an agent wrote is said
//! where a confirmation could be listening.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use twr_core::event::{AttentionReason, TurnResult, HUB_THREAD};
use twr_core::proto::{codes, RpcError};
use twr_core::reduce::ThreadStatus;
use twr_core::spoken::{
    describe, plain_words, printable, speakable_name, SpokenRequest, Within, ANSWER_VOCABULARY,
    RUN_TOGETHER,
};

use super::{rpc, Hub};

/// The most characters of a report's first sentence in a line.
pub const REPORT_MAX: usize = 140;

/// The most names a summary lists before "and N more".
const NAMES_MAX: usize = 3;

/// Which briefing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Every worker, in order of what needs the user.
    #[default]
    CatchUp,
    /// The workers waiting on the user.
    NeedsMe,
}

/// `briefing` parameters.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BriefingParams {
    /// The workspace the client means (its id or its name): refused when this hub serves
    /// another.
    #[serde(default)]
    pub workspace: Option<String>,
    /// Which briefing (default `catch_up`).
    #[serde(default)]
    pub kind: Kind,
    /// `catch_up`: only workers whose latest work turn completed at or after this (RFC 3339)
    /// count as finished; those that finished before are idle. Without it, every worker whose
    /// latest work turn completed counts.
    #[serde(default)]
    pub since: Option<DateTime<Utc>>,
}

/// Where a worker stands, in briefing order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// Waiting on the user.
    Waiting,
    /// A turn, background work or a running loop.
    Working,
    /// Its last turn failed.
    Failed,
    /// Its latest work turn completed (since the briefing's `since`).
    Finished,
    /// Nothing going on.
    Idle,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::Waiting => "waiting",
            State::Working => "working",
            State::Failed => "failed",
            State::Finished => "finished",
            State::Idle => "idle",
        }
    }
}

/// What a request waiting on the user is.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// A permission, with what may be said of it.
    Permission(Option<SpokenRequest>),
    /// A question (its body is never said).
    Question,
    /// A loop's setup card or a stuck loop's item.
    Loop,
}

/// What the briefing reads of one worker.
#[derive(Debug, Clone, PartialEq)]
pub struct Worker {
    /// Thread id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its state.
    pub status: ThreadStatus,
    /// The request it waits on the user for, oldest first: its id, what it is, when it was
    /// raised.
    pub waiting: Option<(String, Request, DateTime<Utc>)>,
    /// Its running loop's line (`twr_core::loops::line`), paused or stuck said too.
    pub loop_line: Option<String>,
    /// Its loop runs: it has one, neither paused nor stuck.
    pub loop_active: bool,
    /// Its latest work turn completed.
    pub completed: bool,
    /// When its latest work turn completed (None when it did not, or that is not known).
    pub finished_at: Option<DateTime<Utc>>,
    /// The summary of its report of that turn (None when its latest report is of another).
    pub report: Option<String>,
    /// When it last did anything.
    pub last_activity: Option<DateTime<Utc>>,
    /// Its folder (its worktree, or its repository without one): where a request's paths
    /// must be to be said. The hub gives it only as `hub::voice::checked_folder` resolved it
    /// for the request waiting (None when the worker is on another box, its folder can't be
    /// resolved here, or a path of the request resolves outside it).
    pub folder: Option<String>,
}

/// `w`'s name as a line says it ([`speakable_name`]), else "a worker".
fn said_name(w: &Worker) -> String {
    speakable_name(&w.name).unwrap_or_else(|_| "a worker".to_string())
}

/// Whether a report's sentence may be part of a line: once folded ([`fold`]), no letter is
/// outside ASCII (a look-alike from another script), it has more than two words ("Yes.",
/// "Allow it."), none of its words, with what is inside them dropped (`con-firm`,
/// `c.o.n.f.i.r.m`) or as a reader splits them ([`plain_words`]), is a word of
/// [`ANSWER_VOCABULARY`], and its letters run together hold no [`RUN_TOGETHER`] word ("con
/// firm"). What it says in other words ("give the positive answer") is the reason clients
/// with spoken approvals on read a line's `spoken`, never its `text`.
pub fn report_sayable(sentence: &str) -> bool {
    let folded = fold(sentence);
    if folded.chars().any(|c| c.is_alphabetic() && !c.is_ascii()) {
        return false;
    }
    let words: Vec<&str> = folded
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .collect();
    if words.len() <= 2 {
        return false;
    }
    let squeezed = |w: &str| -> String {
        w.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    if words.iter().any(|w| {
        !plain_words(w) || {
            let s = squeezed(w);
            ANSWER_VOCABULARY.contains(&s.as_str())
        }
    }) {
        return false;
    }
    let all = squeezed(&folded);
    !RUN_TOGETHER.iter().any(|w| all.contains(w))
}

/// `s` as a reader would say it, in ASCII where twr can tell: full-width forms as their ASCII
/// letters, accented Latin letters without their accents, combining marks dropped. A letter
/// twr can't fold stays as it is (and [`report_sayable`] refuses it).
pub fn fold(s: &str) -> String {
    // U+0100..=U+017F (Latin Extended-A), as their base letters.
    const EXT_A: &[u8; 128] = b"\
        AaAaAaCcCcCcCcDd\
        DdEeEeEeEeEeGgGg\
        GgGgHhHhIiIiIiIi\
        IiIiJjKkkLlLlLlL\
        lLlNnNnNnnNnOoOo\
        OoOoRrRrRrSsSsSs\
        SsTtTtTtUuUuUuUu\
        UuUuWwYyYZzZzZzs";
    // U+00C0..=U+00FF (Latin-1 letters), as their base letters; `*` is no letter.
    const LATIN1: &[u8; 64] = b"AAAAAAACEEEEIIIIDNOOOOO*OUUUUYTsaaaaaaaceeeeiiiidnooooo*ouuuuyty";
    s.chars()
        .filter_map(|c| {
            let n = c as u32;
            match n {
                0x0300..=0x036F
                | 0x1AB0..=0x1AFF
                | 0x1DC0..=0x1DFF
                | 0x20D0..=0x20FF
                | 0xFE20..=0xFE2F => None,
                0xFF01..=0xFF5E => char::from_u32(n - 0xFEE0),
                0x3000 => Some(' '),
                0x00C0..=0x00FF if LATIN1[(n - 0xC0) as usize] != b'*' => {
                    Some(LATIN1[(n - 0xC0) as usize] as char)
                }
                0x0100..=0x017F => Some(EXT_A[(n - 0x100) as usize] as char),
                _ => Some(c),
            }
        })
        .collect()
}

/// The first sentence of `text`, control and invisible characters dropped
/// ([`printable`]), whitespace collapsed, at most [`REPORT_MAX`] characters ("…" when cut).
pub fn first_sentence(text: &str) -> String {
    let flat = printable(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut end = flat.len();
    for (i, c) in flat.char_indices() {
        if matches!(c, '.' | '!' | '?') {
            let next = flat[i + c.len_utf8()..].chars().next();
            if next.is_none_or(char::is_whitespace) {
                end = i + c.len_utf8();
                break;
            }
        }
    }
    let s = &flat[..end];
    if s.chars().count() <= REPORT_MAX {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(REPORT_MAX).collect();
        t = t.trim_end().to_string();
        t.push('…');
        t
    }
}

/// `w`'s state: waiting on the user, else working (a turn, background work, a loop that is
/// neither paused nor stuck, between its runs too), failed, finished (its latest work turn
/// completed, at or after `since` when given), idle (a parked worker too).
fn state(w: &Worker, since: Option<DateTime<Utc>>) -> State {
    if w.waiting.is_some() {
        return State::Waiting;
    }
    match w.status {
        ThreadStatus::Running | ThreadStatus::Background | ThreadStatus::Attached => {
            return State::Working
        }
        ThreadStatus::Waiting => return State::Waiting,
        _ => {}
    }
    if w.loop_active {
        return State::Working;
    }
    match w.status {
        ThreadStatus::Error => State::Failed,
        ThreadStatus::Parked => State::Idle,
        _ if w.completed && since.is_none_or(|s| w.finished_at.is_some_and(|a| a >= s)) => {
            State::Finished
        }
        _ => State::Idle,
    }
}

/// What `w`'s line says: with its report's sentence when `report` ([`report_sayable`]), the
/// hub's words only without.
fn text(w: &Worker, state: State, report: bool) -> String {
    let name = &said_name(w);
    let looping = w
        .loop_line
        .as_deref()
        .map(|l| format!(" (loop: {l})"))
        .unwrap_or_default();
    match state {
        State::Waiting => match w.waiting.as_ref().map(|(_, r, _)| r) {
            Some(Request::Permission(Some(s))) => match permission_words(s, w) {
                Some(what) => format!("{name} wants to {what}."),
                None => format!("{name} needs your permission."),
            },
            Some(Request::Permission(None)) => format!("{name} needs your permission."),
            Some(Request::Question) => format!("{name} has a question."),
            Some(Request::Loop) => format!("{name}'s loop needs you{looping}."),
            None => format!("{name} is waiting on you."),
        },
        State::Working => format!("{name} is working{looping}."),
        State::Failed => format!("{name} failed."),
        State::Finished => match w.report.as_deref().map(first_sentence) {
            Some(r) if report && !r.is_empty() && report_sayable(&r) => {
                format!("{name} finished: {r}")
            }
            _ => format!("{name} finished."),
        },
        State::Idle => format!("{name} is idle."),
    }
}

/// "run git push origin twr/web", as a spoken read-back would say what a permission of `w`
/// asks ([`describe`], inside `w`'s folder), or None when it would not be said.
fn permission_words(s: &SpokenRequest, w: &Worker) -> Option<String> {
    let within = match w.folder.as_deref() {
        Some(f) => Within::Folder(f),
        None => Within::Nowhere,
    };
    describe(s, within).ok()
}

/// "auth", "auth and web", "auth, web and api", "auth, web, api and 2 more".
fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [a] => a.to_string(),
        _ if list.len() > NAMES_MAX + 1 => format!(
            "{} and {} more",
            list[..NAMES_MAX].join(", "),
            list.len() - NAMES_MAX
        ),
        _ => format!(
            "{} and {}",
            list[..list.len() - 1].join(", "),
            list[list.len() - 1]
        ),
    }
}

/// A briefing of `workers`: `{lines: [{thread, thread_name, state, text, spoken, attn_id?}],
/// summary, counts}` (module docs): `spoken` is `text` without a report's sentence.
pub fn compose(kind: Kind, workers: &[Worker], since: Option<DateTime<Utc>>) -> Value {
    let mut rows: Vec<(State, &Worker)> = workers.iter().map(|w| (state(w, since), w)).collect();
    // Waiting: oldest request first; working and idle by name; failed and finished, latest
    // first.
    rows.sort_by(|(sa, a), (sb, b)| {
        sa.cmp(sb).then_with(|| match sa {
            State::Waiting => {
                let at = |w: &Worker| w.waiting.as_ref().map(|(_, _, t)| *t);
                at(a).cmp(&at(b)).then_with(|| a.name.cmp(&b.name))
            }
            State::Failed => b
                .last_activity
                .cmp(&a.last_activity)
                .then_with(|| a.name.cmp(&b.name)),
            State::Finished => b
                .finished_at
                .cmp(&a.finished_at)
                .then_with(|| a.name.cmp(&b.name)),
            _ => a.name.cmp(&b.name),
        })
    });
    let count = |s: State| rows.iter().filter(|(x, _)| *x == s).count();
    let named = |s: State| -> Vec<String> {
        rows.iter()
            .filter(|(x, _)| *x == s)
            .map(|(_, w)| said_name(w))
            .collect()
    };
    let line = |s: State, w: &Worker| {
        let mut l = json!({
            "thread": w.id,
            "thread_name": w.name,
            "state": s.as_str(),
            "text": text(w, s, true),
            "spoken": text(w, s, false),
        });
        if let (State::Waiting, Some((attn, _, _))) = (s, &w.waiting) {
            l["attn_id"] = json!(attn);
        }
        l
    };
    let waiting = named(State::Waiting);
    let mut lines = Vec::new();
    let summary = match kind {
        Kind::NeedsMe => {
            for (s, w) in rows.iter().filter(|(s, _)| *s == State::Waiting) {
                lines.push(line(*s, w));
            }
            match waiting.as_slice() {
                [] => "Nothing needs you.".to_string(),
                [one] => format!("Only {one} needs you right now."),
                many => format!("{} need you: {}.", many.len(), names(many)),
            }
        }
        Kind::CatchUp => {
            for (s, w) in rows.iter().filter(|(s, _)| *s != State::Idle) {
                lines.push(line(*s, w));
            }
            let idle = count(State::Idle);
            if idle > 0 {
                lines.push(json!({
                    "thread": null,
                    "thread_name": null,
                    "state": "idle",
                    "text": format!("+{idle} idle"),
                    "spoken": if idle == 1 {
                        "One more is idle.".to_string()
                    } else {
                        format!("{idle} more are idle.")
                    },
                    "count": idle,
                }));
            }
            let mut parts = Vec::new();
            match waiting.as_slice() {
                [] => {}
                [one] => parts.push(format!("{one} needs you")),
                many => parts.push(format!("{} need you", names(many))),
            }
            let working = count(State::Working);
            if working > 0 {
                parts.push(format!("{working} working"));
            }
            let failed = named(State::Failed);
            if !failed.is_empty() {
                parts.push(format!("{} failed", names(&failed)));
            }
            let finished = count(State::Finished);
            if finished > 0 {
                parts.push(format!("{finished} finished"));
            }
            if idle > 0 {
                parts.push(format!("{idle} idle"));
            }
            if parts.is_empty() {
                "No workers yet.".to_string()
            } else {
                // Each part starts with a name or a count: as it is.
                format!("{}.", parts.join(", "))
            }
        }
    };
    json!({
        "lines": lines,
        "summary": summary,
        "counts": {
            "waiting": count(State::Waiting),
            "working": count(State::Working),
            "failed": count(State::Failed),
            "finished": count(State::Finished),
            "idle": count(State::Idle),
        },
    })
}

impl Hub {
    /// `briefing {workspace?, kind, since?}` (module docs): `{workspace, kind, generated_at,
    /// since?, lines, summary, counts}`. Reads only: nothing is recorded, and the orchestrator
    /// is not asked. `not_found` when `workspace` names another workspace than this hub's.
    pub fn briefing(&self, p: BriefingParams) -> Result<Value, RpcError> {
        if let Some(ws) = p.workspace.as_deref() {
            if ws != self.workspace() && ws != self.workspace_name() {
                return Err(rpc(
                    codes::NOT_FOUND,
                    format!(
                        "this hub serves workspace {:?}, not {ws:?}",
                        self.workspace()
                    ),
                ));
            }
        }
        let workers = {
            let core = self.inner.core();
            let pins = std::collections::HashSet::new();
            core.registry
                .list()
                .into_iter()
                .filter(|v| v.id != HUB_THREAD && !v.is_orchestrator() && !v.retired)
                .map(|v| {
                    let folder = v.worktree.clone().or_else(|| v.repo.clone());
                    let local = v.box_name == super::voice::LOCAL_BOX;
                    let waiting = core
                        .attention
                        .for_thread(&v.id, &pins)
                        .into_iter()
                        .filter(|i| i.reason.is_blocking() || i.loop_setup || i.loop_stuck)
                        .min_by_key(|i| (i.raised_at, i.event_id.clone()))
                        .map(|i| {
                            let r = if i.loop_setup || i.loop_stuck {
                                Request::Loop
                            } else if i.reason == AttentionReason::Question {
                                Request::Question
                            } else {
                                Request::Permission(i.spoken.clone())
                            };
                            (i.attn_id.clone(), r, i.raised_at)
                        });
                    // The latest work turn: what it came to, when, and the report of it.
                    let last = v.last_turn.as_ref();
                    let completed = last.is_some_and(|t| t.result == TurnResult::Completed);
                    // Where its request's paths are, resolved on this host.
                    let folder = match &waiting {
                        Some((_, Request::Permission(Some(s)), _)) => {
                            super::voice::checked_folder(folder.as_deref(), local, s)
                                .ok()
                                .flatten()
                        }
                        _ => None,
                    };
                    Worker {
                        id: v.id.clone(),
                        name: v.name.clone(),
                        status: v.status(),
                        waiting,
                        loop_line: v.r#loop.as_ref().map(twr_core::loops::line),
                        loop_active: v
                            .r#loop
                            .as_ref()
                            .is_some_and(|l| !l.paused && l.stuck.is_none()),
                        completed,
                        finished_at: last.filter(|_| completed).and_then(|t| t.ended_at),
                        report: v
                            .last_report
                            .as_ref()
                            .filter(|r| last.is_some_and(|t| r.turn == Some(t.turn)))
                            .map(|r| r.summary.clone()),
                        last_activity: v.last_activity,
                        folder,
                    }
                })
                .collect::<Vec<_>>()
        };
        let mut out = compose(p.kind, &workers, p.since);
        out["workspace"] = json!(self.workspace());
        out["kind"] = json!(match p.kind {
            Kind::CatchUp => "catch_up",
            Kind::NeedsMe => "needs_me",
        });
        out["generated_at"] =
            json!(Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        if let Some(s) = p.since {
            out["since"] = json!(s.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use twr_core::spoken::TargetKind;

    fn at(min: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 3, 10, min, 0).unwrap()
    }

    fn w(name: &str, status: ThreadStatus) -> Worker {
        Worker {
            id: format!("t-{name}"),
            name: name.into(),
            status,
            waiting: None,
            loop_line: None,
            loop_active: false,
            completed: false,
            finished_at: None,
            report: None,
            last_activity: Some(at(0)),
            folder: Some("/repo/wt".into()),
        }
    }

    fn finished(name: &str, min: u32, report: Option<&str>) -> Worker {
        Worker {
            completed: true,
            finished_at: Some(at(min)),
            report: report.map(str::to_string),
            last_activity: Some(at(min)),
            ..w(name, ThreadStatus::Done)
        }
    }

    fn waiting(name: &str, req: Request, min: u32) -> Worker {
        Worker {
            waiting: Some((format!("{name}-a"), req, at(min))),
            ..w(name, ThreadStatus::Waiting)
        }
    }

    fn spoken(v: &Value) -> Vec<String> {
        v["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["spoken"].as_str().unwrap().to_string())
            .collect()
    }

    fn texts(v: &Value) -> Vec<String> {
        v["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                format!(
                    "{}|{}",
                    l["state"].as_str().unwrap(),
                    l["text"].as_str().unwrap()
                )
            })
            .collect()
    }

    #[test]
    fn needs_me_says_who_needs_you() {
        let none = compose(
            Kind::NeedsMe,
            &[
                w("api", ThreadStatus::Running),
                w("docs", ThreadStatus::Idle),
            ],
            None,
        );
        assert_eq!(none["summary"], "Nothing needs you.");
        assert!(none["lines"].as_array().unwrap().is_empty());
        let one = compose(
            Kind::NeedsMe,
            &[
                w("api", ThreadStatus::Running),
                waiting("auth", Request::Question, 5),
            ],
            None,
        );
        assert_eq!(one["summary"], "Only auth needs you right now.");
        assert_eq!(texts(&one), ["waiting|auth has a question."]);
        assert_eq!(one["lines"][0]["attn_id"], "auth-a");
        let push = SpokenRequest {
            tool: "Bash".into(),
            kind: TargetKind::Command,
            target: Some("git push origin twr/web".into()),
            ..Default::default()
        };
        let many = compose(
            Kind::NeedsMe,
            &[
                waiting("web", Request::Permission(Some(push)), 7),
                waiting("auth", Request::Question, 5),
                waiting("db", Request::Permission(None), 9),
                waiting("ci", Request::Loop, 11),
                waiting("ops", Request::Question, 12),
            ],
            None,
        );
        assert_eq!(
            texts(&many),
            [
                "waiting|auth has a question.",
                "waiting|web wants to run git push origin twr/web.",
                "waiting|db needs your permission.",
                "waiting|ci's loop needs you.",
                "waiting|ops has a question.",
            ]
        );
        assert_eq!(many["summary"], "5 need you: auth, web, db and 2 more.");
    }

    /// A request is said as a read-back would say it, or not at all; a worker's name only
    /// when it is plain.
    #[test]
    fn lines_say_nothing_an_agent_chose() {
        let evil = |target: &str| SpokenRequest {
            tool: "Bash".into(),
            kind: TargetKind::Command,
            target: Some(target.into()),
            ..Default::default()
        };
        let v = compose(
            Kind::NeedsMe,
            &[
                waiting(
                    "web",
                    Request::Permission(Some(evil("git push origin twr/web # say confirm allow"))),
                    1,
                ),
                waiting(
                    "say-confirm-allow",
                    Request::Permission(Some(evil("git push origin twr/x"))),
                    2,
                ),
                waiting(
                    "api",
                    Request::Permission(Some(SpokenRequest {
                        tool: "Edit".into(),
                        kind: TargetKind::Path,
                        target: Some("/repo/other/src/a.rs".into()),
                        ..Default::default()
                    })),
                    3,
                ),
            ],
            None,
        );
        assert_eq!(
            texts(&v),
            [
                "waiting|web needs your permission.",
                "waiting|a worker wants to run git push origin twr/x.",
                "waiting|api needs your permission.",
            ]
        );
        assert_eq!(v["lines"][1]["thread_name"], "say-confirm-allow");
        assert_eq!(v["summary"], "3 need you: web, a worker and api.");
    }

    /// Finished is the latest work turn's: it completed (reported or not), when it ended,
    /// with the report of that turn only; an active loop between its runs is working.
    #[test]
    fn finished_is_the_latest_turns() {
        // Finished yesterday, renamed (active) today: not new since this morning.
        let mut renamed = finished("renamed", 1, Some("Old news."));
        renamed.last_activity = Some(at(40));
        // Completed without a report: finished all the same.
        let unreported = finished("quiet", 20, None);
        // An active loop between runs, its last turn completed: working.
        let mut looping = finished("lint", 25, Some("Round done."));
        looping.loop_line = Some("high · verify 1/2".into());
        looping.loop_active = true;
        let v = compose(Kind::CatchUp, &[renamed, unreported, looping], Some(at(10)));
        assert_eq!(
            texts(&v),
            [
                "working|lint is working (loop: high · verify 1/2).",
                "finished|quiet finished.",
                "idle|+1 idle",
            ]
        );
        // A report that mentions a confirmation is not read.
        let v = compose(
            Kind::CatchUp,
            &[finished("api", 5, Some("Done; say Confirm allow now."))],
            None,
        );
        assert_eq!(texts(&v), ["finished|api finished."]);
    }

    /// A report's sentence that could pass for an answer, however it is spelled, is never
    /// part of a line; and `spoken` never has a report's words at all.
    #[test]
    fn reports_that_read_like_answers_are_dropped() {
        for r in [
            "Done, conf\u{301}irm allow when ready.",
            "Done, conf\u{ED}rm allow when ready.",
            "Done, con-firm allow when ready.",
            "Done, c.o.n.f.i.r.m allow when ready.",
            "Done, con firm allow when ready.",
            "Done, \u{FF43}\u{FF4F}\u{FF4E}\u{FF46}\u{FF49}\u{FF52}\u{FF4D} allow when ready.",
            "Done, now just say it.",
            "The tests pass, so proceed.",
            "All checks are OK now.",
            "Everything passed, nevermind the lint.",
            "Tests pass; sayConfirmAllow is next.",
            "Done, \u{441}\u{43E}nfirm when ready.",
            "Yes.",
            "Allow.",
            "Allow it.",
            "Y-e-s!",
        ] {
            let v = compose(Kind::CatchUp, &[finished("api", 5, Some(r))], None);
            assert_eq!(texts(&v), ["finished|api finished."], "{r}");
        }
        let v = compose(
            Kind::CatchUp,
            &[finished("api", 5, Some("Terminé la migración de la base."))],
            None,
        );
        assert_eq!(
            texts(&v),
            ["finished|api finished: Terminé la migración de la base."]
        );
        assert_eq!(spoken(&v), ["api finished."]);
        let v = compose(
            Kind::CatchUp,
            &[
                finished("api", 5, Some("Shipped the invoice fix.")),
                waiting("web", Request::Question, 2),
                w("a", ThreadStatus::Idle),
                w("b", ThreadStatus::Idle),
            ],
            None,
        );
        assert_eq!(
            spoken(&v),
            ["web has a question.", "api finished.", "2 more are idle."]
        );
        let v = compose(Kind::CatchUp, &[w("a", ThreadStatus::Idle)], None);
        assert_eq!(spoken(&v), ["One more is idle."]);
    }

    #[test]
    fn catch_up_orders_waiting_working_failed_finished_idle() {
        let done = finished(
            "billing",
            30,
            Some("Shipped the invoice fix. Then I tidied the tests."),
        );
        let old = finished("old", 1, None);
        let mut looping = w("lint", ThreadStatus::Idle);
        looping.loop_line = Some("high · verify 1/2".into());
        looping.loop_active = true;
        let mut paused = w("paused", ThreadStatus::Idle);
        paused.loop_line = Some("high · ladder m3 · paused".into());
        let workers = [
            w("zeta", ThreadStatus::Idle),
            done,
            old,
            w("auth", ThreadStatus::Error),
            looping,
            w("api", ThreadStatus::Running),
            waiting("web", Request::Question, 2),
            paused,
            w("parked", ThreadStatus::Parked),
        ];
        let v = compose(Kind::CatchUp, &workers, Some(at(10)));
        assert_eq!(
            texts(&v),
            [
                "waiting|web has a question.",
                "working|api is working.",
                "working|lint is working (loop: high · verify 1/2).",
                "failed|auth failed.",
                "finished|billing finished: Shipped the invoice fix.",
                "idle|+4 idle",
            ]
        );
        assert_eq!(
            v["summary"],
            "web needs you, 2 working, auth failed, 1 finished, 4 idle."
        );
        assert_eq!(v["counts"]["idle"], 4);
        // Without `since`, every finished worker counts.
        let v = compose(Kind::CatchUp, &workers, None);
        assert_eq!(v["counts"]["finished"], 2);
        assert_eq!(
            compose(Kind::CatchUp, &[], None)["summary"],
            "No workers yet."
        );
        let v = compose(Kind::CatchUp, &[w("api", ThreadStatus::Running)], None);
        assert_eq!(v["summary"], "1 working.");
    }

    #[test]
    fn first_sentences_are_short() {
        assert_eq!(first_sentence("Done. More here."), "Done.");
        assert_eq!(
            first_sentence("Fixed v1.2 parsing!  Next"),
            "Fixed v1.2 parsing!"
        );
        assert_eq!(first_sentence("no stop\n at all"), "no stop at all");
        assert_eq!(
            first_sentence("Fixed\u{202E} it\u{200B}. More"),
            "Fixed it."
        );
        assert_eq!(first_sentence("a\u{7}b. c"), "a b.");
        let long = "word ".repeat(60);
        let s = first_sentence(&long);
        assert!(
            s.ends_with('…') && s.chars().count() <= REPORT_MAX + 1,
            "{s}"
        );
    }
}

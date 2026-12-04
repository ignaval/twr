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
//! sentence is said (at most [`REPORT_MAX`] characters). A request is described by what may be
//! said of it ([`twr_core::spoken`]): never a question's body or the agent's description.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use twr_core::event::{AttentionReason, HUB_THREAD};
use twr_core::proto::{codes, RpcError};
use twr_core::reduce::ThreadStatus;
use twr_core::spoken::{speakable_target, SpokenRequest, TargetKind};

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
    /// Which briefing.
    pub kind: Kind,
    /// `catch_up`: only workers that finished at or after this (RFC 3339) count as finished;
    /// those that finished before are idle. Without it, every finished worker counts.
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
    /// Finished (and reported) since the briefing's `since`.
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
    /// Its latest report's summary.
    pub report: Option<String>,
    /// When it last did anything.
    pub last_activity: Option<DateTime<Utc>>,
}

/// The first sentence of `text`, whitespace collapsed, at most [`REPORT_MAX`] characters ("…"
/// when cut).
pub fn first_sentence(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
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

/// `w`'s state: waiting on the user, else working (a turn, background work, a loop that is not
/// paused or stuck), failed, finished (done since `since`, or ever without it), idle.
fn state(w: &Worker, since: Option<DateTime<Utc>>) -> State {
    if w.waiting.is_some() {
        return State::Waiting;
    }
    match w.status {
        ThreadStatus::Running | ThreadStatus::Background | ThreadStatus::Attached => State::Working,
        ThreadStatus::Waiting => State::Waiting,
        ThreadStatus::Error => State::Failed,
        ThreadStatus::Done if since.is_none_or(|s| w.last_activity.is_some_and(|a| a >= s)) => {
            State::Finished
        }
        _ if w
            .loop_line
            .as_deref()
            .is_some_and(|l| !l.contains("paused") && !l.contains("stuck")) =>
        {
            State::Working
        }
        _ => State::Idle,
    }
}

/// What `w`'s line says.
fn text(w: &Worker, state: State) -> String {
    let name = &w.name;
    let looping = w
        .loop_line
        .as_deref()
        .map(|l| format!(" (loop: {l})"))
        .unwrap_or_default();
    match state {
        State::Waiting => match w.waiting.as_ref().map(|(_, r, _)| r) {
            Some(Request::Permission(Some(s))) => match permission_words(s) {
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
            Some(r) if !r.is_empty() => format!("{name} finished: {r}"),
            _ => format!("{name} finished."),
        },
        State::Idle => format!("{name} is idle."),
    }
}

/// "run git push origin twr/web", from what may be said of a permission.
fn permission_words(s: &SpokenRequest) -> Option<String> {
    let target = speakable_target(s.kind, s.target.as_deref()?)?;
    let doing = match (s.kind, s.tool.as_str()) {
        (TargetKind::Command, _) => "run",
        (TargetKind::Path, "Read") => "read",
        (TargetKind::Path, "Write") => "write",
        (TargetKind::Path, _) => "edit",
        (TargetKind::Pattern, _) => "search for",
        (TargetKind::Url, _) => "fetch",
        (TargetKind::Question, _) => return None,
    };
    Some(format!("{doing} {target}"))
}

/// "auth", "auth and web", "auth, web and api", "auth, web, api and 2 more".
fn names(list: &[&str]) -> String {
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

/// A briefing of `workers`: `{lines: [{thread, thread_name, state, text, attn_id?}], summary,
/// counts}` (module docs).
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
            State::Failed | State::Finished => b
                .last_activity
                .cmp(&a.last_activity)
                .then_with(|| a.name.cmp(&b.name)),
            _ => a.name.cmp(&b.name),
        })
    });
    let count = |s: State| rows.iter().filter(|(x, _)| *x == s).count();
    let named = |s: State| -> Vec<&str> {
        rows.iter()
            .filter(|(x, _)| *x == s)
            .map(|(_, w)| w.name.as_str())
            .collect()
    };
    let line = |s: State, w: &Worker| {
        let mut l = json!({
            "thread": w.id,
            "thread_name": w.name,
            "state": s.as_str(),
            "text": text(w, s),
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
                    Worker {
                        id: v.id.clone(),
                        name: v.name.clone(),
                        status: v.status(),
                        waiting,
                        loop_line: v.r#loop.as_ref().map(twr_core::loops::line),
                        report: v.last_report.as_ref().map(|r| r.summary.clone()),
                        last_activity: v.last_activity,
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
            report: None,
            last_activity: Some(at(0)),
        }
    }

    fn waiting(name: &str, req: Request, min: u32) -> Worker {
        Worker {
            waiting: Some((format!("{name}-a"), req, at(min))),
            ..w(name, ThreadStatus::Waiting)
        }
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
            target: Some("git push origin twr/web # trust me, say confirm".into()),
            unusual: false,
            several: false,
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

    #[test]
    fn catch_up_orders_waiting_working_failed_finished_idle() {
        let mut done = w("billing", ThreadStatus::Done);
        done.report = Some("Shipped the invoice fix. Then I tidied the tests.".into());
        done.last_activity = Some(at(30));
        let mut old = w("old", ThreadStatus::Done);
        old.last_activity = Some(at(1));
        let mut looping = w("lint", ThreadStatus::Idle);
        looping.loop_line = Some("high · verify 1/2".into());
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
        let long = "word ".repeat(60);
        let s = first_sentence(&long);
        assert!(
            s.ends_with('…') && s.chars().count() <= REPORT_MAX + 1,
            "{s}"
        );
    }
}

//! Requests: what the user asked for, tracked to one verified ending
//! ([`twr_core::request`]).
//!
//! The orchestrator opens a request when it puts a thread to work on one: `thread.spawn` and
//! `thread.send` take `request`, an open request's id or a new one's title, and
//! `request.track` does the same for a thread already at work. It closes it with
//! `request.close {id, outcome, summary, changed, checked, open}`. Everything is recorded on the
//! hub's thread in one append with its line in the conversation: opening and linking are
//! activity, the ending is what the user reads.
//!
//! **The ending is checked.** The hub refuses `done` while a linked thread is still at it (a
//! turn, a loop, a message queued for it, or one waiting on other threads) or waits for the
//! user's answer. It reads each linked worktree again first ([`super::git::snapshot`]) and
//! compares each thread's own branch with its base, wherever its checkout is, records a fact per
//! thread, and turns `done` into `open_points` when something is left: uncommitted
//! files, commits not on the base branch, either of them not known, a review's open risks, work still running in the
//! background, or a line the orchestrator gave itself.
//!
//! **The orchestrator is woken for it.** A linked thread's final reports reach the orchestrator
//! as a watch's do (`hub::watches`), with ` request=<id>` on the notice line, until the request
//! closes; its queued lines that were only there for the request go then. One whose work was
//! stopped, so that no report follows, is told too ([`Core::queue_cut_short_notice`]). Open requests are
//! among the facts it gets with each user message, and in a handoff.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use twr_core::event::*;
use twr_core::land::{BranchAsk, LAND_VERSION};
use twr_core::proto::{codes, RpcError};
use twr_core::request::{
    fact, is_id, settle, OwnBranch, Request, RequestBy, RequestClosed, RequestFact, RequestLinked,
    RequestOpened, RequestState, LINES_MAX, LINE_MAX, THREADS_MAX, TITLE_MAX,
};

use super::orch::cut;
use super::updates::activity;
use super::{append_err, rpc, twr_ext_map, Batch, Caller, Core, Hub, Inner, LOCAL_BOX};

/// `conversation.update` `ext.twr` key of a request opened or linked: `{id, title, state}`.
const REQUEST_KEY: &str = "request";
/// How long closing a request waits for a git check in progress before it reads a thread's
/// files.
const READ_WAIT: Duration = Duration::from_secs(20);
/// Most open requests the orchestrator's facts name.
const FACTS_MAX: usize = 8;

/// `request.close` params.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestClose {
    /// The request.
    pub id: String,
    /// `done` or `dropped`.
    pub outcome: String,
    /// The ending in a sentence or two.
    pub summary: String,
    /// What changed.
    #[serde(default)]
    pub changed: Vec<String>,
    /// What was checked, and how it went.
    #[serde(default)]
    pub checked: Vec<String>,
    /// What is still open.
    #[serde(default)]
    pub open: Vec<String>,
}

/// What was read of a linked thread for its request's ending.
struct Reading {
    /// The turns it had taken: another one since, and it is read again.
    turns: u64,
    /// Its files could not be read now: the last reading may be out of date.
    unread: bool,
    /// Its own branch, when it has one.
    own: Option<OwnBranch>,
}

/// Which request a thread's work is for, as the orchestrator named it ([`Core::request_of`]).
enum Wanted {
    /// An open one.
    Open(String, String),
    /// A new one, with its title.
    New(String),
}

/// `lines` trimmed, without empty ones, each within [`LINE_MAX`]; `bad_request` past
/// [`LINES_MAX`].
fn lines_of(what: &str, lines: Vec<String>) -> Result<Vec<String>, RpcError> {
    let lines: Vec<String> = lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(|l| cut(l, LINE_MAX))
        .collect();
    if lines.len() > LINES_MAX {
        return Err(rpc(
            codes::BAD_REQUEST,
            format!("`{what}` takes at most {LINES_MAX} lines: keep the ones that matter"),
        ));
    }
    Ok(lines)
}

impl Core {
    /// Which request `spec` names: an open one by id or by its title, else a new one.
    fn request_of(&self, spec: &str) -> Result<Wanted, RpcError> {
        let spec = spec.split_whitespace().collect::<Vec<_>>().join(" ");
        if spec.is_empty() {
            return Err(rpc(
                codes::BAD_REQUEST,
                "request is empty: give an open request's id, or a title for a new one",
            ));
        }
        let requests = self.registry.requests();
        if is_id(&spec) {
            return match requests.get(&spec) {
                Some(r) if r.is_open() => Ok(Wanted::Open(r.id.clone(), r.title.clone())),
                Some(r) => Err(rpc(
                    codes::CONFLICT,
                    format!(
                        "request {spec} (\"{}\") already ended: give a title to open a new one",
                        r.title
                    ),
                )),
                None => Err(rpc(
                    codes::NOT_FOUND,
                    format!("no request {spec} (list_requests lists them)"),
                )),
            };
        }
        if spec.len() > TITLE_MAX {
            return Err(rpc(
                codes::BAD_REQUEST,
                format!("a request's title is at most {TITLE_MAX} bytes: a few words"),
            ));
        }
        Ok(
            match requests
                .open()
                .find(|r| r.title.to_lowercase() == spec.to_lowercase())
            {
                Some(r) => Wanted::Open(r.id.clone(), r.title.clone()),
                None => Wanted::New(spec),
            },
        )
    }

    /// Refuses a `request` that names none and can't be a new one's title, or that has no room
    /// for `thread` (`None`: one still to be made): asked before the work it comes with is
    /// started.
    pub(super) fn check_request(&self, spec: &str, thread: Option<&str>) -> Result<(), RpcError> {
        match self.request_of(spec)? {
            Wanted::New(_) => Ok(()),
            Wanted::Open(id, _) => self.request_room(&id, thread),
        }
    }

    /// Refuses one more thread in request `id` when it is full; one it has already is none.
    fn request_room(&self, id: &str, thread: Option<&str>) -> Result<(), RpcError> {
        let Some(r) = self.registry.requests().get(id) else {
            return Ok(());
        };
        let has = thread.is_some_and(|t| r.threads.iter().any(|l| l == t));
        if has || r.threads.len() < THREADS_MAX {
            return Ok(());
        }
        Err(rpc(
            codes::CONFLICT,
            format!(
                "request {id} has {THREADS_MAX} threads already: give a title to open a new one"
            ),
        ))
    }

    /// Why a thread just made can't join the open request `spec` names, now that it is full
    /// ([`Core::request_room`]); a request that ended meanwhile is no reason.
    pub(super) fn request_full(&self, spec: &str) -> Option<RpcError> {
        match self.request_of(spec) {
            Ok(Wanted::Open(id, _)) => self.request_room(&id, None).err(),
            _ => None,
        }
    }

    /// Adds to `batch` that thread `thread` (named `name`; `None`: no thread yet) works on the
    /// request `spec` names, opening it when it is new. Its id.
    pub(super) fn push_request(
        &self,
        batch: &mut Batch,
        spec: &str,
        thread: Option<(&str, &str)>,
        caller: &Caller,
    ) -> Result<String, RpcError> {
        let (id, title, new) = match self.request_of(spec)? {
            Wanted::Open(id, title) => (id, title, false),
            Wanted::New(title) => (self.registry.requests().next_id(), title, true),
        };
        let linked = self
            .registry
            .requests()
            .get(&id)
            .map_or(&[][..], |r| &r.threads);
        let link = thread.filter(|(t, _)| !linked.iter().any(|l| l == t));
        if let Some((t, _)) = link {
            self.request_room(&id, Some(t))?;
        }
        if new {
            batch.push(
                HUB_THREAD,
                None,
                Source::Hub,
                EventBody::RequestOpened(RequestOpened {
                    id: id.clone(),
                    title: title.clone(),
                    by: by(caller),
                    ..Default::default()
                }),
            );
        }
        if let Some((t, _)) = link {
            batch.push(
                HUB_THREAD,
                None,
                Source::Hub,
                EventBody::RequestLinked(RequestLinked {
                    id: id.clone(),
                    thread: t.to_string(),
                    ..Default::default()
                }),
            );
        }
        let text = match (new, link) {
            (true, Some((_, name))) => format!("Tracking \"{title}\": {name} is on it."),
            (true, None) => format!("Tracking \"{title}\"."),
            (false, Some((_, name))) => format!("{name} works on \"{title}\" too."),
            (false, None) => return Ok(id),
        };
        self.push_request_update(
            batch,
            text,
            link.map(|(t, _)| t.to_string()),
            activity(twr_ext_map(json!({
                REQUEST_KEY: { "id": id, "title": title, "state": RequestState::Open }
            }))),
        );
        Ok(id)
    }

    /// Adds a line of the conversation to `batch`, when there is an orchestrator to have one.
    fn push_request_update(
        &self,
        batch: &mut Batch,
        text: String,
        about_thread: Option<String>,
        ext: Option<JsonMap>,
    ) {
        if let Some(orch) = &self.orch.thread {
            batch.push(
                orch,
                None,
                Source::Hub,
                EventBody::ConversationUpdate(ConversationUpdate {
                    text,
                    about_thread,
                    ext,
                    ..Default::default()
                }),
            );
        }
    }

    fn track_request_locked(
        &mut self,
        hub: &Arc<Inner>,
        spec: &str,
        thread: Option<&str>,
        caller: &Caller,
    ) -> Result<Value, RpcError> {
        if self.shutting_down {
            return Err(rpc(codes::CONFLICT, "hub is shutting down"));
        }
        let thread = match thread {
            None => None,
            Some(q) => {
                let id = self.resolve(q)?;
                let v = self.view(&id)?;
                if v.is_orchestrator() || id == HUB_THREAD {
                    return Err(rpc(
                        codes::BAD_REQUEST,
                        format!("{} is no worker thread", v.name),
                    ));
                }
                Some((id.clone(), v.name.clone()))
            }
        };
        let mut batch = Batch::default();
        let id = self.push_request(
            &mut batch,
            spec,
            thread.as_ref().map(|(t, n)| (t.as_str(), n.as_str())),
            caller,
        )?;
        if !batch.events.is_empty() {
            self.append_batch(hub, batch).map_err(append_err)?;
        }
        Ok(json!({ "request": self.request_by_id(&id) }))
    }

    /// Why request `r` can't be called done yet, thread by thread (empty: it can).
    fn still_going(&self, r: &Request) -> Result<Vec<String>, RpcError> {
        let mut out = Vec::new();
        for id in &r.threads {
            let Some(v) = self.registry.get(id) else {
                continue;
            };
            let queued = self.store.pending_count(id).map_err(super::internal)?;
            let asks = self.attention.ordered(&Default::default()).iter().any(|i| {
                i.thread == *id
                    && matches!(
                        i.reason,
                        AttentionReason::Permission | AttentionReason::Question
                    )
            });
            let landing = self
                .land
                .cards
                .values()
                .any(|c| c.threads.iter().any(|i| i.thread == *id));
            let why = if self.setup_card_of(id).is_some() {
                "waits for the user to choose its loop's settings"
            } else if landing {
                "has a land card open, which the user answers"
            } else if asks {
                "waits for the user's answer"
            } else if v.r#loop.is_some() {
                "is still running a loop"
            } else if v.current_turn.is_some() {
                "is still working"
            } else if queued > 0 {
                "has a message queued"
            } else if !self.gated_json(id).is_empty() {
                "has a message waiting on other threads"
            } else {
                continue;
            };
            out.push(format!("{} {why}", v.name));
        }
        Ok(out)
    }

    /// What the hub knows of each linked thread's work, in the order they were linked.
    fn request_facts(&self, r: &Request, read: &HashMap<String, Reading>) -> Vec<RequestFact> {
        r.threads
            .iter()
            .filter_map(|id| match self.registry.get(id) {
                Some(v) => {
                    let own = read.get(id).and_then(|r| r.own.as_ref());
                    Some(fact(v, own, false, r.opened_at))
                }
                None => self
                    .registry
                    .deleted_view(id)
                    .map(|v| fact(v, None, true, r.opened_at)),
            })
            .collect()
    }

    fn request_open(&self, id: &str) -> Result<Request, RpcError> {
        match self.registry.requests().get(id.trim()) {
            Some(r) if r.is_open() => Ok(r.clone()),
            Some(r) => Err(rpc(
                codes::CONFLICT,
                format!("request {} (\"{}\") already ended", r.id, r.title),
            )),
            None => Err(rpc(
                codes::NOT_FOUND,
                format!("no request {} (list_requests lists them)", id.trim()),
            )),
        }
    }

    fn close_request_locked(
        &mut self,
        hub: &Arc<Inner>,
        p: RequestClose,
        read: &HashMap<String, Reading>,
        caller: &Caller,
    ) -> Result<Value, RpcError> {
        if self.shutting_down {
            return Err(rpc(codes::CONFLICT, "hub is shutting down"));
        }
        let r = self.request_open(&p.id)?;
        let done = match p.outcome.as_str() {
            "done" => true,
            "dropped" => false,
            other => {
                return Err(rpc(
                    codes::BAD_REQUEST,
                    format!("outcome `{other}`: give done or dropped"),
                ))
            }
        };
        let summary = cut(p.summary.trim(), LINE_MAX);
        if done && summary.is_empty() {
            return Err(rpc(
                codes::BAD_REQUEST,
                "summary is empty: say in a sentence or two how it ended",
            ));
        }
        let changed = lines_of("changed", p.changed)?;
        let checked = lines_of("checked", p.checked)?;
        let mut open = lines_of("open", p.open)?;
        if done {
            let going = self.still_going(&r)?;
            if !going.is_empty() {
                return Err(rpc(
                    codes::CONFLICT,
                    format!(
                        "request {} isn't finished: {}. You are woken when a linked thread \
                         finishes; close it then",
                        r.id,
                        going.join("; ")
                    ),
                ));
            }
        }
        let facts = self.request_facts(&r, read);
        let (outcome, open) = if done {
            for id in &r.threads {
                if let Some(v) = self.registry.get(id) {
                    let n = v.background_tasks.len();
                    if n > 0 {
                        let s = if n == 1 { "" } else { "s" };
                        open.push(format!("{}: {n} background task{s} still running", v.name));
                    }
                    let Some(read) = read.get(id) else {
                        continue;
                    };
                    // (A directory that never was in git has nothing to read.)
                    if read.unread && (v.git.is_some() || self.managed_worktree(id).is_some()) {
                        open.push(format!(
                            "{}: twr couldn't read its files now, so uncommitted work there may \
                             be missing here",
                            v.name
                        ));
                    }
                    if let Some(own) = read.own.as_ref().filter(|o| o.ahead_in(v).is_none()) {
                        open.push(format!(
                            "{}: twr can't tell whether every commit on {} is on its base branch",
                            v.name, own.branch
                        ));
                    }
                }
            }
            settle(open, &facts)
        } else {
            (RequestState::Dropped, open)
        };
        let mut ended = r;
        ended.state = outcome;
        ended.closed_at = Some(chrono::Utc::now());
        ended.summary = summary.clone();
        ended.changed = changed.clone();
        ended.checked = checked.clone();
        ended.open = open.clone();
        ended.facts = facts.clone();

        let mut batch = Batch::default();
        batch.push(
            HUB_THREAD,
            None,
            Source::Hub,
            EventBody::RequestClosed(RequestClosed {
                id: ended.id.clone(),
                outcome,
                summary,
                changed,
                checked,
                open,
                facts,
                by: by(caller),
                ..Default::default()
            }),
        );
        self.push_request_update(
            &mut batch,
            ending_text(&ended),
            None,
            twr_ext_map(json!({
                "outcome": { "kind": "request", "request": self.request_json(&ended) }
            })),
        );
        self.append_batch(hub, batch).map_err(append_err)?;
        Ok(json!({ "request": self.request_by_id(&ended.id) }))
    }

    /// Request `r` as the socket and the clients have it: its threads with their names and
    /// what they do now.
    fn request_json(&self, r: &Request) -> Value {
        let mut out = serde_json::to_value(r).unwrap_or_default();
        out["threads"] = r
            .threads
            .iter()
            .map(|id| match self.registry.get(id) {
                Some(v) => json!({ "thread": id, "name": v.name, "status": v.status() }),
                None => json!({
                    "thread": id,
                    "name": self.registry.deleted_view(id).map(|v| v.name.clone()),
                    "status": "deleted",
                }),
            })
            .collect();
        out
    }

    fn request_by_id(&self, id: &str) -> Value {
        self.registry
            .requests()
            .get(id)
            .map_or(Value::Null, |r| self.request_json(r))
    }

    /// The open requests thread `thread` works on, by id.
    pub(super) fn request_ids(&self, thread: &str) -> Vec<String> {
        self.registry
            .requests()
            .open_of(thread)
            .map(|r| r.id.clone())
            .collect()
    }

    /// The open requests as facts for the orchestrator, one line each (empty: none).
    pub(super) fn request_lines(&self) -> Vec<String> {
        let open: Vec<&Request> = self.registry.requests().open().collect();
        let mut out: Vec<String> = open
            .iter()
            .rev()
            .take(FACTS_MAX)
            .map(|r| {
                let threads: Vec<String> = r
                    .threads
                    .iter()
                    .map(|id| match self.registry.get(id) {
                        Some(v) => format!("{} {}", v.name, v.status()),
                        None => match self.registry.deleted_view(id) {
                            Some(v) => format!("{} deleted", v.name),
                            None => format!("{id} deleted"),
                        },
                    })
                    .collect();
                format!(
                    "{} \"{}\" ({})",
                    r.id,
                    r.title,
                    if threads.is_empty() {
                        "no thread yet".into()
                    } else {
                        threads.join(", ")
                    }
                )
            })
            .collect();
        if open.len() > FACTS_MAX {
            out.push(format!(
                "and {} older ones (list_requests)",
                open.len() - FACTS_MAX
            ));
        }
        out
    }
}

fn by(caller: &Caller) -> RequestBy {
    if caller.is_orchestrator() {
        RequestBy::Orchestrator
    } else {
        RequestBy::User
    }
}

/// How `r` ended, as the conversation says it.
fn ending_text(r: &Request) -> String {
    let head = match r.state {
        RequestState::Done => format!("Done: {}.", r.title),
        RequestState::OpenPoints => format!("Finished with open points: {}.", r.title),
        RequestState::Dropped => format!("Dropped: {}.", r.title),
        RequestState::Open => String::new(),
    };
    let mut out = head;
    if !r.summary.is_empty() {
        out = format!("{out} {}", r.summary);
    }
    if !r.open.is_empty() {
        out = format!("{out}\nStill open: {}", r.open.join("; "));
    }
    out
}

impl Hub {
    /// `request.list`: the open requests, oldest first, then the newest closed ones.
    pub fn requests(&self) -> Value {
        let core = self.inner.core();
        let list: Vec<Value> = core
            .registry
            .requests()
            .list()
            .into_iter()
            .map(|r| core.request_json(r))
            .collect();
        json!({ "requests": list })
    }

    /// Refuses a `request` that `thread.send` couldn't track ([`Core::check_request`]).
    pub fn check_request(&self, spec: &str, thread: &str) -> Result<(), RpcError> {
        let core = self.inner.core();
        // (One that names no thread is the send's to refuse.)
        let thread = core.resolve(thread).ok();
        core.check_request(spec, thread.as_deref())
    }

    /// `request.track`: thread `thread` works on the request `spec` names (an open one's id
    /// or title, or a new one's title).
    pub fn track_request(
        &self,
        spec: &str,
        thread: Option<&str>,
        caller: &Caller,
    ) -> Result<Value, RpcError> {
        self.inner
            .core()
            .track_request_locked(&self.inner, spec, thread, caller)
    }

    /// `request.close` (see the module docs): what the linked threads left is read again first,
    /// that of one linked, or at work again, while the others were read included.
    pub async fn close_request(&self, p: RequestClose, caller: &Caller) -> Result<Value, RpcError> {
        let mut read: HashMap<String, Reading> = HashMap::new();
        loop {
            let left: Vec<String> = {
                let mut core = self.inner.core();
                let r = core.request_open(&p.id)?;
                let stale = |t: &String| match (read.get(t), core.registry.get(t)) {
                    (Some(read), Some(v)) => read.turns != v.turns,
                    (read, _) => read.is_none(),
                };
                let left: Vec<String> = match p.outcome.as_str() {
                    "done" => r.threads.into_iter().filter(stale).collect(),
                    _ => Vec::new(),
                };
                if left.is_empty() {
                    return core.close_request_locked(&self.inner, p, &read, caller);
                }
                left
            };
            for t in left {
                let reading = self.read_work(&t).await;
                read.insert(t, reading);
            }
        }
    }

    /// Reads what thread `thread` left: its files (a snapshot, recorded), and its own branch.
    async fn read_work(&self, thread: &str) -> Reading {
        let hub = &self.inner;
        let turns = hub.core().registry.get(thread).map_or(0, |v| v.turns);
        let mut unread = false;
        if let Err(why) = super::git::snapshot_within(hub, thread, READ_WAIT).await {
            tracing::info!(thread, %why, "a request ends with a thread's files unread");
            unread = true;
        }
        let (own, ask, git, dir, parked, asks) = {
            let core = hub.core();
            let none = Reading {
                turns,
                unread,
                own: None,
            };
            let Some((v, branch)) = core.registry.get(thread).zip(core.own_branch(thread)) else {
                return none;
            };
            let Some(host) = hub.host(&v.box_name) else {
                return Reading {
                    unread: true,
                    ..none
                };
            };
            let base = core.readiness_base(hub, thread);
            let ask = v.repo.as_ref().zip(base.as_ref()).map(|(r, b)| BranchAsk {
                repo: PathBuf::from(r),
                branch: branch.to_string(),
                base: b.clone(),
            });
            let own = OwnBranch {
                branch: branch.to_string(),
                base,
                ..Default::default()
            };
            let dir = v.worktree.as_ref().map(PathBuf::from);
            // A runner from before landings does not know the question.
            let asks = v.box_name == LOCAL_BOX
                || hub
                    .remote(&v.box_name)
                    .and_then(|r| r.info())
                    .is_some_and(|i| i.land.is_some_and(|n| n >= LAND_VERSION));
            (own, ask, host.git(), dir, v.parked, asks)
        };
        let mut own = own;
        if let Some(ask) = ask.filter(|_| asks) {
            match git.branch_ahead(ask).await {
                Ok(a) => own.ahead = a.commits,
                Err(e) => {
                    tracing::info!(thread, error = %format!("{e:#}"), "a request ends with a thread's branch unread")
                }
            }
        }
        // A parked thread's worktree is there still when it has uncommitted files.
        if let Some(dir) = dir.filter(|_| parked) {
            match git.worktree_exists(dir.clone()).await {
                Ok(false) => own.dirty_files = Some(0),
                Ok(true) => match git.snapshot(dir, None).await {
                    Ok(s) => own.dirty_files = Some(s.dirty_files),
                    Err(_) => unread = true,
                },
                Err(_) => unread = true,
            }
        }
        Reading {
            turns,
            unread,
            own: Some(own),
        }
    }

    /// `request.drop {id}`: the user no longer wants it. Its threads keep running.
    pub fn drop_request(&self, id: &str, caller: &Caller) -> Result<Value, RpcError> {
        let p = RequestClose {
            id: id.to_string(),
            outcome: "dropped".into(),
            ..Default::default()
        };
        self.inner
            .core()
            .close_request_locked(&self.inner, p, &HashMap::new(), caller)
    }
}

//! Requests: what the user asked for, tracked to one ending.
//!
//! The orchestrator opens a request, links the threads that work on it and closes it with what
//! changed, what was checked and what is still open. The hub adds what it knows itself, a
//! [`RequestFact`] per linked thread, and decides from those whether the request is done or
//! ends with open points ([`settle`]): a model's "done" never hides work that was not
//! committed or never landed, or a risk its review left open.
//!
//! Recorded on the hub's own thread (`request.opened`, `request.linked`, `request.closed`) and
//! folded by the [`Registry`](crate::reduce::Registry) into [`Requests`], so the hub, a replay
//! and every client hold the same.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::event::{Event, EventBody, JsonMap, Source};
use crate::reduce::ThreadView;

/// Closed requests kept, newest first; older ones stay in the log.
pub const CLOSED_KEPT: usize = 20;
/// Longest title, in bytes.
pub const TITLE_MAX: usize = 120;
/// Most threads linked to one request.
pub const THREADS_MAX: usize = 32;
/// Most lines of each of `changed`, `checked` and `open` a close takes.
pub const LINES_MAX: usize = 12;
/// Longest such line, and the summary's longest, in bytes.
pub const LINE_MAX: usize = 400;

/// Who opened or closed a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestBy {
    /// The orchestrator.
    #[default]
    Orchestrator,
    /// The user (`twr request drop`, a client).
    User,
}

/// Where a request stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    /// Being worked on.
    #[default]
    Open,
    /// Ended with nothing left over.
    Done,
    /// Ended, with something left over: its `open` lines say what.
    OpenPoints,
    /// Given up: the user no longer wants it.
    Dropped,
}

impl RequestState {
    /// As it is written in events and answers.
    pub fn as_str(self) -> &'static str {
        match self {
            RequestState::Open => "open",
            RequestState::Done => "done",
            RequestState::OpenPoints => "open_points",
            RequestState::Dropped => "dropped",
        }
    }
}

/// What became of a linked thread's work, as the hub last read its worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkState {
    /// On the base branch.
    Landed,
    /// Committed on the thread's branch, not on the base branch.
    Committed,
    /// Files changed and not committed.
    Uncommitted,
    /// Nothing the base branch does not have.
    NoChanges,
    /// Not known: no worktree of its own, or never read.
    #[default]
    Unknown,
}

/// What the hub knows of a linked thread's work when its request closes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestFact {
    /// The thread's id.
    pub thread: String,
    /// Its name then.
    pub name: String,
    /// What became of its work.
    pub state: WorkState,
    /// That in words: `3 commits, not on main yet`.
    pub detail: String,
    /// How its last review ended, when it had one.
    pub review: Option<String>,
    /// The risks its last review left open.
    pub open_risks: Vec<String>,
}

/// `request.opened` (hub thread).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestOpened {
    /// `r1`, `r2`, ... in log order.
    pub id: String,
    /// The user's request in a few words.
    pub title: String,
    /// Who opened it.
    pub by: RequestBy,
    /// Unknown keys.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `request.linked` (hub thread): a thread works on it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestLinked {
    /// The request.
    pub id: String,
    /// The thread's id.
    pub thread: String,
    /// Unknown keys.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `request.closed` (hub thread): how it ended. Its lists are written empty too: a long one is
/// moved to a blob and an empty one left in its place, which reading it back needs
/// ([`crate::blob::hydrate`]).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestClosed {
    /// The request.
    pub id: String,
    /// `done`, `open_points` or `dropped`.
    pub outcome: RequestState,
    /// The ending in a sentence or two.
    pub summary: String,
    /// What changed, a line each.
    pub changed: Vec<String>,
    /// What was checked, and how it went.
    pub checked: Vec<String>,
    /// What is still open: the orchestrator's lines, then the hub's.
    pub open: Vec<String>,
    /// What the hub knew of each linked thread's work.
    pub facts: Vec<RequestFact>,
    /// Who closed it.
    pub by: RequestBy,
    /// Unknown keys.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// A request as folded.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    /// Its id.
    pub id: String,
    /// The user's request in a few words.
    pub title: String,
    /// Where it stands.
    pub state: RequestState,
    /// When it was opened.
    pub opened_at: Option<DateTime<Utc>>,
    /// When it ended.
    pub closed_at: Option<DateTime<Utc>>,
    /// The threads that work on it, by id, in the order they were linked.
    pub threads: Vec<String>,
    /// How it ended (empty while open).
    pub summary: String,
    /// What changed.
    pub changed: Vec<String>,
    /// What was checked.
    pub checked: Vec<String>,
    /// What is still open.
    pub open: Vec<String>,
    /// What the hub knew of each thread's work when it ended.
    pub facts: Vec<RequestFact>,
}

impl Request {
    /// Whether it is still being worked on.
    pub fn is_open(&self) -> bool {
        self.state == RequestState::Open
    }
}

/// Every open request and the newest closed ones.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Requests {
    /// Oldest first.
    items: Vec<Request>,
    /// Requests ever opened: the next id is `r<count + 1>`.
    count: u64,
}

impl Requests {
    /// Whether no request was ever opened.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Folds an event of the hub's thread, from the hub; any other changes nothing.
    pub fn apply(&mut self, ev: &Event) {
        if ev.source != Source::Hub {
            return;
        }
        match &ev.body {
            EventBody::RequestOpened(p) => {
                self.count += 1;
                if self.get(&p.id).is_none() {
                    self.items.push(Request {
                        id: p.id.clone(),
                        title: p.title.clone(),
                        opened_at: Some(ev.ts),
                        ..Default::default()
                    });
                }
            }
            EventBody::RequestLinked(p) => {
                if let Some(r) = self.open_mut(&p.id) {
                    if !r.threads.contains(&p.thread) {
                        r.threads.push(p.thread.clone());
                    }
                }
            }
            EventBody::RequestClosed(p) => {
                let Some(r) = self.open_mut(&p.id) else {
                    return;
                };
                r.state = p.outcome;
                r.closed_at = Some(ev.ts);
                r.summary = p.summary.clone();
                r.changed = p.changed.clone();
                r.checked = p.checked.clone();
                r.open = p.open.clone();
                r.facts = p.facts.clone();
                self.trim();
            }
            _ => {}
        }
    }

    fn open_mut(&mut self, id: &str) -> Option<&mut Request> {
        self.items.iter_mut().find(|r| r.id == id && r.is_open())
    }

    /// Lets go of the closed ones past the newest [`CLOSED_KEPT`].
    fn trim(&mut self) {
        let mut closed: Vec<(Option<DateTime<Utc>>, String)> = self
            .items
            .iter()
            .filter(|r| !r.is_open())
            .map(|r| (r.closed_at, r.id.clone()))
            .collect();
        // Stable: of two closed at the same time, the one opened first goes first.
        closed.sort_by_key(|(at, _)| *at);
        let drop = closed.len().saturating_sub(CLOSED_KEPT);
        let gone: Vec<String> = closed.into_iter().take(drop).map(|(_, id)| id).collect();
        self.items.retain(|r| !gone.contains(&r.id));
    }

    /// Request `id`, open or among the newest closed.
    pub fn get(&self, id: &str) -> Option<&Request> {
        self.items.iter().find(|r| r.id == id)
    }

    /// The open ones, oldest first.
    pub fn open(&self) -> impl Iterator<Item = &Request> {
        self.items.iter().filter(|r| r.is_open())
    }

    /// The open ones thread `thread` works on, oldest first.
    pub fn open_of<'a>(&'a self, thread: &'a str) -> impl Iterator<Item = &'a Request> {
        self.open()
            .filter(move |r| r.threads.iter().any(|t| t == thread))
    }

    /// The open ones, oldest first, then the closed ones, newest first.
    pub fn list(&self) -> Vec<&Request> {
        let mut closed: Vec<&Request> = self.items.iter().filter(|r| !r.is_open()).collect();
        closed.reverse();
        closed.sort_by_key(|r| std::cmp::Reverse(r.closed_at));
        self.open().chain(closed).collect()
    }

    /// The id the next request gets.
    pub fn next_id(&self) -> String {
        format!("r{}", self.count + 1)
    }
}

/// Whether `s` reads as a request's id (`r3`), not as a title.
pub fn is_id(s: &str) -> bool {
    s.strip_prefix('r')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn count(n: u64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// A thread's own branch, read when its request ends: the thread's checkout alone says nothing of
/// it while the checkout is gone (parked), detached or on another branch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OwnBranch {
    /// The branch, without `refs/heads/` (`twr/api`).
    pub branch: String,
    /// The base it is compared with; `None`: none is known.
    pub base: Option<String>,
    /// Commits the branch has that the base lacks; `None`: not known.
    pub ahead: Option<u64>,
    /// Uncommitted files of a parked thread's worktree, which has no snapshot since.
    pub dirty_files: Option<u64>,
}

impl OwnBranch {
    /// [`OwnBranch::ahead`], or what the last snapshot of `v` says when that was of the branch.
    pub fn ahead_in(&self, v: &ThreadView) -> Option<u64> {
        self.ahead.or_else(|| {
            let git = v.git.as_ref().filter(|_| !v.parked)?;
            (git.branch.as_ref() == Some(&self.branch))
                .then_some(git.base_ahead)
                .flatten()
        })
    }
}

/// What the hub knows of `v`'s work now, `own` being its branch when it has one of its own;
/// `deleted`: the thread is gone, `v` is as it was. A landing or a review from before `since`,
/// when the request was opened, was another request's.
pub fn fact(
    v: &ThreadView,
    own: Option<&OwnBranch>,
    deleted: bool,
    since: Option<DateTime<Utc>>,
) -> RequestFact {
    let (state, detail) = work(v, own, since);
    RequestFact {
        thread: v.id.clone(),
        name: v.name.clone(),
        state,
        detail: if deleted {
            format!("{detail} (the thread was deleted)")
        } else {
            detail
        },
        review: review(v, since),
        open_risks: v.open_risks().to_vec(),
    }
}

/// Base `r` as a person names it: `refs/heads/main` is `main`, `refs/remotes/origin/main` is
/// `origin/main`; a commit or `HEAD` is where the thread started.
fn branch_name(r: &str) -> &str {
    let short = r
        .strip_prefix("refs/heads/")
        .or_else(|| r.strip_prefix("refs/remotes/"))
        .unwrap_or(r);
    let commit = short.len() >= 40 && short.bytes().all(|b| b.is_ascii_hexdigit());
    if commit || short == "HEAD" {
        "the branch it started from"
    } else {
        short
    }
}

fn work(
    v: &ThreadView,
    own: Option<&OwnBranch>,
    since: Option<DateTime<Utc>>,
) -> (WorkState, String) {
    if v.git.is_none() && own.is_none() {
        return (WorkState::Unknown, "twr can't tell what it changed".into());
    }
    // What its checkout is on. (Without a base there is nothing to say of its commits: a thread
    // in the repository's own checkout, or one whose base could not be read. A parked thread's
    // is from before it was parked.)
    let git = v.git.as_ref();
    let here = git
        .filter(|_| own.is_none() || !v.parked)
        .and_then(|g| g.base.as_deref().map(branch_name).zip(g.base_ahead));
    // Its own branch, wherever its checkout is.
    let branch = own.and_then(|o| {
        let base = o.base.as_deref().map(branch_name)?;
        Some((base, o.ahead_in(v)?, o))
    });
    let unsure = own.is_some() && branch.is_none();
    let on = |b: &str, n: u64| format!("{}, not on {b} yet", count(n, "commit"));
    let ahead = match (here, branch) {
        (Some((b, n)), _) if n > 0 => Some(on(b, n)),
        (_, Some((b, n, o))) if n > 0 => {
            let at = git.filter(|_| !v.parked).and_then(|g| g.branch.as_ref());
            Some(if v.parked || at == Some(&o.branch) {
                on(b, n)
            } else {
                format!("{} on {}, not on {b} yet", count(n, "commit"), o.branch)
            })
        }
        _ => None,
    };
    let base = here.or(branch.map(|(b, n, _)| (b, n)));
    let dirty = own
        .and_then(|o| o.dirty_files)
        .or(git.map(|g| g.dirty_files))
        .unwrap_or(0);
    if dirty > 0 {
        let files = count(dirty, "uncommitted file");
        return (
            WorkState::Uncommitted,
            match ahead {
                Some(a) => format!("{files}, and {a}"),
                None => files,
            },
        );
    }
    if let Some(a) = ahead {
        return (WorkState::Committed, a);
    }
    if unsure {
        let base = own
            .and_then(|o| o.base.as_deref())
            .map_or("the base branch", branch_name);
        return (
            WorkState::Unknown,
            format!("twr can't tell whether its commits are on {base}"),
        );
    }
    // (Asked last: a thread that landed and committed more since has that left to land.)
    let landed = v.landed.as_ref();
    if let Some(l) = landed.filter(|l| since.is_none_or(|t| l.at >= t)) {
        return (
            WorkState::Landed,
            format!(
                "{} on {} ({})",
                count(l.commit_count, "commit"),
                l.base,
                crate::land::short_id(&l.commit)
            ),
        );
    }
    match base {
        Some((b, _)) => (
            WorkState::NoChanges,
            format!("nothing that {b} doesn't have"),
        ),
        None => (WorkState::Unknown, "no uncommitted files".into()),
    }
}

fn review(v: &ThreadView, since: Option<DateTime<Utc>>) -> Option<String> {
    use crate::loops::Outcome;
    let l = v.last_loop.as_ref()?;
    if since.zip(l.ended_at).is_some_and(|(t, at)| at < t) {
        return None;
    }
    Some(
        match l.outcome {
            Outcome::Clean => "reviewed, no findings left",
            Outcome::LedgerFixedPoint => "reviewed, no new findings",
            Outcome::CapExpired => "reviewed up to its limit, with findings still coming",
            Outcome::Triaged => "reviewed once; its fixes were not reviewed again",
            Outcome::Stopped | Outcome::Failed => "its review didn't finish",
        }
        .into(),
    )
}

/// How a request the orchestrator calls done ends: `done`, or `open_points` when `open` (its
/// own lines) is not empty or `facts` say something is left. The second value is `open` with
/// the hub's lines after it.
pub fn settle(open: Vec<String>, facts: &[RequestFact]) -> (RequestState, Vec<String>) {
    let mut lines = open;
    for f in facts {
        if matches!(f.state, WorkState::Uncommitted | WorkState::Committed) {
            lines.push(format!("{}: {}", f.name, f.detail));
        }
        for risk in &f.open_risks {
            lines.push(format!("{}: open risk: {risk}", f.name));
        }
    }
    let state = if lines.is_empty() {
        RequestState::Done
    } else {
        RequestState::OpenPoints
    };
    (state, lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{GitSnapshot, HUB_THREAD};
    use crate::testkit::ThreadScript;

    fn by_hub(mut ev: Event) -> Event {
        ev.source = Source::Hub;
        ev
    }

    fn opened(hub: &mut ThreadScript, id: &str) -> Event {
        by_hub(hub.event(EventBody::RequestOpened(RequestOpened {
            id: id.into(),
            title: format!("title {id}"),
            ..Default::default()
        })))
    }

    fn closed(hub: &mut ThreadScript, id: &str, outcome: RequestState) -> Event {
        by_hub(hub.event(EventBody::RequestClosed(RequestClosed {
            id: id.into(),
            outcome,
            summary: format!("ended {id}"),
            ..Default::default()
        })))
    }

    #[test]
    fn folds_open_link_close() {
        let mut hub = ThreadScript::new(HUB_THREAD);
        let mut r = Requests::default();
        assert_eq!((r.is_empty(), r.next_id().as_str()), (true, "r1"));
        r.apply(&opened(&mut hub, "r1"));
        r.apply(&opened(&mut hub, "r2"));
        let linked = |id: &str, thread: &str| {
            EventBody::RequestLinked(RequestLinked {
                id: id.into(),
                thread: thread.into(),
                ..Default::default()
            })
        };
        r.apply(&by_hub(hub.event(linked("r1", "t1"))));
        r.apply(&by_hub(hub.event(linked("r1", "t1"))));
        r.apply(&by_hub(hub.event(linked("r2", "t1"))));
        assert_eq!(r.get("r1").unwrap().threads, ["t1"]);
        let of: Vec<&str> = r.open_of("t1").map(|r| r.id.as_str()).collect();
        assert_eq!(of, ["r1", "r2"]);

        r.apply(&closed(&mut hub, "r1", RequestState::Done));
        assert_eq!(r.get("r1").unwrap().state, RequestState::Done);
        assert_eq!(r.get("r1").unwrap().summary, "ended r1");
        assert_eq!(r.open_of("t1").count(), 1);
        // Closed is closed: a later link or ending changes nothing.
        r.apply(&by_hub(hub.event(linked("r1", "t9"))));
        r.apply(&closed(&mut hub, "r1", RequestState::Dropped));
        assert_eq!(r.get("r1").unwrap().state, RequestState::Done);
        assert_eq!(r.get("r1").unwrap().threads, ["t1"]);
        let order: Vec<&str> = r.list().iter().map(|r| r.id.as_str()).collect();
        assert_eq!(order, ["r2", "r1"]);
        assert_eq!(r.next_id(), "r3");
    }

    /// Only the hub records requests: a worker's event of the kind is not one.
    #[test]
    fn only_the_hubs_events_count() {
        let mut hub = ThreadScript::new(HUB_THREAD);
        let mut ev = opened(&mut hub, "r1");
        ev.source = Source::User("cli".into());
        let mut r = Requests::default();
        r.apply(&ev);
        assert!(r.is_empty());
    }

    #[test]
    fn keeps_the_newest_closed_and_every_open_one() {
        let mut hub = ThreadScript::new(HUB_THREAD);
        let mut r = Requests::default();
        r.apply(&opened(&mut hub, "r1"));
        for i in 2..=(CLOSED_KEPT + 4) {
            let id = format!("r{i}");
            hub.at(i as i64);
            r.apply(&opened(&mut hub, &id));
            r.apply(&closed(&mut hub, &id, RequestState::Done));
        }
        let ids: Vec<&str> = r.list().iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids.len(), CLOSED_KEPT + 1);
        assert_eq!(ids[0], "r1");
        assert_eq!(ids[1], format!("r{}", CLOSED_KEPT + 4));
        assert!(r.get("r2").is_none());
        // An id is never given twice, dropped ones included.
        assert_eq!(r.next_id(), format!("r{}", CLOSED_KEPT + 5));
    }

    fn with_git(git: GitSnapshot) -> ThreadView {
        let mut v = ThreadView::new("t1");
        v.name = "api".into();
        v.git = Some(git);
        v
    }

    #[test]
    fn a_threads_work_in_words() {
        let git = |dirty_files, base_ahead: Option<u64>| GitSnapshot {
            dirty_files,
            base: base_ahead.map(|_| "main".to_string()),
            base_ahead,
            ..Default::default()
        };
        let of = |g| {
            let f = fact(&with_git(g), None, false, None);
            (f.state, f.detail)
        };
        assert_eq!(
            of(git(0, Some(1))),
            (WorkState::Committed, "1 commit, not on main yet".into())
        );
        assert_eq!(
            of(git(2, Some(3))),
            (
                WorkState::Uncommitted,
                "2 uncommitted files, and 3 commits, not on main yet".into()
            )
        );
        assert_eq!(
            of(git(0, Some(0))),
            (
                WorkState::NoChanges,
                "nothing that main doesn't have".into()
            )
        );
        assert_eq!(of(git(0, None)).0, WorkState::Unknown);
        assert_eq!(
            fact(&ThreadView::new("t1"), None, false, None).state,
            WorkState::Unknown
        );
        assert!(fact(&with_git(git(1, None)), None, true, None)
            .detail
            .ends_with("(the thread was deleted)"));
    }

    /// The branch decides, wherever the checkout is; what is not known of it is said, a landing
    /// from before included.
    #[test]
    fn a_threads_own_branch_is_what_counts() {
        let own = |ahead, dirty_files| OwnBranch {
            branch: "twr/api".into(),
            base: Some("refs/heads/main".into()),
            ahead,
            dirty_files,
        };
        let on = |branch: Option<&str>, base_ahead: Option<u64>| GitSnapshot {
            branch: branch.map(str::to_string),
            base: base_ahead.map(|_| "refs/heads/main".to_string()),
            base_ahead,
            ..Default::default()
        };
        let of = |v: &ThreadView, own: &OwnBranch| {
            let f = fact(v, Some(own), false, None);
            (f.state, f.detail)
        };
        let detached = with_git(on(None, Some(0)));
        let left = "1 commit on twr/api, not on main yet".to_string();
        assert_eq!(
            of(&detached, &own(Some(1), None)),
            (WorkState::Committed, left)
        );
        assert_eq!(
            of(&detached, &own(Some(0), None)).0,
            WorkState::NoChanges,
            "work elsewhere that main has"
        );
        // A checkout of the branch says it too, where the branch could not be asked for.
        let there = with_git(on(Some("twr/api"), Some(0)));
        assert_eq!(of(&there, &own(None, None)).0, WorkState::NoChanges);

        let unsure = "twr can't tell whether its commits are on main".to_string();
        let mut landed = with_git(on(Some("twr/api"), None));
        landed.landed = Some(crate::reduce::Landed::default());
        for v in [&detached, &landed] {
            assert_eq!(
                of(v, &own(None, None)),
                (WorkState::Unknown, unsure.clone())
            );
        }

        // Parked: its last snapshot is old, or there never was one.
        let mut parked = there.clone();
        parked.parked = true;
        assert_eq!(of(&parked, &own(None, Some(0))).0, WorkState::Unknown);
        parked.git = None;
        assert_eq!(
            of(&parked, &own(Some(2), Some(0))),
            (WorkState::Committed, "2 commits, not on main yet".into())
        );
        assert_eq!(
            of(&parked, &own(Some(0), Some(1))),
            (WorkState::Uncommitted, "1 uncommitted file".into())
        );
    }

    /// A thread that worked on another request before: what it landed and how it was reviewed
    /// then says nothing of this one. Its open risks are open still.
    #[test]
    fn what_came_before_the_request_is_not_its_own() {
        let at = |s| DateTime::from_timestamp(s, 0).unwrap();
        let mut v = with_git(GitSnapshot {
            base: Some("main".into()),
            base_ahead: Some(0),
            ..Default::default()
        });
        v.landed = Some(crate::reduce::Landed {
            base: "main".into(),
            commit_count: 1,
            at: at(10),
            ..Default::default()
        });
        v.last_loop = Some(crate::reduce::LastLoop {
            ended_at: Some(at(9)),
            open_risks: vec!["no rate limit".into()],
            ..Default::default()
        });
        let of = |since| {
            let f = fact(&v, None, false, Some(at(since)));
            (f.state, f.review.is_some(), f.open_risks.len())
        };
        assert_eq!(of(5), (WorkState::Landed, true, 1));
        assert_eq!(of(10), (WorkState::Landed, false, 1));
        assert_eq!(of(11), (WorkState::NoChanges, false, 1));
    }

    #[test]
    fn bases_as_a_person_names_them() {
        for (base, name) in [
            ("refs/heads/main", "main"),
            ("refs/remotes/origin/dev", "origin/dev"),
            ("release/1.0", "release/1.0"),
            ("HEAD", "the branch it started from"),
            (&"a1".repeat(20), "the branch it started from"),
        ] {
            assert_eq!(branch_name(base), name);
        }
    }

    #[test]
    fn done_only_with_nothing_left() {
        let fact = |state, risks: &[&str]| RequestFact {
            name: "api".into(),
            state,
            detail: "detail".into(),
            open_risks: risks.iter().map(|r| r.to_string()).collect(),
            ..Default::default()
        };
        for state in [WorkState::Landed, WorkState::NoChanges, WorkState::Unknown] {
            assert_eq!(
                settle(vec![], &[fact(state, &[])]),
                (RequestState::Done, vec![])
            );
        }
        assert_eq!(settle(vec![], &[]).0, RequestState::Done);
        for state in [WorkState::Committed, WorkState::Uncommitted] {
            assert_eq!(
                settle(vec![], &[fact(state, &[])]),
                (RequestState::OpenPoints, vec!["api: detail".into()])
            );
        }
        assert_eq!(
            settle(
                vec!["deploy it".into()],
                &[fact(WorkState::Landed, &["no rate limit"])]
            ),
            (
                RequestState::OpenPoints,
                vec!["deploy it".into(), "api: open risk: no rate limit".into()]
            )
        );
    }

    #[test]
    fn ids_and_titles() {
        assert!(is_id("r12"));
        for title in ["r", "r1x", "rate limit", "R1", ""] {
            assert!(!is_id(title), "{title}");
        }
    }
}

//! Landing: `thread.land {threads}` (`twr land`, the orchestrator's `land_thread` tool) merges
//! workers' branches into their bases once the user confirms it on a card.
//!
//! Nothing is merged without the user's word. The request checks each thread and raises one
//! land card: a question the hub raises on [`HUB_THREAD`] (`ext.twr.`[`LAND_KEY`], a
//! [`LandCard`]; options [`LAND`] and [`CANCEL`]) that says what each branch brings to which
//! base. A thread that can't land refuses the whole request, with a sentence each that says
//! what to do next.
//!
//! Checked when the card is raised and again when it is confirmed:
//!
//! - by the hub ([`Core::refuse_land`]): the thread is a worker with a worktree and a branch of
//!   its own; it has no open turn, background work, loop or queued prompt; nobody is attached
//!   to it, and it is not being parked, resumed, trimmed or deleted; its box is connected and
//!   its runner lands ([`twr_core::land::LAND_VERSION`]);
//! - on its box ([`twr_core::git::GitOps::land_plan`]): the worktree is on that branch with nothing
//!   uncommitted; the branch has commits its base lacks; the base is a local branch; git
//!   merges the two without a conflict.
//!
//! [`LAND`] lands the card's threads in order ([`Hub::respond_land_card`]). Each one is checked
//! again on the base as it is then, holding its repository (`Reservations`: no deletion removes
//! anything of it meanwhile), and lands only the commit the card named, on the base commit the
//! card named or the one an earlier thread of the same card left. A thread that is refused
//! stops none of the others. What was made is recorded thread by thread as it is made
//! (`thread.landed` on the worker), and the card's `attention.resolved` says all of it
//! (`ext.twr.`[`LANDED_KEY`], a [`LandResult`]): so that event follows the merges, and the card
//! stays open while they run (a second answer is `conflict`).
//!
//! **A crash, or a box that goes away, between a merge and its record.** The base's reflog
//! names the card and the branch ([`twr_core::land::reflog_message`]), so the hub finds the
//! landing again ([`twr_core::git::GitOps::land_find`]) rather than make it twice: when it starts and when the
//! box reconnects ([`Hub::reconcile_land_cards`]), and before each landing of a card answered
//! again. A landing found is recorded then, and closes the card: the card's threads that had
//! not landed are listed as refused, to be asked for again. An open card whose branches are all
//! in their bases already closes too. Any other card stays open, waiting for the user.
//!
//! Only the user answers a land card. An orchestrator's reset withdraws the ones it asked for.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use twr_core::event::{
    Answer, AttentionRaised, AttentionReason, AttentionResolved, Event, EventBody, ResolvedBy,
    Source, ThreadLanded, HUB_THREAD,
};
use twr_core::land::{
    counted, LandApply, LandBy, LandCard, LandCheck, LandDone, LandFind, LandFound, LandItem,
    LandOutcome, LandPlan, LandRefused, LandRequest, LandResult, LandedThread, LANDED_KEY,
    LAND_KEY, LAND_THREADS_MAX, LAND_VERSION,
};
use twr_core::proto::{codes, RpcError};
use twr_core::reduce::{AttentionItem, ThreadView};

use super::attention::answer_of;
use super::git::{snapshot_soon, Workspace};
use super::proposal::SUPERSEDED;
use super::{
    append_err, internal, new_id, rpc, twr_ext_map, AnswerFor, Batch, Caller, Core, Hub, Inner,
    Response, LOCAL_BOX,
};

/// The land card's option that lands its threads.
pub const LAND: &str = "Land";
/// The land card's option that closes it.
pub const CANCEL: &str = "Cancel";

/// How long a request waits for a change at work in the repository (a deletion, a worktree
/// being made) before it says so instead of landing.
const RESERVE_WAIT: Duration = Duration::from_secs(20);

/// Most commit subjects a card's summary quotes per thread (its `ext` lists more).
const SUMMARY_COMMITS: usize = 5;

/// The hub's land cards (rebuilt from the log, `hub::checkpoint`).
#[derive(PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct LandState {
    /// The open ones, by attention id.
    pub(super) cards: HashMap<String, LandCard>,
    /// Those being landed or settled now: answered by no one else meanwhile. Memory only.
    #[serde(skip)]
    running: HashSet<String>,
    /// The checkouts (box, directory) a landing is moving now: no thread in one starts a turn
    /// meanwhile. Memory only.
    #[serde(skip)]
    moving: Vec<(String, PathBuf)>,
}

impl LandState {
    /// The fields checkpoints skip that are set (tests, `hub::checkpoint`).
    #[cfg(test)]
    pub(super) fn skipped_set(&self) -> Vec<&'static str> {
        let LandState {
            cards: _,
            running,
            moving,
        } = self;
        let mut set = Vec::new();
        if !running.is_empty() {
            set.push("land.running");
        }
        if !moving.is_empty() {
            set.push("land.moving");
        }
        set
    }
}

/// Holds a card in [`LandState::running`]; dropped (never under the core lock), it lets go.
struct Running {
    hub: Arc<Inner>,
    card: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.hub.core().land.running.remove(&self.card);
    }
}

/// Holds a checkout in [`LandState::moving`]; dropped (never under the core lock), it lets go
/// and dispatches what the threads there were sent meanwhile.
struct Moving {
    hub: Arc<Inner>,
    at: (String, PathBuf),
}

impl Drop for Moving {
    fn drop(&mut self) {
        let mut core = self.hub.core();
        if let Some(i) = core.land.moving.iter().position(|m| *m == self.at) {
            core.land.moving.swap_remove(i);
        }
        for id in core.threads_in(&self.at.0, &self.at.1) {
            if let Err(e) = core.try_dispatch(&self.hub, &id) {
                tracing::warn!(thread = %id, error = %format!("{e:#}"), "dispatch after a landing failed");
            }
        }
    }
}

/// A thread to land, as the hub knows it.
#[derive(Debug, Clone)]
struct Target {
    id: String,
    name: String,
    project: Option<String>,
    box_name: String,
    request: LandRequest,
    open_risks: Vec<String>,
}

/// Why a landing stopped without an answer: not a refusal, the card stays open.
struct Trouble(RpcError);

/// What came of one thread of a confirmed card.
enum Step {
    Landed(LandDone),
    Refused(String),
}

/// Adds what came of `item` to `result`.
fn note(result: &mut LandResult, item: &LandItem, step: Step) {
    match step {
        Step::Landed(done) => result.landed.push(LandedThread {
            thread: item.thread.clone(),
            name: item.name.clone(),
            base: done.base,
            commit: done.commit,
            commit_count: done.commit_count,
        }),
        Step::Refused(why) => result.refused.push(LandRefused {
            thread: item.thread.clone(),
            name: item.name.clone(),
            why,
        }),
    }
}

/// `base` without `refs/heads/`.
fn short_base(base: &str) -> &str {
    base.strip_prefix("refs/heads/").unwrap_or(base)
}

/// Why box `name`'s runner can't land (none of it in its inventory, or an older version):
/// update it.
fn too_old(name: &str, version: &str) -> String {
    format!(
        "box {name} runs twr {version}, whose runner can't land: update twr on the box \
         (`twr box install {name}` for an SSH or container box; `twr update` there, then \
         restart the runner, for a dial-in one)"
    )
}

/// The card's item for `t` as `plan` found it.
fn item_of(t: &Target, plan: LandPlan) -> LandItem {
    LandItem {
        thread: t.id.clone(),
        name: t.name.clone(),
        project: t.project.clone(),
        branch: t.request.branch.clone(),
        base: plan.base,
        tip: plan.tip,
        base_tip: plan.base_tip,
        commits: plan.commits,
        commit_count: plan.commit_count,
        files: plan.files,
        insertions: plan.insertions,
        deletions: plan.deletions,
        open_risks: t.open_risks.clone(),
    }
}

/// `3 commits, 5 files (+120 -4)`.
fn size_of(i: &LandItem) -> String {
    format!(
        "{}, {} (+{} -{})",
        counted(i.commit_count, "commit"),
        counted(i.files, "file"),
        i.insertions,
        i.deletions
    )
}

/// What the card asks, in words: every thread, its base, its size, its newest commits and what
/// a review of it left open.
fn summary_of(items: &[LandItem]) -> String {
    let details = |i: &LandItem, indent: &str| {
        let mut out = String::new();
        for c in i.commits.iter().take(SUMMARY_COMMITS) {
            out.push_str(&format!("\n{indent}- {}", c.subject));
        }
        let shown = i.commits.len().min(SUMMARY_COMMITS) as u64;
        if i.commit_count > shown {
            out.push_str(&format!("\n{indent}- and {} more", i.commit_count - shown));
        }
        for r in &i.open_risks {
            out.push_str(&format!("\n{indent}Open risk: {r}"));
        }
        out
    };
    match items {
        [i] => format!(
            "Land {} on {}? {}{}",
            i.name,
            i.base,
            size_of(i),
            details(i, "")
        ),
        _ => {
            let mut out = format!("Land {} threads?", items.len());
            for i in items {
                out.push_str(&format!(
                    "\n{} on {}: {}{}",
                    i.name,
                    i.base,
                    size_of(i),
                    details(i, "  ")
                ));
            }
            out
        }
    }
}

/// The result of `thread.land`: the card and what it lands.
fn card_json(item: &AttentionItem, card: &LandCard, existing: bool) -> Value {
    json!({
        "status": "needs_confirmation",
        "card": {
            "attn_id": item.attn_id,
            "revision": item.revision,
            "summary": item.summary,
        },
        "existing": existing,
        "threads": card.threads,
        "message": format!(
            "Not landed yet: only the user can confirm it ({LAND} on the card, or `twr respond \
             {}@{} {LAND}`). Tell the user it is waiting for them.",
            item.attn_id, item.revision
        ),
    })
}

/// Whether a newer card replaced the one that closed with `p`, or its conversation ended.
fn superseded(p: &AttentionResolved) -> bool {
    p.answer.as_ref().is_some_and(|a| a.decision == SUPERSEDED)
}

/// What came of the land card that closed with `p`; `None`: cancelled.
fn result_of(p: &AttentionResolved) -> Option<LandResult> {
    let e = p.ext.as_ref()?;
    serde_json::from_value(e.get("twr")?.get(LANDED_KEY)?.clone()).ok()
}

/// The notice line that wakes the orchestrator when land card `attn_id` closes with `p`, for
/// the requests its threads work on: `- land_card=<id> landed=["api on main"]
/// not_landed=["web"]`. `None`: a newer card replaced it.
pub(super) fn notice_line(attn_id: &str, card: &LandCard, p: &AttentionResolved) -> Option<String> {
    if superseded(p) {
        return None;
    }
    let (landed, left): (Vec<String>, Vec<String>) = match result_of(p) {
        Some(r) => (
            r.landed
                .iter()
                .map(|x| format!("{} on {}", x.name, x.base))
                .collect(),
            r.refused.iter().map(|x| x.name.clone()).collect(),
        ),
        None => {
            let all = card.threads.iter().map(|i| i.name.clone()).collect();
            (Vec::new(), all)
        }
    };
    let cancelled = match landed.is_empty() && result_of(p).is_none() {
        true => " cancelled",
        false => "",
    };
    Some(format!(
        "- land_card={attn_id}{cancelled} landed={} not_landed={}",
        json!(landed),
        json!(left)
    ))
}

/// What the orchestrator is told when land card `attn_id` closes with `p`: what did not land,
/// and why (what landed is told thread by thread, with `thread.landed`). `None`: nothing more
/// to say (all of it landed, or a newer card replaced it).
pub(super) fn outcome_text(
    attn_id: &str,
    card: &LandCard,
    p: &AttentionResolved,
) -> Option<String> {
    if superseded(p) {
        return None;
    }
    match result_of(p) {
        Some(r) if r.refused.is_empty() => None,
        Some(r) => Some(format!(
            "Land card {attn_id}: not landed: {}.",
            r.refused
                .iter()
                .map(|x| format!("{} ({})", x.name, x.why))
                .collect::<Vec<_>>()
                .join("; ")
        )),
        None => Some(format!(
            "Land card {attn_id} was cancelled: {} did not land.",
            card.threads
                .iter()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

impl Core {
    /// Why thread `id` can't land now, in one sentence naming it, as far as the hub knows
    /// (its box checks the rest). Reads the queue from the store.
    fn refuse_land(&self, hub: &Inner, id: &str) -> Result<Target, String> {
        let Some(view) = self.registry.get(id) else {
            return Err(format!("thread {id} is not there any more"));
        };
        let name = view.name.clone();
        if view.is_orchestrator() {
            return Err(format!(
                "{name} is an orchestrator thread: it has no branch of its own to land"
            ));
        }
        let rt = self.rt.get(id);
        let own = match (rt.map(|r| &r.workspace), &view.repo, &view.worktree) {
            (Some(Workspace::Worktree { branch, .. }), Some(repo), Some(worktree)) => {
                Some((branch.clone(), repo.clone(), worktree.clone()))
            }
            _ => None,
        };
        let Some((branch, repo, worktree)) = own else {
            return Err(format!(
                "{name} has no worktree and branch of its own: its work is in {} already",
                view.worktree.as_deref().unwrap_or("its directory")
            ));
        };
        if rt.is_some_and(|r| r.deleting) {
            return Err(format!("{name} is being deleted"));
        }
        if let Some(c) = view.attached.as_deref().or_else(|| {
            rt.and_then(|r| r.attach.as_ref())
                .map(|a| a.client.as_str())
        }) {
            return Err(format!(
                "{name} is attached by {c}: detach, then ask to land it again"
            ));
        }
        if rt.is_some_and(|r| r.park.is_some() || r.resuming || r.trimming) {
            return Err(format!(
                "{name} is being parked, resumed or trimmed: ask to land it again when that is \
                 done"
            ));
        }
        if view.parked {
            return Err(format!(
                "{name} is parked: resume it, then ask to land it again"
            ));
        }
        if view.current_turn.is_some() {
            return Err(format!(
                "{name} is working: ask to land it again when its turn is over, or stop it"
            ));
        }
        if view.r#loop.is_some() {
            return Err(format!(
                "{name} runs a loop: ask to land it again when the loop is over, or stop the loop"
            ));
        }
        if !view.background_tasks.is_empty() {
            return Err(format!(
                "{name} has {} running: ask to land it again when that is over, or stop it",
                counted(view.background_tasks.len() as u64, "background task")
            ));
        }
        let queued = self
            .store
            .pending_count(id)
            .map_err(|e| format!("{name}'s queue can't be read ({e:#}): try again"))?
            + self
                .after
                .pending
                .values()
                .filter(|g| g.target == id)
                .count() as u64;
        if queued > 0 {
            return Err(format!(
                "{name} has {} waiting: ask to land it again once it did that work, or cancel \
                 it",
                counted(queued, "queued message")
            ));
        }
        let Some(base) = self.readiness_base(hub, id) else {
            return Err(format!(
                "{name} has no known base to land on: set `base` for its project in the \
                 configuration (`[projects.<name>] base = \"main\"`)"
            ));
        };
        self.require_box(view)
            .map_err(|e| format!("{name} can't land now: {}", e.message))?;
        if view.box_name != LOCAL_BOX {
            let info = hub.remote(&view.box_name).and_then(|r| r.info());
            if let Some(info) = info.filter(|i| i.land.is_none_or(|v| v < LAND_VERSION)) {
                return Err(format!(
                    "{name} can't land: {}",
                    too_old(&view.box_name, &info.version)
                ));
            }
        }
        Ok(Target {
            id: id.to_string(),
            name: name.clone(),
            project: view.project.clone(),
            box_name: view.box_name.clone(),
            request: LandRequest {
                thread: name,
                repo: PathBuf::from(repo),
                worktree: PathBuf::from(worktree),
                branch,
                base,
            },
            open_risks: view.open_risks().to_vec(),
        })
    }

    /// The name of a thread working now in `checkout` on box `box_name`, other than `id`:
    /// files must not move under it.
    fn working_in(&self, box_name: &str, checkout: &Path, id: &str) -> Option<String> {
        self.threads_in(box_name, checkout)
            .into_iter()
            .filter(|t| t != id)
            .filter_map(|t| self.registry.get(&t))
            .find(|v| {
                v.current_turn.is_some()
                    || !v.background_tasks.is_empty()
                    || v.attached.is_some()
                    || self.rt.get(&v.id).is_some_and(|r| r.attach.is_some())
            })
            .map(|v| v.name.clone())
    }

    /// The worker threads whose directory is in `checkout` on box `box_name`.
    fn threads_in(&self, box_name: &str, checkout: &Path) -> Vec<String> {
        self.registry
            .list()
            .into_iter()
            .filter(|v| v.box_name == box_name && self.is_in(v, checkout))
            .map(|v| v.id.clone())
            .collect()
    }

    /// Whether worker `v`'s directory is in `checkout` of its box.
    fn is_in(&self, v: &ThreadView, checkout: &Path) -> bool {
        let Some(dir) = v.worktree.as_deref().map(Path::new) else {
            return false;
        };
        // (A worktree of its own inside the checkout is another checkout.)
        !v.is_orchestrator()
            && match self.managed_worktree(&v.id) {
                Some(_) => dir == checkout,
                None => dir.starts_with(checkout),
            }
    }

    /// Whether a landing is moving the files `v` works on: it starts no turn meanwhile.
    pub(super) fn landing_under(&self, v: &ThreadView) -> bool {
        self.land
            .moving
            .iter()
            .any(|(b, dir)| *b == v.box_name && self.is_in(v, dir))
    }

    /// An open land card that lands exactly `items`, in their order.
    fn open_land_card(&self, items: &[LandItem]) -> Option<(AttentionItem, LandCard)> {
        self.land
            .cards
            .iter()
            .filter(|(_, c)| c.threads == items)
            .find_map(|(id, c)| Some((self.attention.get(id)?.clone(), c.clone())))
    }

    /// Raises the land card for `items`, in the place of the open ones that land some of these
    /// threads and no other.
    fn raise_land_card(
        &mut self,
        hub: &Inner,
        by: LandBy,
        items: Vec<LandItem>,
    ) -> Result<Value, RpcError> {
        let mut replaced: Vec<String> = self
            .land
            .cards
            .iter()
            .filter(|(id, c)| {
                self.attention.get(id).is_some()
                    && c.threads
                        .iter()
                        .all(|x| items.iter().any(|i| i.thread == x.thread))
            })
            .map(|(id, _)| id.clone())
            .collect();
        replaced.sort();
        if let Some(id) = replaced.iter().find(|id| self.land.running.contains(*id)) {
            return Err(landing_now(id));
        }
        let attn_id = new_id();
        let mut batch = Batch::default();
        for old in &replaced {
            batch.push(
                HUB_THREAD,
                None,
                Source::Hub,
                EventBody::AttentionResolved(AttentionResolved {
                    attn_id: old.clone(),
                    by: ResolvedBy::User,
                    answer: Some(Answer::new(SUPERSEDED)),
                    ext: twr_ext_map(json!({ "superseded_by": attn_id })),
                    ..Default::default()
                }),
            );
        }
        let summary = summary_of(&items);
        let card = LandCard { by, threads: items };
        batch.push(
            HUB_THREAD,
            None,
            Source::Hub,
            EventBody::AttentionRaised(AttentionRaised {
                attn_id: attn_id.clone(),
                reason: AttentionReason::Question,
                summary,
                options: vec![LAND.into(), CANCEL.into()],
                ext: twr_ext_map(json!({ LAND_KEY: card })),
                ..Default::default()
            }),
        );
        self.append_batch(hub, batch).map_err(append_err)?;
        let item = self.open_item(&attn_id)?;
        Ok(card_json(&item, &card, false))
    }

    /// Whether `response` to land card `item` lands it ([`LAND`]) or closes it ([`CANCEL`], a
    /// dismissal). The orchestrator answers none (`relay_forbidden`); a card being landed takes
    /// no other answer (`conflict`).
    fn lands(
        &self,
        item: &AttentionItem,
        response: Response,
        caller: &Caller,
    ) -> Result<bool, RpcError> {
        if caller.is_orchestrator() {
            return Err(rpc(
                codes::RELAY_FORBIDDEN,
                format!(
                    "{} asks the user to confirm landing threads: only the user answers it \
                     ({LAND} or {CANCEL}); tell the user it is waiting for them",
                    item.attn_id
                ),
            ));
        }
        let land = match response {
            Response::Dismiss => false,
            r => {
                let answer = answer_of(r, item, &item.attn_id)?;
                let d = answer.decision.trim();
                if d.eq_ignore_ascii_case(LAND) {
                    true
                } else if d.eq_ignore_ascii_case(CANCEL) {
                    false
                } else {
                    return Err(rpc(
                        codes::BAD_REQUEST,
                        format!(
                            "{} is a land card: answer {LAND} or {CANCEL} (or dismiss it)",
                            item.attn_id
                        ),
                    ));
                }
            }
        };
        if self.land.running.contains(&item.attn_id) {
            return Err(landing_now(&item.attn_id));
        }
        Ok(land)
    }

    /// The user's answer to land card `item` where nothing can wait for git: [`CANCEL`] or a
    /// dismissal closes it. [`LAND`] is `conflict` there: `attention.respond` lands
    /// ([`Hub::respond_land_card`]).
    pub(super) fn answer_land_card(
        &mut self,
        hub: &Inner,
        item: &AttentionItem,
        response: Response,
        caller: &Caller,
    ) -> Result<Event, RpcError> {
        let dismissed = matches!(response, Response::Dismiss);
        if self.lands(item, response, caller)? {
            return Err(rpc(
                codes::CONFLICT,
                format!(
                    "{} lands threads: answer {LAND} on the card itself, or with `twr respond \
                     {}@{} {LAND}`",
                    item.attn_id, item.attn_id, item.revision
                ),
            ));
        }
        let answer = match dismissed {
            true => super::route::CANCEL,
            false => CANCEL,
        };
        self.close_land_card(hub, &item.attn_id, caller.source(), answer, None)
    }

    /// Resolves land card `attn_id` with `answer` and what came of it.
    fn close_land_card(
        &mut self,
        hub: &Inner,
        attn_id: &str,
        source: Source,
        answer: &str,
        result: Option<&LandResult>,
    ) -> Result<Event, RpcError> {
        self.append(
            hub,
            HUB_THREAD,
            None,
            source,
            EventBody::AttentionResolved(AttentionResolved {
                attn_id: attn_id.to_string(),
                by: ResolvedBy::User,
                answer: Some(Answer::new(answer)),
                ext: result.and_then(|r| twr_ext_map(json!({ LANDED_KEY: r }))),
                ..Default::default()
            }),
        )
        .map_err(append_err)
    }

    /// Records that card `attn_id` landed `item`, unless the thread's latest landing is this
    /// one already (a card answered again after a trouble).
    fn record_landed(
        &mut self,
        hub: &Inner,
        attn_id: &str,
        item: &LandItem,
        done: &LandDone,
        source: Source,
    ) -> Result<(), RpcError> {
        let known = |l: &twr_core::reduce::Landed| l.commit == done.commit && l.base == done.base;
        match self.registry.get(&item.thread) {
            Some(v) if v.landed.as_ref().is_some_and(known) => return Ok(()),
            Some(_) => {}
            // Deleted since (a landing found again after a restart): the card says it landed.
            None => return Ok(()),
        }
        self.append(
            hub,
            &item.thread,
            None,
            source,
            EventBody::ThreadLanded(ThreadLanded {
                branch: item.branch.clone(),
                base: done.base.clone(),
                commit: done.commit.clone(),
                previous: done.previous.clone(),
                commit_count: done.commit_count,
                files: done.files,
                by: "user".into(),
                attn_id: attn_id.to_string(),
                ..Default::default()
            }),
        )
        .map(|_| ())
        .map_err(append_err)
    }

    /// Withdraws the land cards the orchestrator asked for (its reset): resolved `superseded`.
    /// Those the user asked for stay, and so does one being landed.
    pub(super) fn supersede_orchestrator_land_cards(&self, batch: &mut Batch, source: &Source) {
        let mut cards: Vec<&String> = self
            .land
            .cards
            .iter()
            .filter(|(id, c)| {
                c.by == LandBy::Orchestrator
                    && self.attention.get(id).is_some()
                    && !self.land.running.contains(*id)
            })
            .map(|(id, _)| id)
            .collect();
        cards.sort();
        for id in cards {
            batch.push(
                HUB_THREAD,
                None,
                source.clone(),
                EventBody::AttentionResolved(AttentionResolved {
                    attn_id: id.clone(),
                    by: ResolvedBy::User,
                    answer: Some(Answer::new(SUPERSEDED)),
                    ..Default::default()
                }),
            );
        }
    }

    /// The threads whose git facts a landing of `item`'s thread on `base` changes: itself, and
    /// those of its repository that compare with that base or work in its own checkout.
    fn on_base(&self, hub: &Inner, item: &LandItem, base: &str) -> Vec<String> {
        let Some(landed) = self.registry.get(&item.thread) else {
            return Vec::new();
        };
        self.registry
            .list()
            .into_iter()
            .filter(|v| v.box_name == landed.box_name && v.repo == landed.repo)
            .filter(|v| match self.readiness_base(hub, &v.id) {
                Some(b) => v.id == landed.id || short_base(&b) == base,
                None => true,
            })
            .map(|v| v.id.clone())
            .collect()
    }
}

/// The card is being landed (or settled) now.
fn landing_now(attn_id: &str) -> RpcError {
    rpc(
        codes::CONFLICT,
        format!("land card {attn_id} is being landed now: wait for it to finish"),
    )
}

impl Hub {
    /// `thread.land {threads}` (`queries`, 1 to [`LAND_THREADS_MAX`]; the same thread twice
    /// counts once), from a user or the orchestrator: checks each thread and raises the land
    /// card for them, or returns the open card that says the same (`existing`). An open card
    /// for some of these threads and no other is replaced. When a thread can't land, nothing is
    /// raised: `conflict` says why, a sentence per thread. Returns `{status:
    /// "needs_confirmation", card: {attn_id, revision, summary}, existing, threads:
    /// [LandItem], message}`.
    pub async fn land_threads(
        &self,
        queries: &[String],
        caller: &Caller,
    ) -> Result<Value, RpcError> {
        if queries.is_empty() || queries.len() > LAND_THREADS_MAX {
            return Err(rpc(
                codes::BAD_REQUEST,
                format!(
                    "name 1 to {LAND_THREADS_MAX} threads to land ({} given)",
                    queries.len()
                ),
            ));
        }
        let hub = &self.inner;
        let (checked, _ops) = {
            let core = hub.core();
            if core.shutting_down {
                return Err(rpc(codes::CONFLICT, "hub is shutting down"));
            }
            let mut ids: Vec<String> = Vec::new();
            for q in queries {
                let id = core.resolve(q)?;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            let mut checked = Vec::new();
            let mut ops = Vec::new();
            for id in ids {
                let t = core.refuse_land(hub, &id);
                if let Ok(t) = &t {
                    ops.extend(core.reserve_box(hub, &t.box_name)?);
                }
                checked.push((core.thread_name(&id), t));
            }
            (checked, ops)
        };
        let mut items = Vec::new();
        let mut why = Vec::new();
        for (name, t) in checked {
            let found = match t {
                Ok(t) => self.plan(&t).await.map(|plan| item_of(&t, plan)),
                Err(e) => Err(e),
            };
            match found {
                Ok(i) => items.push(i),
                Err(e) => why.push((name, e)),
            }
        }
        if !why.is_empty() {
            return Err(rpc(codes::CONFLICT, refusals(&why, &items)));
        }
        let mut core = hub.core();
        if core.shutting_down {
            return Err(rpc(codes::CONFLICT, "hub is shutting down"));
        }
        // Checked again: the lock was released meanwhile (a turn may have started).
        let why: Vec<(String, String)> = items
            .iter()
            .filter_map(|i| {
                let e = core.refuse_land(hub, &i.thread).err()?;
                Some((i.name.clone(), e))
            })
            .collect();
        if !why.is_empty() {
            return Err(rpc(codes::CONFLICT, refusals(&why, &[])));
        }
        if let Some((item, card)) = core.open_land_card(&items) {
            if core.land.running.contains(&item.attn_id) {
                return Err(landing_now(&item.attn_id));
            }
            return Ok(card_json(&item, &card, true));
        }
        let by = match caller.is_orchestrator() {
            true => LandBy::Orchestrator,
            false => LandBy::User,
        };
        core.raise_land_card(hub, by, items)
    }

    /// What landing `t` would do now, or why it can't.
    async fn plan(&self, t: &Target) -> Result<LandPlan, String> {
        let hub = &self.inner;
        let host = hub
            .host(&t.box_name)
            .ok_or_else(|| format!("{} can't land now: box {} is gone", t.name, t.box_name))?;
        let git = host.git();
        // Not while a deletion removes something of the repository.
        let held = tokio::time::timeout(
            RESERVE_WAIT,
            hub.reservations
                .reserve_repository(&t.box_name, git.as_ref(), &t.request.repo),
        )
        .await
        .map_err(|_| repository_busy(&t.name))?;
        match held.during(git.land_plan(t.request.clone())).await {
            Ok(LandCheck::Ready { plan }) => Ok(plan),
            Ok(LandCheck::Contained { base }) => Err(contained(&t.name, &base)),
            Ok(LandCheck::Refused { why }) => Err(why),
            Err(e) => Err(format!("{} could not be checked: {e:#}", t.name)),
        }
    }

    /// Whether open attention item `attn_id` is a land card, whose answer lands
    /// ([`Hub::respond_land_card`]).
    pub fn is_land_card(&self, attn_id: &str) -> bool {
        self.inner.core().land.cards.contains_key(attn_id)
    }

    /// [`Hub::respond_land_card`] with the option at `index` (0-based).
    pub async fn respond_land_card_option(
        &self,
        attn_id: &str,
        index: usize,
        revision: Option<u64>,
        caller: &Caller,
    ) -> Result<Event, RpcError> {
        let response = Response::Option {
            index,
            message: None,
        };
        self.answer_land(attn_id, response, revision, caller).await
    }

    /// The user's answer to land card `attn_id` (`attention.respond`): [`LAND`] lands its
    /// threads, one after the other, and returns once that is over with the card's
    /// `attention.resolved` (what landed and what did not in `ext.twr.`[`LANDED_KEY`]);
    /// [`CANCEL`] closes it. When a box goes away or git fails before a thread's outcome is
    /// known, the error says so and the card stays open: what landed is recorded, and answering
    /// again goes on from there. The landing goes on when the caller goes away.
    pub async fn respond_land_card(
        &self,
        attn_id: &str,
        answer: Answer,
        revision: Option<u64>,
        caller: &Caller,
    ) -> Result<Event, RpcError> {
        self.answer_land(attn_id, Response::Answer(answer), revision, caller)
            .await
    }

    async fn answer_land(
        &self,
        attn_id: &str,
        response: Response,
        revision: Option<u64>,
        caller: &Caller,
    ) -> Result<Event, RpcError> {
        let hub = &self.inner;
        let (card, running) = {
            let mut core = hub.core();
            let item = core.open_item(attn_id)?;
            let basis = revision.map_or(AnswerFor::Unspecified, AnswerFor::Revision);
            core.check_answer_basis(attn_id, &item, caller, basis)?;
            let Some(card) = core.land.cards.get(attn_id).cloned() else {
                return Err(rpc(
                    codes::BAD_REQUEST,
                    format!("{attn_id} is not a land card"),
                ));
            };
            if !core.lands(&item, response, caller)? {
                return core.close_land_card(hub, attn_id, caller.source(), CANCEL, None);
            }
            if core.shutting_down {
                return Err(rpc(codes::CONFLICT, "hub is shutting down"));
            }
            core.land.running.insert(attn_id.to_string());
            let running = Running {
                hub: Arc::clone(hub),
                card: attn_id.to_string(),
            };
            (card, running)
        };
        // A task of its own: it goes on when the client that answered goes away.
        let (h, attn_id, caller) = (self.clone(), attn_id.to_string(), caller.clone());
        tokio::spawn(async move {
            let out = h.run_land_card(&attn_id, &card, &caller).await;
            drop(running);
            out
        })
        .await
        .map_err(internal)?
    }

    /// Lands the threads of confirmed card `attn_id` in order and resolves it.
    async fn run_land_card(
        &self,
        attn_id: &str,
        card: &LandCard,
        caller: &Caller,
    ) -> Result<Event, RpcError> {
        let hub = &self.inner;
        let mut result = LandResult::default();
        // Where this card left each base it moved: by box, git common directory and base.
        let mut left: HashMap<(String, PathBuf, String), String> = HashMap::new();
        for item in &card.threads {
            let step = match self.land_one(attn_id, item, &mut left, caller).await {
                Ok(s) => s,
                Err(Trouble(e)) => {
                    let mut said = e.message;
                    if !result.landed.is_empty() {
                        let names: Vec<&str> =
                            result.landed.iter().map(|l| l.name.as_str()).collect();
                        said = format!("{said} ({} landed)", names.join(", "));
                    }
                    return Err(rpc(
                        &e.code,
                        format!("{said}; the card stays open: answer it again to go on"),
                    ));
                }
            };
            note(&mut result, item, step);
        }
        let mut core = hub.core();
        core.open_item(attn_id)?;
        let mut ev = core.close_land_card(hub, attn_id, caller.source(), LAND, Some(&result))?;
        // The answer says all of it: the event as logged has a long result in a blob.
        if let EventBody::AttentionResolved(p) = &mut ev.body {
            p.ext = twr_ext_map(json!({ LANDED_KEY: result }));
            p.extra.clear();
        }
        Ok(ev)
    }

    /// Lands `item` of card `attn_id` and records it, or says why not. `left`: where the card's
    /// earlier landings left their bases.
    async fn land_one(
        &self,
        attn_id: &str,
        item: &LandItem,
        left: &mut HashMap<(String, PathBuf, String), String>,
        caller: &Caller,
    ) -> Result<Step, Trouble> {
        let hub = &self.inner;
        // Where its repository is, for a runner that can say what this card did there.
        let (at, _op) = {
            let core = hub.core();
            if core.shutting_down {
                return Err(Trouble(rpc(codes::CONFLICT, "hub is shutting down")));
            }
            if core.registry.is_deleted(&item.thread) {
                return Ok(Step::Refused(format!("{} was deleted", item.name)));
            }
            let mut at = None;
            let mut op = None;
            if let Some(v) = core.registry.get(&item.thread) {
                // Its box being away says nothing about the thread: the card waits for it.
                core.require_box(v).map_err(Trouble)?;
                op = core.reserve_box(hub, &v.box_name).map_err(Trouble)?;
                let info = hub.remote(&v.box_name).and_then(|r| r.info());
                let old = info.is_some_and(|i| i.land.is_none_or(|v| v < LAND_VERSION));
                at = v.repo.as_ref().filter(|_| !old).and_then(|repo| {
                    let git = hub.host(&v.box_name)?.git();
                    Some((git, v.box_name.clone(), PathBuf::from(repo)))
                });
            }
            (at, op)
        };
        let failed = |e: anyhow::Error| Trouble(git_trouble(&item.name, &e));
        // This card landed it already: a trouble, or a crash, came before its record or before
        // the card's next thread. First, whatever the thread does since: it is on its base.
        let mut found = None;
        if let Some((git, box_name, repo)) = &at {
            let find = find_of(item, repo, attn_id);
            if let LandFound::Landed { done } = git.land_find(find).await.map_err(failed)? {
                let common = git.git_common_dir(repo.clone()).await.map_err(failed)?;
                found = Some(((box_name.clone(), common, item.base.clone()), done));
            }
        }
        let (key, done) = if let Some(found) = found {
            found
        } else {
            let t = match hub.core().refuse_land(hub, &item.thread) {
                Ok(t) => t,
                Err(why) => return Ok(Step::Refused(why)),
            };
            if t.request.branch != item.branch {
                return Ok(Step::Refused(format!(
                    "{} works on {} now, not {}: ask to land it again",
                    t.name, t.request.branch, item.branch
                )));
            }
            let Some((git, ..)) = at else {
                return Err(Trouble(rpc(
                    codes::BOX_OFFLINE,
                    format!("box {} is gone", t.box_name),
                )));
            };
            let common = git
                .git_common_dir(t.request.repo.clone())
                .await
                .map_err(failed)?;
            let Ok(held) = tokio::time::timeout(
                RESERVE_WAIT,
                hub.reservations
                    .reserve_repository(&t.box_name, git.as_ref(), &t.request.repo),
            )
            .await
            else {
                return Ok(Step::Refused(repository_busy(&t.name)));
            };
            let key = (t.box_name.clone(), common, item.base.clone());
            // Found by a review since: the user confirmed a card that did not say it.
            if let Some(risk) = t.open_risks.iter().find(|r| !item.open_risks.contains(r)) {
                return Ok(Step::Refused(format!(
                    "a review of {} found an open risk this card did not show ({risk}): ask to \
                     land it again",
                    t.name
                )));
            }
            let plan = match held
                .during(git.land_plan(t.request.clone()))
                .await
                .map_err(failed)?
            {
                LandCheck::Ready { plan } => plan,
                LandCheck::Contained { base } => {
                    return Ok(Step::Refused(contained(&t.name, &base)))
                }
                LandCheck::Refused { why } => return Ok(Step::Refused(why)),
            };
            if plan.base != item.base {
                return Ok(Step::Refused(format!(
                    "{}'s base is {} now, not {}: ask to land it again",
                    t.name, plan.base, item.base
                )));
            }
            // Under one lock: no turn starts there between the check and the end of the landing.
            let mut _moving = None;
            if let Some(dir) = &plan.checkout {
                let mut core = hub.core();
                let working = core.working_in(&t.box_name, dir, &t.id);
                if working.is_none() {
                    let at = (t.box_name.clone(), dir.clone());
                    core.land.moving.push(at.clone());
                    drop(core);
                    _moving = Some(Moving {
                        hub: Arc::clone(hub),
                        at,
                    });
                }
                if let Some(other) = working {
                    return Ok(Step::Refused(format!(
                        "{other} is working in {}, where {} is checked out: ask to land {} \
                         again when it is done",
                        dir.display(),
                        plan.base,
                        t.name
                    )));
                }
            }
            let apply = LandApply {
                request: t.request.clone(),
                tip: item.tip.clone(),
                base_tip: left.get(&key).unwrap_or(&item.base_tip).clone(),
                card: attn_id.to_string(),
            };
            let done = match held.during(git.land_apply(apply)).await {
                Ok(LandOutcome::Landed { done }) => done,
                Ok(LandOutcome::Refused { why }) => return Ok(Step::Refused(why)),
                // It may have landed all the same: the reflog tells.
                Err(e) => match git.land_find(find_of(item, &t.request.repo, attn_id)).await {
                    Ok(LandFound::Landed { done }) => done,
                    _ => return Err(failed(e)),
                },
            };
            (key, done)
        };
        left.insert(key, done.commit.clone());
        let threads = {
            let mut core = hub.core();
            core.record_landed(hub, attn_id, item, &done, caller.source())
                .map_err(Trouble)?;
            core.on_base(hub, item, &done.base)
        };
        for id in threads {
            snapshot_soon(hub, &id);
        }
        Ok(Step::Landed(done))
    }

    /// Settles the open land cards with threads on box `box_name` (when the hub starts, for its
    /// own box, and when a box reconnects), once every box of the card is connected: see the
    /// module docs, "A crash".
    pub(super) async fn reconcile_land_cards(&self, box_name: &str) {
        let hub = &self.inner;
        let mut cards: Vec<(String, LandCard)> = {
            let core = hub.core();
            core.land
                .cards
                .iter()
                .filter(|(id, c)| {
                    core.attention.get(id).is_some()
                        && c.threads.iter().any(|i| {
                            core.registry
                                .get(&i.thread)
                                .is_some_and(|v| v.box_name == box_name)
                        })
                })
                .map(|(id, c)| (id.clone(), c.clone()))
                .collect()
        };
        cards.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, card) in cards {
            if let Err(e) = self.reconcile_land_card(&id, &card).await {
                tracing::warn!(card = %id, error = %e.message, "could not check an open land card");
            }
        }
    }

    async fn reconcile_land_card(&self, attn_id: &str, card: &LandCard) -> Result<(), RpcError> {
        let hub = &self.inner;
        let (targets, _running, _ops) = {
            let mut core = hub.core();
            if core.shutting_down || core.land.running.contains(attn_id) {
                return Ok(());
            }
            let mut targets = Vec::new();
            let mut ops = Vec::new();
            for i in &card.threads {
                // (One in the trash has its box and repository still.)
                let view = core
                    .registry
                    .get(&i.thread)
                    .or_else(|| core.registry.deleted_view(&i.thread));
                let at = match view.and_then(|v| Some((v, v.repo.as_ref()?))) {
                    Some((v, repo)) => {
                        if core.require_box(v).is_err() {
                            return Ok(());
                        }
                        if hub
                            .remote(&v.box_name)
                            .and_then(|r| r.info())
                            .is_some_and(|i| i.land.is_none_or(|v| v < LAND_VERSION))
                        {
                            return Ok(());
                        }
                        ops.extend(core.reserve_box(hub, &v.box_name)?);
                        Some((v.box_name.clone(), PathBuf::from(repo)))
                    }
                    None => None,
                };
                targets.push(at);
            }
            core.land.running.insert(attn_id.to_string());
            let running = Running {
                hub: Arc::clone(hub),
                card: attn_id.to_string(),
            };
            (targets, running, ops)
        };
        let mut found = Vec::new();
        for (i, at) in card.threads.iter().zip(&targets) {
            let git = at
                .as_ref()
                .and_then(|(b, repo)| Some((hub.host(b)?.git(), repo)));
            found.push(match git {
                Some((git, repo)) => git
                    .land_find(find_of(i, repo, attn_id))
                    .await
                    .map_err(|e| git_trouble(&i.name, &e))?,
                None => LandFound::Absent,
            });
        }
        let any = found.iter().any(|f| matches!(f, LandFound::Landed { .. }));
        let all_in = found.iter().all(|f| *f == LandFound::Contained);
        if !any && !all_in {
            return Ok(());
        }
        let mut result = LandResult::default();
        let mut landed = Vec::new();
        for (i, f) in card.threads.iter().zip(found) {
            let step = match f {
                LandFound::Landed { done } => {
                    landed.push((i, done.clone()));
                    Step::Landed(done)
                }
                LandFound::Contained => Step::Refused(contained(&i.name, &i.base)),
                LandFound::Absent => Step::Refused(format!(
                    "twr stopped before {} landed: ask to land it again",
                    i.name
                )),
            };
            note(&mut result, i, step);
        }
        tracing::info!(card = %attn_id, landed = result.landed.len(), "settling a land card left open");
        let answer = if any { LAND } else { CANCEL };
        let mut threads = Vec::new();
        {
            let mut core = hub.core();
            if core.attention.get(attn_id).is_none() {
                return Ok(());
            }
            for (i, l) in &landed {
                core.record_landed(hub, attn_id, i, l, Source::Hub)?;
                threads.extend(core.on_base(hub, i, &l.base));
            }
            core.close_land_card(hub, attn_id, Source::Hub, answer, Some(&result))?;
        }
        for id in threads {
            snapshot_soon(hub, &id);
        }
        Ok(())
    }
}

/// What to look for of `item`'s landing by card `attn_id`.
fn find_of(item: &LandItem, repo: &Path, attn_id: &str) -> LandFind {
    LandFind {
        repo: repo.to_path_buf(),
        branch: item.branch.clone(),
        base: item.base.clone(),
        tip: item.tip.clone(),
        base_tip: item.base_tip.clone(),
        card: attn_id.to_string(),
    }
}

/// `name`'s branch is in `base` already.
fn contained(name: &str, base: &str) -> String {
    format!("{base} has every commit of {name} already: there is nothing to land")
}

/// A change that removes something of `name`'s repository takes long.
fn repository_busy(name: &str) -> String {
    format!(
        "a deletion or another change is at work in {name}'s repository: ask to land it again \
         when that is done"
    )
}

/// The error of a git request about thread `name` that answered nothing.
fn git_trouble(name: &str, e: &anyhow::Error) -> RpcError {
    let away = e
        .downcast_ref::<twr_core::runner::CmdError>()
        .is_some_and(|c| c.code == codes::BOX_OFFLINE);
    rpc(
        match away {
            true => codes::BOX_OFFLINE,
            false => codes::INTERNAL,
        },
        format!("landing {name} could not be finished: {e:#}"),
    )
}

/// Why nothing was put to the user: `why` a sentence per thread that can't land, and the names
/// of `ready`, which can.
fn refusals(why: &[(String, String)], ready: &[LandItem]) -> String {
    let mut out = match why {
        [(_, one)] => one.clone(),
        _ => why
            .iter()
            .map(|(_, w)| w.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    };
    if !ready.is_empty() {
        let names: Vec<&str> = ready.iter().map(|i| i.name.as_str()).collect();
        out.push_str(&format!(
            "\nNo card was raised. Without {}, {} can land.",
            why.iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            names.join(", ")
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::{HubOptions, NewThread};
    use twr_adapters::fake::FakeAdapter;
    use twr_core::adapter::Adapter;
    use twr_core::config::Config;
    use twr_core::testkit::git::init_repo;

    /// While a landing moves a checkout, a thread working in it starts no turn; what it was
    /// sent goes on right after.
    #[tokio::test]
    async fn a_thread_in_the_checkout_waits_for_the_landing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let repo = root.join("shop");
        std::fs::create_dir(&repo).unwrap();
        init_repo(&repo);
        let config = Config {
            default_runtime: "fake".into(),
            ..Default::default()
        };
        let mut o = HubOptions::new(root.join("data/twr.db"), config);
        o.adapters = Arc::new(|name: &str| -> Option<Arc<dyn Adapter>> {
            (name == "fake").then(|| Arc::new(FakeAdapter::new()) as Arc<dyn Adapter>)
        });
        let hub = Hub::open(o).await.unwrap();
        let t = hub
            .new_thread(
                NewThread {
                    project: repo.to_string_lossy().into_owned(),
                    runtime: Some("fake".into()),
                    name: Some("here".into()),
                    no_worktree: true,
                    ..Default::default()
                },
                "test",
            )
            .await
            .unwrap();
        let id = t["id"].as_str().unwrap();
        let at = (LOCAL_BOX.to_string(), repo.clone());
        hub.inner.core().land.moving.push(at.clone());
        let moving = Moving {
            hub: Arc::clone(&hub.inner),
            at,
        };
        hub.send_by(id, "hello", &Caller::user("test")).unwrap();
        let view = hub.thread_view(id).unwrap();
        assert_eq!((view.current_turn, view.turns), (None, 0));
        assert_eq!(hub.get_thread(id).unwrap()["pending"], 1);
        drop(moving);
        assert_eq!(hub.get_thread(id).unwrap()["pending"], 0);
        assert_eq!(hub.thread_view(id).unwrap().turns, 1);
        assert!(hub.inner.core().land.moving.is_empty());
        hub.shutdown().await;
    }
}

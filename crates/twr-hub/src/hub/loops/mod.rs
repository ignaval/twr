//! Loops in the hub (docs/design/loops.md, "Milestone 1: implementation notes" and "Milestone 2:
//! implementation notes"): who may start a review or an implementation loop, on which
//! settings, and the socket methods around it. The loop itself
//! is the pure state machine of `twr_core::loops`; this module records the facts that start
//! and control it, and [`driver`] carries out what the machine asks for (prompts to the
//! thread, review runs, the stuck item, the report) and steps what happens back into it.
//!
//! - [`driver`]: the driver, which turn answers a step, review runs, restart.
//! - [`place`]: the thread's box, through which every git read, the loop folder's copy and
//!   every review run go (the hub's own, or a remote box's runner, milestone 4).
//! - `review`, `acp_review`, `git` (`twr_runner::loops`, shared with every runner): one review
//!   run (the reviewer's CLI, read-only, or an ACP preset's agent), scopes and round diffs.
//! - [`prompts`]: the templates and the texts sent.
//! - [`report`]: a loop as its log tells it, and `report.md`.
//!
//! **The loop folder** is `<data>/loops/<id>/`, private: `findings.schema.json`, `ledger.md`,
//! a review loop's `goal.md`, an implementation loop's `task.md` (with a task text), `plan.md`
//! (and `plan-1.md` once the plan check revised it), `baseline-<slug>.patch` and
//! `baseline-<slug>.paths.json` (the digests of the paths the worktree had changed), per round
//! `diff-<slug>-<round>.patch`, `round-<round>.prompt.md`, `round-<round>.log` (the reviewer's
//! output, for people) and `round-<round>.answer.json` (its answer), and at the end
//! `report.md`.
//!
//! **An implementation loop's baseline** is read with what the request reads before it starts
//! or raises its card (`git::baseline`): `HEAD` (the base of its round diffs), the patch of
//! what the worktree held and its paths' digests. Its two files are kept in
//! `<data>/loops/baselines/<digest>.*` until the loop starts, which copies them into its folder;
//! a card's baseline is the one read when its revision was raised, read again by
//! `loop.setup.update`. `loop.started` records the patch's digest (`baseline_digests`) and, in
//! `ext.twr.loop_start` ([`LOOP_START_KEY`]), per repository `HEAD` when it began (`heads`)
//! and the baseline in a line (`baseline`). A review loop records the same `heads`, and its
//! `match` decision (`commit_fixes`: the scope has commits of the thread's own and the
//! worktree was clean, `ReviewCommit::commits_fixes`).
//!
//! **The stuck item** (`Action::Stuck`) is an `attention.raised` with reason `error` on the
//! loop's thread, source `hub`, marked `ext.twr.loop_stuck = {loop, why}`, with the options
//! `resume` and `stop`. Its reason is `error`, not `question`, for the setup card's reasons
//! (below): a blocking hub item would hold the thread's other work and be dropped when its
//! runtime crashes or the hub's shutdown stops it; and a stuck loop is a step that failed. Only
//! the user answers it, with the setup card's guards: the orchestrator gets `relay_forbidden`
//! and may not annotate it, a thread's agent reaches neither `attention.respond` nor
//! `attention.dismiss`, a paired device needs `operate`. `resume` and `stop` step
//! `loop.control` in the batch of the item's resolution; a dismissal closes it and leaves the
//! loop paused. The hub closes it when the loop resumes, stops or ends.
//!
//! **Saved settings** (`loop.settings_saved` / `loop.settings_reset` on the `hub` thread,
//! source the user) are folded into [`LoopsState::saved`]: the workspace's set and each
//! project's own. Only a user saves them: an answer to a setup card, or `loop.settings.set`.
//! `[loops]` in the config file only sets what the first card shows; it never counts as saved
//! settings. Settings are checked against what the hub found of the thread's box's agent CLIs
//! (its own, `hub::box_agents`, or a remote box's runner's report; outside a thread, its own:
//! installed, signed in; a CLI that cannot say whether it is signed in,
//! Grok Build, counts as signed in once found) and the models and efforts twr's pickers know
//! (`twr_adapters::models`, `efforts`).
//!
//! **The rule** (`loop.request`): the thread must be a worker (on the hub's own box, or on a
//! remote box that is connected and whose runner runs loops: [`place`]), not stopped, parked or being deleted, with a git repository to diff, in a mode that can edit
//! (`twr_adapters::mode_level_for`: not `Restricted`, and a mode twr can classify; the hub
//! never widens a mode), running no loop; `kind: "implement"` is `unsupported` in this
//! version. The hub then starts at once on saved settings only when `setup` is not set, the
//! thread's project has saved settings (its own, else the workspace's), they still hold, a
//! named implementer is on the thread's runtime, and every override is one the caller may
//! apply: the user's own, all of them; the orchestrator's (milestone 3), only those that
//! change nothing of the saved settings, and none while the thread has a setup card open.
//! Overrides apply to that run only (`loop.started.overrides`); before the first save they
//! prefill the card instead. Anything else raises the setup card (`needs_setup`), replacing a
//! card the thread already has (same attention id, a new revision); the orchestrator's
//! request leaves an open card as it is (`existing`). `loop.started.requested_by` and the
//! card's say who asked.
//!
//! **The setup card** is an `attention.raised` on the loop's thread, source `hub`, marked
//! `ext.twr.loop_setup` ([`LoopSetup`]), with the options [`START`] and [`CANCEL`]. Its reason
//! is `review`, not `question`: a hub-raised question on a worker blocks it (status
//! `waiting`, no stall or wake, no background timeout), and the reducer drops a thread's
//! blocking items when its runtime crashes or the hub's shutdown stops it, which would lose
//! the card across a restart. A non-blocking item stays until the hub resolves it, the thread
//! keeps working (a turn in flight, queued prompts) while it is open, and clients order it
//! with the questions by its marker (`AttentionItem::loop_setup`,
//! `twr_core::reduce::compare_attention`); notifications count it as a question. The hub
//! resolves it (`by: thread_stopped`) in the batch that stops, parks or deletes its thread
//! ([`Core::loop_closing`]), and [`LoopsState::cards`] is folded from the log like the
//! attention stack, so both survive a restart and a checkpoint in step.
//!
//! Only the user answers it: the orchestrator gets `relay_forbidden` (and may not annotate
//! it), a thread's agent reaches neither `attention.respond` nor `attention.dismiss`
//! (`AGENT_METHODS`), and a paired device needs `operate`. [`START`] checks the revision the
//! client showed (`attention.respond`'s own check), then the settings against what is
//! installed and the thread's eligibility now, and writes in one batch the card's
//! `attention.resolved`, `loop.settings_saved` (for `save_for`), a `thread.model_changed`
//! when a named implementer on the thread's runtime runs another model (the user's, as
//! `thread.set_model` records it), `loop.started` (models by value, `settings_from:
//! setup_item`) and the records [`LoopState::start`] returns; on any failure nothing is
//! written and the card stays. [`CANCEL`] resolves it and writes nothing else, and so does
//! `attention.dismiss`: a card is never dismissed into a start. `loop.setup.update` (the
//! user's `change…`) raises the card again with the new values under the same id, for the
//! revision the client showed.

mod audit;
mod driver;
mod place;
mod prompts;
mod report;

use twr_runner::loops::{acp_review, git, review};

pub(super) use driver::{reap_reviews, watch, LoopRuns};
pub(super) use report::{kind_words, outcome_words, transition_words, with_open_risks, PASS_WORDS};

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use twr_core::adapter::Answer;
use twr_core::event::*;
use twr_core::loops::config::{
    check_profile_name, ModelChoice, ReviewerChoice, WorkersChoice, REVIEWER_RUNTIMES,
};
use twr_core::loops::settings::{
    presets, propose, propose_run, validate, validate_run, Availability, LoopSettings, Overrides,
    ProblemKind, RuntimeAvailability, SaveFor, SavedBy, SavedFrom, Scope, SettingsOf,
    SettingsSource, ThreadModel,
};
use twr_core::loops::{
    line, ControlAction, ControlBy, Input, LoopKind, LoopState, StartError, StepError,
};
use twr_core::proto::{codes, RpcError};
use twr_core::reduce::{AttentionItem, ThreadView};
use twr_core::runner::AgentLogin;

use super::model::ModelRequest;
use super::{
    append_err, internal, rpc, twr_ext, twr_ext_map, Batch, Caller, Core, Hub, Inner, Response,
    LOCAL_BOX,
};

/// The setup card's option that starts the loop and saves the settings it shows.
pub const START: &str = twr_core::event::LOOP_SETUP_START;

/// The setup card's option that starts nothing and saves nothing.
pub const CANCEL: &str = twr_core::event::LOOP_SETUP_CANCEL;

/// A setup card's option, on a card that holds a task: send it as an ordinary prompt.
pub const RUN_WITHOUT: &str = twr_core::event::LOOP_SETUP_RUN_WITHOUT;

/// `ext.twr` key of what a loop starts from that the hub keeps beside a setup card's
/// `loop_setup`, and in `loop.started` ([`StartFacts`]).
pub(super) const LOOP_START_KEY: &str = "loop_start";

/// What the hub folds of loops beyond each thread's own state (`ThreadView::loop`): the saved
/// settings and the open setup cards. Part of the hub's checkpoints.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct LoopsState {
    /// The saved settings.
    pub(super) saved: twr_core::loops::settings::SavedSettings,
    /// The open setup cards, by attention id.
    pub(super) cards: BTreeMap<String, SetupCard>,
    /// Per thread, the latest turn a loop's prompt started (`hub::loops::driver`).
    pub(super) asks: BTreeMap<String, Ask>,
    /// Per thread, the latest turn its loop took (an answer, or a failure): the turn stamped
    /// on that step's `loop.*` events.
    pub(super) consumed: BTreeMap<String, u64>,
    /// The open stuck items, by attention id: their thread.
    pub(super) stuck: BTreeMap<String, String>,
}

/// A turn a loop's prompt started: its loop, the step its marker names, and the turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Ask {
    /// The loop.
    pub(super) loop_id: String,
    /// The step (`scope`, `triage m3`, `sweep`, `report`).
    pub(super) step: String,
    /// The turn.
    pub(super) turn: u64,
}

/// An open setup card: its thread and what it shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct SetupCard {
    /// The loop's thread.
    pub(super) thread: String,
    /// The card's payload, as last raised.
    pub(super) setup: LoopSetup,
    /// What git said when it was raised, beyond the card's payload.
    #[serde(default)]
    pub(super) start: StartFacts,
}

/// What a loop starts from that git said, beyond its bases and digests: per repository
/// slug, `HEAD` (`heads`) and an implementation loop's baseline in a line (`baseline`);
/// whether the scope had commits of the thread's own and the worktree was clean (a review
/// loop's `match`). Kept in a card's `ext.twr.loop_start` and in `loop.started`'s.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct StartFacts {
    /// `HEAD` per repository slug.
    pub(super) heads: BTreeMap<String, String>,
    /// An implementation loop's baseline per repository slug.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) baseline: BTreeMap<String, BaselineNote>,
    /// The scope has commits of the thread's own.
    pub(super) own_commits: bool,
    /// The worktree had no uncommitted change.
    pub(super) clean: bool,
    /// Where the loop's thread and reviewer read its folder, on a remote box: the box's copy
    /// (`<runner data>/loops/<id>`, `place`), named in every prompt. Absent on the hub's own
    /// box, whose folder is the record.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) box_folder: Option<String>,
}

/// An implementation loop's baseline of one repository, in a line.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct BaselineNote {
    /// How many paths the worktree had changed.
    pub(super) changed: u64,
    /// `clean`, or `3 paths already changed: …`.
    pub(super) summary: String,
}

// ---------------------------------------------------------------------------------------------
// Parameters
// ---------------------------------------------------------------------------------------------

/// `loop.request`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoopRequest {
    /// The thread (a name, alias or id).
    pub thread: String,
    /// `review` or `implement`.
    pub kind: String,
    /// An implementation loop's task (none: what the conversation already settled); refused
    /// for a review loop.
    pub task: Option<String>,
    /// Raise the setup card even when saved settings hold.
    pub setup: bool,
    /// A review loop's `branch`, `uncommitted`, `since <ref>`, `last <n>`; default: `branch`
    /// when the thread has commits beyond its base, else `uncommitted`. Refused for an
    /// implementation loop.
    pub scope: Option<String>,
    /// A single pass of a review loop: one review run, its triage, the report
    /// ([`LoopStarted::once`]). Refused for an implementation loop.
    pub once: bool,
    /// What this run changes, as the user typed it.
    pub overrides: Overrides,
}

/// `thread.new`'s `loop`: run the new thread as an implementation loop whose task is its first
/// prompt.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct NewThreadLoop {
    /// `implement` (a new thread has nothing to review yet).
    pub kind: String,
    /// The task: the thread's first prompt. Required.
    pub task: String,
    /// Raise the setup card even when saved settings hold.
    pub setup: bool,
    /// What this run changes, as the user typed it.
    pub overrides: Overrides,
}

/// `loop.setup.update`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SetupUpdate {
    /// The setup card.
    pub attn_id: String,
    /// The revision the client edited.
    pub revision: u64,
    /// The settings, whole.
    pub settings: Option<LoopSettings>,
    /// Where an answer saves them.
    pub save_for: Option<SaveFor>,
    /// The scope.
    pub scope: Option<String>,
}

/// `loop.setup.get`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SetupGet {
    /// The setup card.
    pub attn_id: String,
}

/// `loop.settings.get` and `loop.settings.reset`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SettingsFor {
    /// A project; none: the workspace's.
    pub project: Option<String>,
    /// `loop.settings.get` only: a thread, whose project (unless `project` names one) and box
    /// the settings are checked for: a thread on a remote box is checked against what is
    /// installed on that box.
    pub thread: Option<String>,
}

/// `loop.settings.set`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SettingsSet {
    /// A project; none: the workspace's.
    pub project: Option<String>,
    /// The settings, whole.
    pub settings: LoopSettings,
    /// The box whose agent CLIs the settings are checked against (`local`, or a remote box
    /// the hub has). None: the project's `box` when it has one, else the hub's own machine.
    /// A loop checks its thread's box anyway; this only decides what is refused here.
    #[serde(rename = "box")]
    pub box_name: Option<String>,
}

/// `loop.get`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoopGet {
    /// The thread: its running loop, else its last.
    pub thread: Option<String>,
    /// A loop by id.
    pub id: Option<String>,
}

/// `loop.control`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoopControlParams {
    /// The thread.
    pub thread: String,
    /// `pause`, `resume`, `stop` or `skip_to_verify`.
    pub action: ControlAction,
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// `relay_forbidden` for the orchestrator, which may ask for a loop, read it and stop it, and
/// nothing else (milestone 3).
fn users_only(caller: &Caller, what: &str) -> Result<(), RpcError> {
    if caller.is_orchestrator() {
        return Err(rpc(
            codes::RELAY_FORBIDDEN,
            format!(
                "only the user may {what}: the orchestrator can ask for a loop, read it and stop \
                 it, nothing more"
            ),
        ));
    }
    Ok(())
}

/// Who `caller` is, as a loop records who asked for it.
fn requester(caller: &Caller) -> ControlBy {
    if caller.is_orchestrator() {
        ControlBy::Orchestrator
    } else {
        ControlBy::User
    }
}

/// The loop kind `kind` names: `review` (the default) or `implement`.
fn parse_kind(kind: &str) -> Result<LoopKind, RpcError> {
    match kind.trim() {
        "review" | "" => Ok(LoopKind::Review),
        "implement" => Ok(LoopKind::Implement),
        other => Err(rpc(
            codes::BAD_REQUEST,
            format!("{other:?} is no kind of loop (review, implement)"),
        )),
    }
}

/// The scope `scope` names, if any.
fn parse_scope(scope: Option<&str>) -> Result<Option<Scope>, RpcError> {
    scope
        .map(|s| s.parse::<Scope>().map_err(|e| rpc(codes::BAD_REQUEST, e)))
        .transpose()
}

/// Whether `s` is well formed: the strings a card or the editor sends parse as their
/// `[loops]` spelling would.
fn check_shape(s: &LoopSettings) -> Result<(), RpcError> {
    let bad = |e: String| rpc(codes::BAD_REQUEST, e);
    check_profile_name(&s.profile).map_err(|e| bad(format!("profile: {e}")))?;
    if let Some(m) = &s.implementer {
        ModelChoice::parse(&m.to_string()).map_err(|e| bad(format!("implementer: {e}")))?;
    }
    WorkersChoice::parse(&s.workers.to_string()).map_err(|e| bad(format!("workers: {e}")))?;
    ReviewerChoice::parse(&s.reviewer.to_string()).map_err(|e| bad(format!("reviewer: {e}")))?;
    Ok(())
}

/// The names of `runtime`'s accounts that are not removed, as the hub lists them for threads
/// (`account.list`), the native one's first; none for a runtime that takes no accounts.
fn account_names(accounts: &twr_core::account::AccountsView, runtime: &str) -> Vec<String> {
    if !twr_core::account::takes_accounts(runtime) {
        return Vec::new();
    }
    accounts
        .accounts(runtime)
        .into_iter()
        .map(|a| a.name)
        .collect()
}

/// What the hub found of its own box's agent CLIs, as loop settings are checked against it,
/// with `view` the thread a loop would run in. Each runtime's `accounts` are all its accounts
/// that are not removed, the native one included, so that an account a setting names and the
/// runtime does not have is a problem of the card and of `loop.settings.set`, not only of the
/// round that would run on it. A hub that does not probe its agent CLIs
/// (`TWR_AGENT_PROBE=off`) does not know: every runtime counts as installed and logged in
/// (`probed: false`), so no setting is refused or replaced for a runtime it never looked
/// for; a run whose CLI is truly missing fails, as any failed run does. Nor does a hub whose
/// first probe has not ended yet: the async methods wait for it ([`Hub::loop_agents`]), but an
/// answer to a setup card just after a start can't, and must not read every runtime as
/// missing.
fn availability(
    hub: &Inner,
    accounts: &twr_core::account::AccountsView,
    view: Option<&ThreadView>,
) -> Availability {
    let box_name = view.map_or(LOCAL_BOX, |v| v.box_name.as_str());
    availability_on(hub, accounts, view, box_name)
}

/// [`availability`] on box `box_name` (the thread's, or where a new thread will run). On a
/// remote box, what that box's runner last reported of its agent CLIs (`Op::Agents`, its
/// inventory): installed and logged in there, whatever the hub's machine has. A box that
/// reported none (it probes none, or not yet) counts each runtime as installed and logged
/// in, as a hub that does not probe does. A thread on a remote box runs on the box's own
/// login (named accounts are not supported there, docs/accounts.md), so its reviewer can name
/// no account but the native one. An ACP preset's program can't be looked for on the box: it
/// counts as found, and a run whose agent is missing fails as any failed run.
fn availability_on(
    hub: &Inner,
    accounts: &twr_core::account::AccountsView,
    view: Option<&ThreadView>,
    box_name: &str,
) -> Availability {
    let remote = box_name != LOCAL_BOX;
    let (probed, agents) = if remote {
        let agents = hub.remote(box_name).map(|r| r.agents()).unwrap_or_default();
        (!agents.is_empty(), agents)
    } else {
        (
            hub.local_agents.probes() && hub.local_agents.probed_at().is_some(),
            hub.local_agents.known(),
        )
    };
    let mut runtimes: Vec<RuntimeAvailability> = REVIEWER_RUNTIMES
        .iter()
        .map(|rt| {
            let a = agents.iter().find(|a| a.runtime == *rt);
            let found = !probed || a.is_some_and(|a| a.found);
            RuntimeAvailability {
                runtime: rt.to_string(),
                found,
                probed,
                // A CLI with no status command (Grok Build) cannot say: found, it counts as
                // signed in.
                login: found && (!probed || a.is_some_and(|a| a.login != AgentLogin::LoggedOut)),
                models: twr_adapters::models(rt)
                    .iter()
                    .map(|m| m.id.to_string())
                    .collect(),
                efforts: twr_adapters::efforts(rt)
                    .unwrap_or(&[])
                    .iter()
                    .map(|e| e.to_string())
                    .collect(),
                accounts: if remote {
                    account_names(accounts, rt).into_iter().take(1).collect()
                } else {
                    account_names(accounts, rt)
                },
                subagents: *rt == twr_adapters::claude_code::NAME,
                review_warning: a
                    .and_then(|a| a.sandbox.as_ref())
                    .filter(|_| *rt == twr_adapters::codex::NAME)
                    .and_then(|c| sandbox_warning(c.state, remote.then_some(box_name))),
                ..Default::default()
            }
        })
        .collect();
    runtimes.extend(hub.config.runtimes.iter().map(|(name, preset)| {
        let mut a = acp_availability(name, preset);
        if remote {
            a.found = true;
            a.login = true;
        }
        a
    }));
    Availability {
        runtimes,
        thread: view.map(|v| ThreadModel {
            runtime: v.runtime.clone(),
            model: v.model.clone(),
            effort: v.effort.clone(),
        }),
        box_name: remote.then(|| box_name.to_string()),
    }
}

/// The setup card's warning for a Codex reviewer whose read-only sandbox can't start where the
/// loop runs (`state`, from the agent probe of `box_name`, else of the hub's own machine);
/// `None` when it starts or that is not known.
fn sandbox_warning(
    state: twr_core::runner::SandboxState,
    box_name: Option<&str>,
) -> Option<String> {
    use twr_core::runner::SandboxState;
    if !state.blocks_review() {
        return None;
    }
    let why = match state {
        SandboxState::NoBwrap => "Codex finds no bwrap",
        SandboxState::Apparmor => "AppArmor refuses Codex's bwrap",
        SandboxState::NoNamespaces => "no bwrap can make a namespace (a rootless container?)",
        _ => "bwrap fails",
    };
    let (on, doctor) = match box_name {
        Some(b) => (
            format!("on box {b}"),
            format!("`twr box doctor {b}` says what to do"),
        ),
        None => (
            "on this machine".to_string(),
            "`codex sandbox -- true` shows why".to_string(),
        ),
    };
    Some(format!(
        "codex's read-only sandbox can't start {on} ({why}): its review runs there would read no \
         file and fail; pick another reviewer, or fix the sandbox ({doctor})"
    ))
}

/// What a `[runtimes.<name>]` preset is as a reviewer (docs/design/loops.md, "ACP
/// reviewers"): its agent, or why it can't review. It can when its `review` table names a mode
/// that is not one twr knows to let the agent act (`default`, `acceptEdits`, `auto`, a bypass
/// mode): a known read-only mode, or the agent's own id, which the run then holds the session
/// to exactly.
fn acp_review_of(
    name: &str,
    preset: &twr_core::config::RuntimePreset,
) -> Result<acp_review::AcpReviewer, String> {
    use twr_adapters::acp::translate::{mode_level, ModeLevel};
    let Some(review) = &preset.review else {
        return Err(format!("acp preset {name} names no read-only mode"));
    };
    let mode = review.mode.trim();
    if mode_level(mode).is_some_and(|l| l != ModeLevel::Restricted) {
        return Err(format!(
            "acp preset {name}'s review mode {mode:?} is not read-only: twr knows it as a mode \
             that lets the agent act"
        ));
    }
    let argv = acp_argv(name, preset)?;
    Ok(acp_review::AcpReviewer {
        preset: name.to_string(),
        argv,
        mode: mode.to_string(),
        efforts: !review.efforts.is_empty(),
    })
}

/// A preset's agent argv, split as a thread on it would be.
fn acp_argv(name: &str, preset: &twr_core::config::RuntimePreset) -> Result<Vec<String>, String> {
    if preset.acp.len() > twr_adapters::acp::COMMAND_MAX {
        return Err(format!("acp preset {name}'s command is too long"));
    }
    let argv = twr_adapters::pty::split_command_line(&preset.acp)
        .map_err(|e| format!("acp preset {name}'s command does not parse: {e}"))?;
    match argv.first() {
        Some(p) if !p.is_empty() => Ok(argv),
        _ => Err(format!("acp preset {name} names no program")),
    }
}

/// What the hub finds of `[runtimes.<name>]` preset `name` as a reviewer: whether its program
/// is on the hub's `PATH` (whether the agent is signed in can't be told: found, it counts as
/// signed in), the models and efforts its `review` table lists, and its read-only mode or why
/// it can't review.
fn acp_availability(name: &str, preset: &twr_core::config::RuntimePreset) -> RuntimeAvailability {
    let review = acp_review_of(name, preset);
    let found = acp_argv(name, preset).is_ok_and(|argv| acp_review::installed(&argv[0]));
    let listed = preset.review.clone().unwrap_or_default();
    RuntimeAvailability {
        runtime: name.to_string(),
        found,
        login: found,
        probed: true,
        models: listed.models,
        efforts: listed.efforts,
        acp: true,
        review_mode: review.as_ref().ok().map(|a| a.mode.clone()),
        cannot_review: review.err(),
        ..Default::default()
    }
}

impl Inner {
    /// The ACP agent reviewer runtime `runtime` names, read from the config when a round runs:
    /// `None` for a built-in reviewer; `Err` when it is no preset that can review.
    pub(in crate::hub) fn acp_reviewer(
        &self,
        runtime: &str,
    ) -> Option<Result<acp_review::AcpReviewer, String>> {
        if REVIEWER_RUNTIMES.contains(&runtime) {
            return None;
        }
        Some(match self.config.runtimes.get(runtime) {
            Some(preset) => acp_review_of(runtime, preset),
            None => Err(format!(
                "{runtime} can't review: it is no built-in reviewer and no [runtimes] preset"
            )),
        })
    }
}

/// Why thread `name` on `runtime` in `mode` can't run a loop, if it can't: a mode that
/// can't edit (`plan`, `read-only`), or one twr can't classify. The hub never widens a mode
/// for a loop.
pub(super) fn mode_refusal(name: &str, runtime: &str, mode: &str) -> Option<RpcError> {
    use twr_adapters::acp::translate::ModeLevel;
    let mode = mode.trim();
    let why = match twr_adapters::mode_level_for(runtime, mode) {
        Some(ModeLevel::Restricted) => Some(format!("{name} is in {mode} mode, which can't edit")),
        Some(_) => None,
        None if mode.is_empty() => Some(format!("{name}'s mode is its agent's own default")),
        None => Some(format!(
            "{name}'s mode {mode:?} is its agent's own, and twr does not know what it allows"
        )),
    }?;
    Some(rpc(
        codes::CONFLICT,
        format!(
            "{why}: a loop has to edit; change the mode first (`twr mode {name} <mode>`): the \
             hub never widens it for a loop"
        ),
    ))
}

/// The problems `problems` as one message.
fn problem_words(problems: &[twr_core::loops::settings::Problem]) -> String {
    problems
        .iter()
        .map(|p| p.message.clone())
        .collect::<Vec<_>>()
        .join("; ")
}

/// `runtime · model · effort`.
fn model_words(runtime: &str, model: Option<&str>, effort: Option<&str>) -> String {
    let mut parts = vec![runtime.to_string()];
    parts.push(model.unwrap_or("its default model").to_string());
    if let Some(e) = effort {
        parts.push(e.to_string());
    }
    parts.join(" · ")
}

/// The card's summary: one line a generic client shows, then its rows (profile, scope,
/// implementer, workers, reviewer, this run's overrides, where it saves, warnings and what
/// has to change first).
fn card_text(name: &str, setup: &LoopSetup, view: &ThreadView) -> String {
    let kind = match setup.kind {
        LoopKind::Review => "review loop",
        LoopKind::Implement => "implementation loop",
    };
    let why = match setup.why {
        SetupWhy::FirstRun => "first run: choose its models".to_string(),
        SetupWhy::Asked => "check its settings".to_string(),
        SetupWhy::NoLongerHolds => "a saved setting no longer holds".to_string(),
        SetupWhy::OtherRuntime => {
            format!("{name} runs on another runtime than the saved implementer")
        }
        SetupWhy::Overrides => "the request carries settings you did not type".to_string(),
    };
    let s = &setup.settings;
    let asked = match setup.requested_by {
        ControlBy::Orchestrator => "; the orchestrator asked for this loop",
        _ => "",
    };
    let mut rows = vec![format!(
        "{name}: {kind} setup ({why}{asked}). Start and save these settings?"
    )];
    rows.push(format!(
        "Profile      {}",
        setup
            .profile
            .as_ref()
            .map_or_else(|| s.profile.clone(), |p| p.summary())
    ));
    if setup.once {
        rows.push(format!(
            "Run          single pass: one review{}, its triage, the report",
            setup
                .profile
                .as_ref()
                .and_then(|p| p.pass_tier())
                .map(|t| format!(" at {}", t.effort))
                .unwrap_or_default()
        ));
    }
    if let Some(scope) = &setup.scope {
        rows.push(format!(
            "Scope        {}",
            setup
                .scope_summary
                .clone()
                .unwrap_or_else(|| scope.to_string())
        ));
    }
    if setup.kind == LoopKind::Implement {
        let task = task_rows(setup.task.as_deref());
        for (i, line) in task.iter().enumerate() {
            rows.push(format!(
                "{}{line}",
                if i == 0 {
                    "Task         "
                } else {
                    "             "
                }
            ));
        }
        if let Some(b) = &setup.scope_summary {
            rows.push(format!("Baseline     {b}"));
        }
    }
    rows.push(format!(
        "Implementer  {}",
        match &s.implementer {
            Some(m) => model_words(&m.runtime, Some(&m.model), m.effort.as_deref()),
            None => format!(
                "{} (the thread's own)",
                model_words(&view.runtime, view.model.as_deref(), view.effort.as_deref())
            ),
        }
    ));
    // Only where the implementer's runtime runs subagents (`settings::workers_apply`).
    if !setup.no_workers {
        let workers = match &s.workers.effort {
            Some(e) => format!("{} · {e}", s.workers.model),
            None => s.workers.model.clone(),
        };
        rows.push(format!("Workers      {workers}"));
    }
    let mut efforts: Vec<String> = Vec::new();
    if let Some(t) = setup
        .profile
        .as_ref()
        .and_then(|p| p.pass_tier())
        .filter(|_| setup.once)
    {
        efforts.push(t.effort);
    } else if let Some(p) = &setup.profile {
        for e in p.tiers.iter().map(|t| &t.effort).chain([&p.verify.effort]) {
            if !efforts.contains(e) {
                efforts.push(e.clone());
            }
        }
    }
    let mut reviewer = format!("{} · {}", s.reviewer.runtime, s.reviewer.model);
    if !efforts.is_empty() {
        reviewer.push_str(&format!(" · {}", efforts.join(" → ")));
    }
    rows.push(format!("Reviewer     {reviewer}"));
    // (Shown only when the hub audits the sweep: one reviewer call per rule.)
    if s.sweep == twr_core::loops::config::SweepMode::Runs {
        rows.push(format!(
            "Sweep        runs: one {} audit per rule{}",
            s.reviewer.model,
            setup
                .profile
                .as_ref()
                .map(|p| format!(" at {}", p.verify.effort))
                .unwrap_or_default()
        ));
    }
    if setup.kind == LoopKind::Implement {
        rows.push(format!(
            "Plan check   {}",
            match s.plan_check {
                Some(v) => v.as_str().to_string(),
                None => setup.profile.as_ref().map_or_else(
                    || "the profile's".to_string(),
                    |p| format!("{} (the profile's)", p.plan_check.as_str()),
                ),
            }
        ));
        rows.push(format!("Commit       {}", s.commit.as_str()));
    }
    let o = &setup.overrides;
    let mut run = Vec::new();
    for (what, v) in [
        ("profile", &o.profile),
        ("implementer", &o.implementer),
        ("workers", &o.workers),
        ("reviewer", &o.reviewer),
        ("commit", &o.commit),
        ("plan check", &o.plan_check),
    ] {
        if let Some(v) = v {
            run.push(format!("{what} {v}"));
        }
    }
    if !run.is_empty() {
        rows.push(format!("This run     {}", run.join(", ")));
    }
    rows.push(format!(
        "Save for     {}",
        match (setup.save_for, &setup.project) {
            (SaveFor::Project, Some(p)) => format!("{p} only"),
            _ => "all projects".into(),
        }
    ));
    rows.extend(setup.warnings.iter().map(|w| format!("Warning: {w}")));
    rows.extend(setup.problems.iter().map(|p| format!("Change first: {p}")));
    rows.join("\n")
}

/// The most lines of a held task the card shows, and the most characters of each.
const TASK_ROWS: usize = 3;
const TASK_ROW_CHARS: usize = 100;

/// A held task as the card's rows: its first lines, each cut, and a count of what is not
/// shown; `what the conversation already settled` without one. The files it names show by
/// name on a last row (`Attached: …`), never their paths.
fn task_rows(task: Option<&str>) -> Vec<String> {
    let Some(task) = task.map(str::trim).filter(|t| !t.is_empty()) else {
        return vec!["what the conversation already settled".into()];
    };
    let (body, files) = twr_core::upload::split_attachments(task);
    let lines: Vec<&str> = body.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut out: Vec<String> = lines
        .iter()
        .take(TASK_ROWS)
        .map(|l| {
            let l = prompts::one_line(l);
            if l.chars().count() > TASK_ROW_CHARS {
                format!("{}…", l.chars().take(TASK_ROW_CHARS).collect::<String>())
            } else {
                l
            }
        })
        .collect();
    if lines.len() > TASK_ROWS {
        let more = lines.len() - TASK_ROWS;
        out.push(format!(
            "(+{more} more line{})",
            if more == 1 { "" } else { "s" }
        ));
    }
    if !files.is_empty() {
        let names = prompts::one_line(&files.join(", "));
        out.push(if names.chars().count() > TASK_ROW_CHARS {
            format!(
                "Attached: {}…",
                names.chars().take(TASK_ROW_CHARS).collect::<String>()
            )
        } else {
            format!("Attached: {names}")
        });
    }
    out
}

/// The `loop.setup` marker of a card's `ext`.
fn setup_of(ext: &Option<JsonMap>) -> Option<LoopSetup> {
    let v = twr_ext(ext)?.get(LOOP_SETUP_KEY)?;
    serde_json::from_value(v.clone()).ok()
}

/// A setup card's options: [`START`], [`RUN_WITHOUT`] when it holds a task, [`CANCEL`].
fn card_options(setup: &LoopSetup) -> Vec<String> {
    let mut out = vec![START.to_string()];
    if setup.kind == LoopKind::Implement && setup.task.is_some() {
        out.push(RUN_WITHOUT.into());
    }
    out.push(CANCEL.into());
    out
}

/// What the hub keeps beside a card's `loop_setup` (`ext.twr.loop_start`).
fn start_of(ext: &Option<JsonMap>) -> StartFacts {
    twr_ext(ext)
        .and_then(|t| t.get(LOOP_START_KEY))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// A start the machine refused.
fn start_err(e: StartError) -> RpcError {
    match e {
        StartError::EmptyProfile(_) | StartError::OnceImplement => {
            rpc(codes::BAD_REQUEST, e.to_string())
        }
    }
}

/// The resolution of setup card `attn_id` with `answer` (none: closed by the hub).
fn resolved(attn_id: &str, by: ResolvedBy, answer: Option<&str>) -> EventBody {
    EventBody::AttentionResolved(AttentionResolved {
        attn_id: attn_id.into(),
        by,
        answer: answer.map(Answer::new),
        ..Default::default()
    })
}

/// What a loop starts from, besides its settings: a review loop's scope, the bases, the
/// baseline digests and the facts git gave ([`StartFacts`]), and what the card says of them.
#[derive(Debug, Clone, Default)]
struct StartFrom {
    scope: Option<Scope>,
    bases: Vec<LoopBase>,
    baseline_digests: BTreeMap<String, String>,
    facts: StartFacts,
    /// The card's scope row (a review loop's) or baseline row (an implementation loop's).
    summary: Option<String>,
}

impl StartFrom {
    /// A review loop's, from what git found of `target`.
    fn of(target: &git::Target, found: &git::ScopeInfo) -> StartFrom {
        StartFrom {
            scope: Some(found.scope.clone()),
            bases: vec![LoopBase {
                slug: target.slug.clone(),
                repo: target.dir.to_string_lossy().into_owned(),
                base: found.base.clone(),
            }],
            baseline_digests: [(target.slug.clone(), found.dirty_digest.clone())].into(),
            facts: StartFacts {
                heads: [(target.slug.clone(), found.head.clone())].into(),
                baseline: BTreeMap::new(),
                own_commits: found.commits > 0,
                clean: found.clean,
                box_folder: None,
            },
            summary: Some(found.summary()),
        }
    }

    /// An implementation loop's, from `target`'s baseline (its files kept in the hub's
    /// baselines folder until the loop starts, [`stage_baseline`]).
    fn baseline(target: &git::Target, b: &git::Baseline) -> StartFrom {
        StartFrom {
            scope: None,
            bases: vec![LoopBase {
                slug: target.slug.clone(),
                repo: target.dir.to_string_lossy().into_owned(),
                base: b.head.clone(),
            }],
            baseline_digests: [(target.slug.clone(), b.digest())].into(),
            facts: StartFacts {
                heads: [(target.slug.clone(), b.head.clone())].into(),
                baseline: [(
                    target.slug.clone(),
                    BaselineNote {
                        changed: b.paths.len() as u64,
                        summary: b.summary(),
                    },
                )]
                .into(),
                own_commits: false,
                clean: b.paths.is_empty(),
                box_folder: None,
            },
            summary: Some(b.summary()),
        }
    }

    /// From a setup card.
    fn card(card: &SetupCard) -> StartFrom {
        StartFrom {
            scope: card.setup.scope.clone(),
            bases: card.setup.bases.clone(),
            baseline_digests: card.setup.baseline_digests.clone(),
            facts: card.start.clone(),
            summary: card.setup.scope_summary.clone(),
        }
    }
}

/// `<data>/loops/baselines`: an implementation loop's baseline files until it starts.
fn baselines_dir(hub: &Inner) -> std::path::PathBuf {
    hub.db_path
        .parent()
        .map(|d| d.join("loops").join("baselines"))
        .unwrap_or_else(|| std::path::PathBuf::from("baselines"))
}

/// The name a baseline of digest `digest` is kept under (its hex digits).
fn baseline_name(digest: &str) -> String {
    digest
        .strip_prefix(twr_core::blob::REF_PREFIX)
        .unwrap_or(digest)
        .chars()
        .filter(char::is_ascii_hexdigit)
        .collect()
}

/// Keeps baseline `b`'s files (`<digest>.patch`, `<digest>.paths.json`) in the hub's
/// baselines folder, private, until a loop starts from it.
fn stage_baseline(hub: &Inner, b: &git::Baseline) -> Result<(), RpcError> {
    let dir = baselines_dir(hub);
    let name = baseline_name(&b.digest());
    let write = || -> anyhow::Result<()> {
        twr_core::paths::ensure_private_dir(dir.parent().unwrap_or(&dir))?;
        twr_core::paths::ensure_private_dir(&dir)?;
        std::fs::write(dir.join(format!("{name}.patch")), &b.patch)?;
        std::fs::write(
            dir.join(format!("{name}.paths.json")),
            serde_json::to_vec(&b.paths)?,
        )?;
        Ok(())
    };
    write().map_err(|e| internal(format!("cannot keep the loop's baseline: {e:#}")))
}

/// Moves the kept baseline files of `from` into a starting loop's `folder`, as
/// `baseline-<slug>.patch` and `baseline-<slug>.paths.json` (best effort: a file that is gone
/// is said in the log).
fn place_baseline(hub: &Inner, from: &StartFrom, folder: Option<&str>) {
    let Some(folder) = folder.map(std::path::Path::new) else {
        return;
    };
    let dir = baselines_dir(hub);
    if let Err(e) = twr_core::paths::ensure_private_dir(folder.parent().unwrap_or(folder))
        .and_then(|()| twr_core::paths::ensure_private_dir(folder))
    {
        tracing::warn!(folder = %folder.display(), error = %format!("{e:#}"), "cannot make a loop's folder");
        return;
    }
    for (slug, digest) in &from.baseline_digests {
        if !from.facts.baseline.contains_key(slug) {
            continue;
        }
        let name = baseline_name(digest);
        for ext in ["patch", "paths.json"] {
            let src = dir.join(format!("{name}.{ext}"));
            let dst = folder.join(format!("baseline-{slug}.{ext}"));
            if let Err(e) = std::fs::copy(&src, &dst) {
                tracing::warn!(src = %src.display(), error = %e, "a loop's baseline file is missing");
            }
            let _ = std::fs::remove_file(&src);
        }
    }
}

/// Drops the kept baseline files of a card that started nothing.
fn drop_baseline(hub: &Inner, card: &SetupCard) {
    let dir = baselines_dir(hub);
    for (slug, digest) in &card.setup.baseline_digests {
        if !card.start.baseline.contains_key(slug) {
            continue;
        }
        let name = baseline_name(digest);
        for ext in ["patch", "paths.json"] {
            let _ = std::fs::remove_file(dir.join(format!("{name}.{ext}")));
        }
    }
}

/// Drops the baseline files a request read and kept (`from`) when it neither starts nor
/// raises a card.
fn drop_from(hub: &Inner, from: &StartFrom) {
    let dir = baselines_dir(hub);
    for (slug, digest) in &from.baseline_digests {
        if !from.facts.baseline.contains_key(slug) {
            continue;
        }
        let name = baseline_name(digest);
        for ext in ["patch", "paths.json"] {
            let _ = std::fs::remove_file(dir.join(format!("{name}.{ext}")));
        }
    }
}

/// Where a loop's settings come from when it starts.
struct Origin {
    from: SettingsSource,
    id: String,
    of: Option<SettingsOf>,
    overrides: Overrides,
    /// An implementation loop's task.
    task: Option<String>,
    /// Who asked for it.
    requested_by: ControlBy,
    /// A single pass.
    once: bool,
}

// ---------------------------------------------------------------------------------------------
// The hub's methods
// ---------------------------------------------------------------------------------------------

impl Hub {
    /// `thread.new`'s `loop`, checked before anything is made: the user's or the
    /// orchestrator's, which `loop.request`'s rule holds (with `operate`
    /// for a device), an implementation loop with a task, overrides that apply, on the hub's
    /// own box, in a mode that can edit (`mode`, as the thread will get it, on `runtime`).
    pub(super) fn check_new_thread_loop(
        &self,
        l: &NewThreadLoop,
        caller: &Caller,
        name: &str,
        box_name: &str,
        runtime: &str,
        mode: &str,
    ) -> Result<(), RpcError> {
        // (The orchestrator may ask for one: the hub decides, as for `loop.request`.)
        self.inner
            .require_scope(caller, "start a loop", "operate")?;
        if parse_kind(&l.kind)? != LoopKind::Implement {
            return Err(rpc(
                codes::BAD_REQUEST,
                "a new thread has nothing to review yet: its loop is an implementation loop \
                 (kind \"implement\")",
            ));
        }
        if l.task.trim().is_empty() {
            return Err(rpc(
                codes::BAD_REQUEST,
                "a new thread's loop needs its task: the thread's first prompt",
            ));
        }
        twr_core::loops::settings::check_run(LoopKind::Implement, None, Some(&l.task))
            .map_err(|e| rpc(codes::BAD_REQUEST, e))?;
        l.overrides
            .apply(
                &LoopSettings::first_card(&self.inner.config.loops),
                LoopKind::Implement,
            )
            .map_err(|e| rpc(codes::BAD_REQUEST, e))?;
        // A box that is away, or whose runner can't run loops, is refused before anything is
        // made.
        place::Place::of(&self.inner, box_name)?;
        if let Some(e) = mode_refusal(name, runtime, mode) {
            return Err(e);
        }
        Ok(())
    }

    /// The implementer a new thread asked for with `loop` and no runtime or model of its own
    /// is created on (`project`'s saved settings, else the first card's, with the request's
    /// overrides, a missing runtime replaced as the card would): a named one's runtime (and
    /// account), model and effort; `None` for `the thread's own`, which is the project's.
    pub(super) async fn new_thread_implementer(
        &self,
        l: &NewThreadLoop,
        project: &str,
        box_name: &str,
    ) -> Option<twr_core::loops::config::ModelChoice> {
        match place::Place::of(&self.inner, box_name) {
            Ok(place) => self.loop_agents_of(&place).await,
            Err(_) => self.loop_agents().await,
        }
        let core = self.inner.core();
        let config = &self.inner.config.loops;
        let avail = availability_on(&self.inner, &core.accounts, None, box_name);
        let run = match core.loops.saved.for_project(Some(project)) {
            Some((s, _)) => l.overrides.apply(&s.settings, LoopKind::Implement),
            None => LoopSettings::first_card_for(config, &avail, &l.overrides, LoopKind::Implement),
        }
        .ok()?;
        propose(&run, &avail, config).settings.implementer
    }

    /// The loop of a thread `thread.new` just made with `loop` (`l`): `loop.request` with its
    /// task, as `loop.request`'s result; an error after the thread was made is said in the
    /// result (`{status: "error", code, message}`) and the task is not sent.
    pub(super) async fn new_thread_loop(
        &self,
        thread: &str,
        l: NewThreadLoop,
        caller: &Caller,
    ) -> Value {
        let req = LoopRequest {
            thread: thread.to_string(),
            kind: "implement".into(),
            task: Some(l.task),
            setup: l.setup,
            scope: None,
            once: false,
            overrides: l.overrides,
        };
        match self.loop_request(req, caller).await {
            Ok(v) => v,
            Err(e) => json!({"status": "error", "code": e.code, "message": e.message}),
        }
    }

    /// The hub's own box's agent CLIs, probed once before the first answer that needs them (a
    /// hub just started has not finished its first probe yet).
    async fn loop_agents(&self) {
        let agents = &self.inner.local_agents;
        if agents.probes() && agents.probed_at().is_none() {
            agents.probe().await;
        }
    }

    /// What `place` found of its agent CLIs, known before the answer that needs them: the hub's
    /// own probed once ([`Hub::loop_agents`]); a remote box's asked of it when it reported none
    /// yet (its runner's first probe may still run), within a few seconds.
    async fn loop_agents_of(&self, place: &place::Place) {
        match place {
            place::Place::Local(_) => self.loop_agents().await,
            place::Place::Remote(r) => {
                if r.rbox.agents().is_empty() {
                    let _ = r
                        .rbox
                        .refresh_agents(false, std::time::Duration::from_secs(5), None)
                        .await;
                }
            }
        }
    }

    /// Where thread `id` works, for [`git::scope`].
    fn loop_target(&self, id: &str) -> Result<git::Target, RpcError> {
        let core = self.inner.core();
        let v = core.view(id)?;
        let dir = v.worktree.clone().ok_or_else(|| {
            rpc(
                codes::UNSUPPORTED,
                format!("{} has no git workspace to diff", v.name),
            )
        })?;
        Ok(git::Target {
            name: v.name.clone(),
            dir: dir.into(),
            base_ref: v.base.clone(),
            slug: git::slug(v.project.as_deref().unwrap_or(&v.name)),
        })
    }

    /// The box thread `id` runs on, ready for a loop ([`place::Place::of`]).
    fn loop_place(&self, id: &str) -> Result<place::Place, RpcError> {
        let box_name = self.inner.core().view(id)?.box_name.clone();
        place::Place::of(&self.inner, &box_name)
    }

    /// `loop.request {thread, kind, task?, setup?, scope?, overrides?}` (see the module docs):
    /// `{status: "started", loop}` or `{status: "needs_setup", attn_id, revision, why}`. An
    /// implementation loop takes a task and no scope, a review loop a scope and no task.
    pub async fn loop_request(&self, p: LoopRequest, caller: &Caller) -> Result<Value, RpcError> {
        let kind = parse_kind(&p.kind)?;
        twr_core::loops::settings::check_run(kind, p.scope.as_deref(), p.task.as_deref())
            .map_err(|e| rpc(codes::BAD_REQUEST, e))?;
        if p.once && kind == LoopKind::Implement {
            return Err(start_err(StartError::OnceImplement));
        }
        let scope = parse_scope(p.scope.as_deref())?;
        let id = {
            let core = self.inner.core();
            let id = core.resolve(&p.thread)?;
            core.loop_eligible(&id)?;
            id
        };
        let target = self.loop_target(&id)?;
        let place = self.loop_place(&id)?;
        self.loop_agents_of(&place).await;
        let from = self.loop_start_from(&place, kind, &target, scope).await?;
        let mut core = self.inner.core();
        // Checked again: the thread may have changed while git ran.
        core.loop_eligible(&id)?;
        core.decide_loop(&self.inner, &id, kind, &p, from, caller)
    }

    /// What a loop of `kind` in `target` starts from, as git says now: a review loop's scope,
    /// an implementation loop's baseline (its files kept until it starts).
    async fn loop_start_from(
        &self,
        place: &place::Place,
        kind: LoopKind,
        target: &git::Target,
        scope: Option<Scope>,
    ) -> Result<StartFrom, RpcError> {
        match kind {
            LoopKind::Review => {
                let found = place.scope(target, scope).await?;
                Ok(StartFrom::of(target, &found))
            }
            LoopKind::Implement => {
                let b = place.baseline(target).await?;
                stage_baseline(&self.inner, &b)?;
                Ok(StartFrom::baseline(target, &b))
            }
        }
    }

    /// `loop.setup.get {attn_id}`: open setup card `attn_id` as last raised, read only (no new
    /// revision): `{attn_id, revision, thread, thread_name, setup, summary, options}`.
    /// `not_found` when `attn_id` is no open setup card (none, another kind of item, or one
    /// resolved since).
    pub fn loop_setup_get(&self, p: SetupGet, caller: &Caller) -> Result<Value, RpcError> {
        users_only(caller, "read a loop's setup card")?;
        let core = self.inner.core();
        let card = core
            .loops
            .cards
            .get(&p.attn_id)
            .filter(|_| core.attention.get(&p.attn_id).is_some())
            .cloned()
            .ok_or_else(|| {
                rpc(
                    codes::NOT_FOUND,
                    format!("{} is no open loop setup card", p.attn_id),
                )
            })?;
        let item = core
            .attention
            .get(&p.attn_id)
            .cloned()
            .ok_or_else(|| internal("the card's item is gone"))?;
        Ok(json!({
            "attn_id": p.attn_id,
            "revision": item.revision,
            "thread": card.thread,
            "thread_name": core.thread_name(&card.thread),
            "setup": card.setup,
            "summary": item.summary,
            "options": item.options,
        }))
    }

    /// `loop.setup.update {attn_id, revision, settings?, save_for?, scope?}`: the user's
    /// change of setup card `attn_id` as shown at `revision`; raises it again with the new
    /// values (same id, a new revision): `{attn_id, revision, setup, summary, options}`.
    /// `conflict` when the card was raised again since `revision`, or is closed.
    pub async fn loop_setup_update(
        &self,
        p: SetupUpdate,
        caller: &Caller,
    ) -> Result<Value, RpcError> {
        users_only(caller, "change a loop's settings")?;
        if let Some(s) = &p.settings {
            check_shape(s)?;
        }
        let scope = parse_scope(p.scope.as_deref())?;
        let (thread, kind) = {
            let core = self.inner.core();
            let card = core.open_setup_card(&p.attn_id, p.revision)?;
            (card.thread, card.setup.kind)
        };
        if kind == LoopKind::Implement && scope.is_some() {
            return Err(rpc(
                codes::BAD_REQUEST,
                "an implementation loop has no scope: what the worktree holds when it starts is \
                 its baseline, out of scope",
            ));
        }
        // A review loop's new scope, read; an implementation loop's baseline, read again.
        let place = self.loop_place(&thread)?;
        let found = match (kind, scope) {
            (LoopKind::Review, None) => None,
            (kind, scope) => {
                let target = self.loop_target(&thread)?;
                Some(self.loop_start_from(&place, kind, &target, scope).await?)
            }
        };
        self.loop_agents_of(&place).await;
        let mut core = self.inner.core();
        let card = core.open_setup_card(&p.attn_id, p.revision)?;
        let view = core.view(&card.thread)?.clone();
        let avail = availability(&self.inner, &core.accounts, Some(&view));
        let config = &self.inner.config.loops;
        let mut setup = card.setup.clone();
        if let Some(s) = p.settings {
            // What the user sets is what runs: the orchestrator's picks for this run (its
            // overrides) go with the user's change.
            if setup.requested_by == ControlBy::Orchestrator {
                setup.overrides = Overrides::default();
            }
            let proposal = propose_run(&s, &avail, config, setup.once);
            setup.settings = proposal.settings;
            setup.warnings = proposal.warnings;
            setup.problems = proposal
                .problems
                .iter()
                .map(|p| p.message.clone())
                .collect();
            setup.profile = config.profile(&setup.settings.profile);
        }
        if let Some(save_for) = p.save_for {
            if save_for == SaveFor::Project && setup.project.is_none() {
                return Err(rpc(
                    codes::BAD_REQUEST,
                    format!("{} has no project to save settings for", view.name),
                ));
            }
            setup.save_for = save_for;
        }
        let mut facts = card.start.clone();
        if let Some(from) = found {
            if kind == LoopKind::Implement && from.baseline_digests != card.setup.baseline_digests {
                drop_baseline(&self.inner, &card);
            }
            setup.scope = from.scope;
            setup.scope_summary = from.summary;
            setup.bases = from.bases;
            setup.baseline_digests = from.baseline_digests;
            facts = from.facts;
        }
        let (attn_id, revision) = core.raise_setup_card(&self.inner, &view, setup, &facts)?;
        let setup = core
            .loops
            .cards
            .get(&attn_id)
            .map(|c| c.setup.clone())
            .ok_or_else(|| internal("the card raised again is gone"))?;
        let item = core.attention.get(&attn_id).cloned();
        Ok(json!({
            "attn_id": attn_id,
            "revision": revision,
            "setup": setup,
            "summary": item.as_ref().map(|i| i.summary.clone()),
            "options": item.map(|i| i.options).unwrap_or_default(),
        }))
    }

    /// `loop.settings.get {project?}`: the saved set that applies to `project` (its own, else
    /// the workspace's) with `id` and `source` (`project`, `workspace`, or null before the
    /// first save), what the first card shows (`first_card`, from `[loops]`), the projects
    /// with settings of their own, the presets, each reviewer runtime as found (`runtimes`:
    /// `runtime, found, login, probed, models, efforts, subagents, accounts`; `accounts` empty
    /// when it has only its native one; `probed: false` when the hub does not probe its agent
    /// CLIs, `found` and `login` then true for not knowing; then every `[runtimes]` preset with
    /// `acp: true`, its `review_mode` when it can review, else `cannot_review`, the reason; and
    /// `review_warning` on a runtime whose review runs would fail there: Codex's sandbox),
    /// and the warnings and problems of the set that applies (else of the first card's).
    pub async fn loop_settings_get(&self, p: SettingsFor) -> Result<Value, RpcError> {
        // A thread's: its box's agents, its project's settings.
        let view = match &p.thread {
            Some(t) => {
                let core = self.inner.core();
                let id = core.resolve(t)?;
                Some(core.view(&id)?.clone())
            }
            None => None,
        };
        match view.as_ref().filter(|v| v.box_name != LOCAL_BOX) {
            Some(v) => {
                // (Away or too old: what it last reported, and the problems say so.)
                if let Ok(place) = place::Place::of(&self.inner, &v.box_name) {
                    self.loop_agents_of(&place).await;
                }
            }
            None => self.loop_agents().await,
        }
        let core = self.inner.core();
        let config = &self.inner.config.loops;
        let avail = availability(&self.inner, &core.accounts, view.as_ref());
        let project = p
            .project
            .clone()
            .or_else(|| view.as_ref().and_then(|v| v.project.clone()));
        let saved = core.loops.saved.for_project(project.as_deref());
        let first =
            LoopSettings::first_card_for(config, &avail, &Overrides::default(), LoopKind::Review)
                .map_err(internal)?;
        let shown = saved.map_or(&first, |(s, _)| &s.settings);
        let proposal = propose(shown, &avail, config);
        let runtimes: Vec<Value> = avail
            .runtimes
            .iter()
            .map(|r| {
                let mut v = json!({
                    "runtime": r.runtime,
                    "found": r.found,
                    "login": r.login,
                    // `false`: the hub does not probe its agent CLIs; it counts this one as
                    // installed and logged in, not knowing.
                    "probed": r.probed,
                    "models": r.models,
                    "efforts": r.efforts,
                    "subagents": r.subagents,
                    // A runtime with only its native account has none to pick.
                    "accounts": if r.accounts.len() > 1 { r.accounts.clone() } else { Vec::new() },
                });
                // Why its review runs would fail where the loop runs (Codex's sandbox).
                if let Some(w) = &r.review_warning {
                    v["review_warning"] = json!(w);
                }
                // An ACP preset: whether it can review (its read-only mode), or why not.
                if r.acp {
                    v["acp"] = json!(true);
                    v["review_mode"] = json!(r.review_mode);
                    v["cannot_review"] = json!(r.cannot_review);
                }
                v
            })
            .collect();
        Ok(json!({
            "settings": saved.map(|(s, _)| &s.settings),
            "id": saved.map(|(s, _)| &s.id),
            "source": saved.map(|(_, of)| of),
            "first_card": first,
            "projects": core.loops.saved.projects.keys().collect::<Vec<_>>(),
            "presets": presets(),
            "profiles": config.profile_names(),
            "runtimes": runtimes,
            "warnings": proposal.warnings,
            "problems": proposal.problems.iter().map(|p| &p.message).collect::<Vec<_>>(),
            // The remote box the runtimes were found on (a thread's), else null.
            "box": avail.box_name,
        }))
    }

    /// `loop.settings.set {project?, settings}`: the user saves loop settings for every
    /// project (none) or for `project` (`loop.settings_saved`, `from: editor`): `{id}`.
    /// `bad_request` for settings that do not hold, naming each problem.
    pub async fn loop_settings_set(
        &self,
        p: SettingsSet,
        caller: &Caller,
    ) -> Result<Value, RpcError> {
        users_only(caller, "save loop settings")?;
        check_shape(&p.settings)?;
        self.loop_agents().await;
        let mut core = self.inner.core();
        let project = core.loop_project(&self.inner, p.project.as_deref())?;
        let box_name = match p
            .box_name
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
        {
            Some(b) if b == LOCAL_BOX => LOCAL_BOX.to_string(),
            Some(b) => {
                if self.inner.remote(b).is_none() {
                    return Err(rpc(codes::NOT_FOUND, format!("no box {b}")));
                }
                b.to_string()
            }
            None => project
                .as_deref()
                .and_then(|p| self.inner.config.projects.get(p))
                .and_then(|p| p.box_name.clone())
                .filter(|b| self.inner.remote(b).is_some())
                .unwrap_or_else(|| LOCAL_BOX.to_string()),
        };
        let avail = availability_on(&self.inner, &core.accounts, None, &box_name);
        let problems = validate(&p.settings, &avail, &self.inner.config.loops);
        if !problems.is_empty() {
            // Where it looked, when that may not be where the loops run.
            let hint = if box_name == LOCAL_BOX && !self.inner.remotes_list().is_empty() {
                " (checked against the hub's own machine; to check them against a box's agent \
                 CLIs instead, name the box: `twr loop settings set --box <box>`)"
            } else {
                ""
            };
            return Err(rpc(
                codes::BAD_REQUEST,
                format!(
                    "these settings do not hold: {}{hint}",
                    problem_words(&problems)
                ),
            ));
        }
        let id = new_id();
        core.append(
            &self.inner,
            HUB_THREAD,
            None,
            caller.source(),
            EventBody::LoopSettingsSaved(Box::new(LoopSettingsSaved {
                id: id.clone(),
                project,
                settings: p.settings,
                by: SavedBy::User,
                from: SavedFrom::Editor,
                ..Default::default()
            })),
        )
        .map_err(append_err)?;
        Ok(json!({ "id": id }))
    }

    /// `loop.settings.reset {project?}`: the user forgets the saved settings of `project`
    /// (it uses the workspace's again), or, without one, every saved set (the next loop shows
    /// the first-run card): `{ok, reset}` (`reset`: whether there was anything to forget).
    pub fn loop_settings_reset(&self, p: SettingsFor, caller: &Caller) -> Result<Value, RpcError> {
        users_only(caller, "reset loop settings")?;
        if p.thread.is_some() {
            return Err(rpc(
                codes::BAD_REQUEST,
                "loop.settings.reset takes a project, not a thread",
            ));
        }
        let mut core = self.inner.core();
        let project = core.loop_project(&self.inner, p.project.as_deref())?;
        let saved = &core.loops.saved;
        let any = match &project {
            Some(p) => saved.projects.contains_key(p),
            None => saved.workspace.is_some() || !saved.projects.is_empty(),
        };
        if any {
            core.append(
                &self.inner,
                HUB_THREAD,
                None,
                caller.source(),
                EventBody::LoopSettingsReset(LoopSettingsReset {
                    project,
                    ..Default::default()
                }),
            )
            .map_err(append_err)?;
        }
        Ok(json!({ "ok": true, "reset": any }))
    }

    /// `loop.get {thread}` or `{id}`: the thread's running loop (else its last one), or loop
    /// `id`, from its thread's state and its log: `{thread, thread_name, id, kind, running,
    /// state, line, last, started, phases, rounds, ledger, controls, folder, files,
    /// report_path, outcome}`, each round with the `files` of it the folder has.
    pub fn loop_get(&self, p: LoopGet) -> Result<Value, RpcError> {
        let (view, id) = {
            let core = self.inner.core();
            match (&p.thread, &p.id) {
                (Some(t), None) => {
                    let id = core.resolve(t)?;
                    let v = core.view(&id)?.clone();
                    let loop_id = v
                        .r#loop
                        .as_ref()
                        .map(|l| l.id.clone())
                        .or_else(|| v.last_loop.as_ref().map(|l| l.id.clone()))
                        .ok_or_else(|| {
                            rpc(codes::NOT_FOUND, format!("{} has run no loop", v.name))
                        })?;
                    (v, loop_id)
                }
                (None, Some(id)) => {
                    let v = core
                        .registry
                        .list()
                        .into_iter()
                        .find(|v| {
                            v.r#loop.as_ref().is_some_and(|l| l.id == *id)
                                || v.last_loop.as_ref().is_some_and(|l| l.id == *id)
                        })
                        .cloned()
                        .ok_or_else(|| rpc(codes::NOT_FOUND, format!("no loop {id}")))?;
                    (v, id.clone())
                }
                _ => {
                    return Err(rpc(
                        codes::BAD_REQUEST,
                        "give either thread or id, not both",
                    ))
                }
            }
        };
        let events = {
            let conn = self.inner.reader();
            crate::store::loop_events(&conn, &view.id)
                .map_err(internal)?
                .into_iter()
                .map(|ev| super::append::hydrated_from_store(&conn, &ev).unwrap_or(ev))
                .collect::<Vec<_>>()
        };
        let mut detail = loop_detail(&view, &id, &events);
        add_files(&mut detail);
        Ok(detail)
    }

    /// `loop.report {thread}` or `{id}`: the report of the thread's running loop (else its
    /// last one), or of loop `id`, as text, for a client that cannot read the hub's files (a
    /// phone, a remote desktop): `{thread, thread_name, id, kind, running, outcome, path,
    /// written, text, bytes, truncated, note}`. `text` is `report.md` whole, or its first
    /// [`MAX_REPORT_TEXT`] bytes (cut at a line, `truncated`, a marker line at the end naming the
    /// path); `null` with a `note` when there is none to read: a loop still running (its report
    /// is written when it ends: `written: false`), one that ended `stopped` or `failed` (none
    /// is written), a file that can't be read. `path` is where the hub wrote it, on its machine.
    pub fn loop_report(&self, p: LoopGet) -> Result<Value, RpcError> {
        let d = self.loop_get(p)?;
        let name = d["thread_name"].as_str().unwrap_or_default().to_string();
        let running = d["running"] == true;
        let path = d["report_path"]
            .as_str()
            .or_else(|| d["files"]["report"].as_str())
            .filter(|_| !running)
            .map(str::to_string);
        let mut out = json!({
            "thread": d["thread"],
            "thread_name": name,
            "id": d["id"],
            "kind": d["kind"],
            "running": running,
            "outcome": d["outcome"],
            "open_risks": d["open_risks"],
            "path": path,
            "written": false,
            "text": null,
            "bytes": null,
            "truncated": false,
            "note": null,
        });
        let Some(path) = path else {
            out["path"] = d["folder"]
                .as_str()
                .filter(|_| running)
                .map(|f| json!(std::path::Path::new(f).join("report.md")))
                .unwrap_or(Value::Null);
            out["note"] = json!(if running {
                format!(
                    "{name}'s {} is still running: its report is not written yet (the hub \
                     writes it when the loop ends)",
                    report::kind_words(d["kind"].as_str().map_or(LoopKind::Review, |k| {
                        parse_kind(k).unwrap_or(LoopKind::Review)
                    }))
                )
            } else {
                format!(
                    "{name}'s last loop ended {} and wrote no report",
                    d["outcome"].as_str().unwrap_or("without one")
                )
            });
            return Ok(out);
        };
        match std::fs::read(&path) {
            Ok(bytes) => {
                let (text, truncated) = report_text(&bytes, &path);
                out["written"] = json!(true);
                out["bytes"] = json!(bytes.len());
                out["truncated"] = json!(truncated);
                out["text"] = json!(text);
            }
            Err(e) => {
                out["note"] = json!(format!(
                    "the hub cannot read {name}'s loop report at {path}: {e}"
                ));
            }
        }
        Ok(out)
    }

    /// `loop.list`: the running loops, `[{thread, thread_name, id, kind, profile, phase,
    /// round, ledger, paused, stuck, waiting_on, line}]`.
    pub fn loop_list(&self) -> Value {
        let core = self.inner.core();
        let mut out: Vec<Value> = core
            .registry
            .list()
            .into_iter()
            .filter_map(|v| {
                let l = v.r#loop.as_ref()?;
                Some(json!({
                    "thread": v.id,
                    "thread_name": v.name,
                    "id": l.id,
                    "kind": l.kind,
                    "profile": l.profile,
                    "phase": l.phase,
                    "round": l.round,
                    "ledger": l.ledger,
                    "paused": l.paused,
                    "stuck": l.stuck,
                    "waiting_on": l.waiting_on,
                    "box_away": l.box_away,
                    "plan_revision": l.plan_revision,
                    "commit": l.commit,
                    "line": line(l),
                }))
            })
            .collect();
        out.sort_by(|a, b| a["thread_name"].as_str().cmp(&b["thread_name"].as_str()));
        Value::Array(out)
    }

    /// `loop.control {thread, action}`: pauses, resumes, stops or skips to verify the thread's
    /// running loop (`loop.control` and the records its step decided, one batch): the loop as
    /// `loop.list` shows one, with `running: false` once it ended. `conflict` when the thread
    /// runs no loop or the action does nothing now.
    pub fn loop_control(&self, p: LoopControlParams, caller: &Caller) -> Result<Value, RpcError> {
        // The orchestrator may stop a loop (`stop_loop`), not pause, resume or skip one.
        let what = match p.action {
            ControlAction::Pause => "pause a loop",
            ControlAction::Resume => "resume a loop",
            ControlAction::SkipToVerify => "skip a loop to its verification",
            ControlAction::Stop => "",
        };
        if p.action != ControlAction::Stop {
            users_only(caller, what)?;
        }
        let mut core = self.inner.core();
        let id = core.resolve(&p.thread)?;
        let view = core.view(&id)?.clone();
        let Some(mut state) = view.r#loop.clone() else {
            return Err(rpc(codes::CONFLICT, format!("{} runs no loop", view.name)));
        };
        let actions = state
            .step(
                Input::Control {
                    action: p.action,
                    by: requester(caller),
                },
                Utc::now(),
            )
            .map_err(|e| match e {
                StepError::Control(why) => rpc(
                    codes::CONFLICT,
                    format!("{} {}: {why}", p.action.as_str(), view.name),
                ),
                e => rpc(codes::CONFLICT, format!("{}'s loop: {e}", view.name)),
            })?;
        let mut batch = Batch::default();
        // The control itself is the user's; what it decided, the hub's.
        let staged = core.stage(
            &self.inner,
            &mut batch,
            &id,
            &state,
            actions,
            None,
            Some(caller.source()),
            None,
        );
        core.append_batch(&self.inner, batch).map_err(append_err)?;
        // The user's resume lets the step's prompt go, though a crash held the thread's queue
        // (as the user's own message would).
        if p.action == ControlAction::Resume {
            core.release_queue(&id);
        }
        core.after_loop_batch(&self.inner, &id, staged);
        let after = core.view(&id)?;
        Ok(match &after.r#loop {
            Some(l) => json!({
                "thread": id,
                "thread_name": after.name,
                "id": l.id,
                "running": true,
                "phase": l.phase,
                "paused": l.paused,
                "stuck": l.stuck,
                "waiting_on": l.waiting_on,
                "box_away": l.box_away,
                "line": line(l),
                "state": l,
            }),
            None => json!({
                "thread": id,
                "thread_name": after.name,
                "id": state.id,
                "running": false,
                "last": after.last_loop,
            }),
        })
    }
}

/// The most bytes of a loop's `report.md` that `loop.report` returns whole.
pub const MAX_REPORT_TEXT: usize = 256 * 1024;

/// `report.md`'s `bytes` as `loop.report` returns them: whole, or cut at the last line that
/// fits in [`MAX_REPORT_TEXT`] with a marker naming `path`; and whether it was cut.
fn report_text(bytes: &[u8], path: &str) -> (String, bool) {
    let text = String::from_utf8_lossy(bytes);
    if text.len() <= MAX_REPORT_TEXT {
        return (text.into_owned(), false);
    }
    let mut cut = MAX_REPORT_TEXT;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let kept = &text[..cut];
    let kept = kept.rfind('\n').map_or(kept, |i| &kept[..=i]);
    (
        format!(
            "{kept}\n[twr: the report is cut here: it is {} bytes, and this shows the first {}. \
             The whole of it is {path} on the hub's machine.]\n",
            bytes.len(),
            kept.len()
        ),
        true,
    )
}

/// The loop folder's files that exist, into `loop.get`'s `detail`: `files` (`goal`, `ledger`,
/// `schema`, `report`), each round's `files` (`diffs`, `prompt`, `answer`, `log`, and
/// `failed_runs`: what each failed run before the last kept, [`failed_runs`]) and each audit
/// run's (`sweep.rules[].audit.files`: `prompt`, `answer`, `log`, `failed_runs`), as absolute
/// paths.
fn add_files(detail: &mut Value) {
    let Some(folder) = detail["folder"].as_str().map(std::path::PathBuf::from) else {
        return;
    };
    let names: Vec<String> = std::fs::read_dir(&folder)
        .map(|d| {
            d.filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    let has = |n: &str| names.iter().any(|x| x == n);
    let path = |n: &str| json!(folder.join(n));
    let mut files = serde_json::Map::new();
    for (key, name) in [
        ("goal", "goal.md"),
        ("task", "task.md"),
        ("plan", "plan.md"),
        ("plan_1", "plan-1.md"),
        ("ledger", "ledger.md"),
        ("schema", "findings.schema.json"),
        ("report", "report.md"),
    ] {
        if has(name) {
            files.insert(key.into(), path(name));
        }
    }
    let mut baselines: Vec<&String> = names
        .iter()
        .filter(|n| n.starts_with("baseline-") && n.ends_with(".patch"))
        .collect();
    baselines.sort();
    if !baselines.is_empty() {
        files.insert(
            "baselines".into(),
            json!(baselines.iter().map(|n| path(n)).collect::<Vec<_>>()),
        );
    }
    detail["files"] = Value::Object(files);
    if let Some(rounds) = detail["rounds"].as_array_mut() {
        for r in rounds {
            let Some(id) = r["id"].as_str().map(str::to_string) else {
                continue;
            };
            let mut diffs: Vec<&String> = names
                .iter()
                .filter(|n| n.starts_with("diff-") && n.ends_with(&format!("-{id}.patch")))
                .collect();
            diffs.sort();
            let mut f = json!({ "diffs": diffs.iter().map(|n| path(n)).collect::<Vec<_>>() });
            for (key, name) in [
                ("prompt", format!("round-{id}.prompt.md")),
                ("answer", format!("round-{id}.answer.json")),
                ("log", format!("round-{id}.log")),
            ] {
                if has(&name) {
                    f[key] = path(&name);
                }
            }
            if let Some(kept) = failed_runs(&names, &format!("round-{id}"), &path) {
                f["failed_runs"] = kept;
            }
            r["files"] = f;
        }
    }
    // An audit run's files, as a round's.
    if let Some(rules) = detail
        .get_mut("sweep")
        .and_then(|s| s.get_mut("rules"))
        .and_then(Value::as_array_mut)
    {
        for r in rules {
            let Some(id) = r["audit"]["id"].as_str().map(str::to_string) else {
                continue;
            };
            let stem = format!("audit-{id}");
            let mut f = json!({});
            for (key, suffix) in [
                ("prompt", "prompt.md"),
                ("answer", "answer.json"),
                ("log", "log"),
            ] {
                let name = format!("{stem}.{suffix}");
                if has(&name) {
                    f[key] = path(&name);
                }
            }
            if let Some(kept) = failed_runs(&names, &stem, &path) {
                f["failed_runs"] = kept;
            }
            r["audit"]["files"] = f;
        }
    }
}

/// The files run stem `stem`'s failed runs kept (`report::failed_run_name`) among the folder's
/// `names`, as `[{run, prompt?, answer?, log?}]` by run number (`path` makes each a path);
/// `None` when none kept any.
fn failed_runs(names: &[String], stem: &str, path: &impl Fn(&str) -> Value) -> Option<Value> {
    let mut runs: BTreeMap<usize, serde_json::Map<String, Value>> = BTreeMap::new();
    let prefix = format!("{stem}.try");
    for n in names {
        let Some((num, suffix)) = n.strip_prefix(&prefix).and_then(|r| r.split_once('.')) else {
            continue;
        };
        let Ok(k) = num.parse::<usize>() else {
            continue;
        };
        let key = match suffix {
            "prompt.md" => "prompt",
            "answer.json" => "answer",
            "log" => "log",
            _ => continue,
        };
        if report::failed_run_name(stem, k, suffix) != *n {
            continue;
        }
        runs.entry(k).or_default().insert(key.into(), path(n));
    }
    (!runs.is_empty()).then(|| {
        Value::Array(
            runs.into_iter()
                .map(|(k, mut m)| {
                    m.insert("run".into(), json!(k));
                    Value::Object(m)
                })
                .collect(),
        )
    })
}

/// `loop.get`'s answer for loop `id` of thread `view`, from its `loop.*` `events`.
fn loop_detail(view: &ThreadView, id: &str, events: &[Event]) -> Value {
    let mine: Vec<&Event> = events
        .iter()
        .filter(|e| match &e.body {
            EventBody::LoopStarted(p) => p.id == id,
            EventBody::LoopPhase(p) => p.id == id,
            EventBody::LoopReviewStarted(p) => p.id == id,
            EventBody::LoopFindings(p) => p.id == id,
            EventBody::LoopTriage(p) => p.id == id,
            EventBody::LoopLedger(p) => p.id == id,
            EventBody::LoopTransition(p) => p.id == id,
            EventBody::LoopControl(p) => p.id == id,
            EventBody::LoopEnded(p) => p.id == id,
            EventBody::LoopPlan(p) => p.id == id,
            EventBody::LoopImplemented(p) => p.id == id,
            EventBody::LoopCommit(p) => p.id == id,
            EventBody::LoopRules(p) => p.id == id,
            EventBody::LoopAuditStarted(p) => p.id == id,
            EventBody::LoopAudit(p) => p.id == id,
            _ => false,
        })
        .collect();
    let revised = mine
        .iter()
        .any(|e| matches!(&e.body, EventBody::LoopPlan(p) if p.revision >= 2));
    let mut plans = Vec::new();
    let mut implemented = Vec::new();
    let mut commit_checks = Vec::new();
    let mut started = Value::Null;
    let mut folder = Value::Null;
    let mut phases = Vec::new();
    let mut rounds: Vec<Value> = Vec::new();
    let mut ledger = Vec::new();
    let mut controls = Vec::new();
    let mut transition = Value::Null;
    let mut ended = Value::Null;
    let mut sweep_mode = Value::Null;
    // `sweep = "runs"`: the rules and their audits; the thread's verdict per rule.
    let mut rules: Option<Vec<Value>> = None;
    let mut verdicts: Option<Vec<twr_core::loops::contract::SweepItem>> = None;
    let round = |rounds: &mut Vec<Value>, r: &str| -> usize {
        match rounds.iter().position(|v| v["id"] == r) {
            Some(i) => i,
            None => {
                rounds.push(json!({ "id": r, "runs": [], "findings": [], "triage": null }));
                rounds.len() - 1
            }
        }
    };
    for e in mine {
        match &e.body {
            EventBody::LoopStarted(p) => {
                folder = json!(p.folder);
                sweep_mode = json!(p.settings.sweep);
                started = json!({
                    "at": e.ts,
                    "kind": p.kind,
                    "profile": p.profile,
                    "settings": p.settings,
                    "settings_from": p.settings_from,
                    "settings_id": p.settings_id,
                    "settings_of": p.settings_of,
                    "overrides": p.overrides,
                    "scope": p.scope,
                    "bases": p.bases,
                    "baseline_digests": p.baseline_digests,
                    "task": p.task,
                    "commit_fixes": p.commit_fixes,
                    "requested_by": p.requested_by,
                    "once": p.once,
                    "baseline": twr_ext(&p.ext)
                        .and_then(|t| t.get(LOOP_START_KEY))
                        .and_then(|s| s.get("baseline"))
                        .cloned(),
                });
            }
            EventBody::LoopPlan(p) => {
                // (The first plan's file is `plan-1.md` once the plan check revised it.)
                let path = match (&p.path, p.revision) {
                    (Some(path), 1) if revised => Some(
                        std::path::Path::new(path)
                            .with_file_name("plan-1.md")
                            .display()
                            .to_string(),
                    ),
                    (path, _) => path.clone(),
                };
                plans.push(json!({
                    "at": e.ts,
                    "revision": p.revision,
                    "contract_risk": p.contract_risk,
                    "reason": p.reason,
                    "path": path,
                }));
            }
            EventBody::LoopImplemented(p) => implemented.push(json!({
                "at": e.ts,
                "status": p.status,
                "gates": p.gates,
                "accepted": twr_core::loops::contract::Implemented {
                    status: p.status,
                    gates: p.gates.clone(),
                }
                .problems()
                .is_empty(),
            })),
            EventBody::LoopCommit(p) => commit_checks.push(json!({
                "at": e.ts,
                "turn": e.turn,
                "commits": p.commits,
                "problems": p.problems,
                "notes": p.notes,
                "passed": p.problems.is_empty(),
            })),
            EventBody::LoopRules(p) => {
                rules = Some(
                    p.rules
                        .iter()
                        .enumerate()
                        .map(|(i, r)| {
                            json!({
                                "name": r.name,
                                "rule": r.rule,
                                "where": r.r#where,
                                "audit": {
                                    "id": twr_core::loops::contract::audit_id(
                                        u32::try_from(i + 1).unwrap_or(u32::MAX)
                                    ),
                                    "status": "pending",
                                    "runs": [],
                                    "failures": [],
                                    "findings": [],
                                },
                            })
                        })
                        .collect(),
                );
            }
            EventBody::LoopAuditStarted(p) => {
                let i = usize::try_from(p.rule).unwrap_or(0).wrapping_sub(1);
                if let Some(a) = rules.as_mut().and_then(|r| r.get_mut(i)) {
                    a["audit"]["status"] = json!("running");
                    a["audit"]["effort"] = json!(p.effort);
                    if let Some(runs) = a["audit"]["runs"].as_array_mut() {
                        runs.push(json!({
                            "at": e.ts,
                            "retry": p.retry,
                            "prompt_digest": p.prompt_digest,
                        }));
                    }
                }
            }
            EventBody::LoopAudit(p) => {
                let i = usize::try_from(p.rule).unwrap_or(0).wrapping_sub(1);
                if let Some(a) = rules.as_mut().and_then(|r| r.get_mut(i)) {
                    let audit = &mut a["audit"];
                    if p.failed {
                        if let Some(f) = audit["failures"].as_array_mut() {
                            f.push(json!(p.reason));
                        }
                        let twice = audit["failures"].as_array().is_some_and(|f| f.len() >= 2);
                        audit["status"] = json!(if twice { "not_run" } else { "failed" });
                    } else {
                        audit["status"] = json!("answered");
                        audit["findings"] = json!(p.findings);
                        audit["answer_path"] = json!(p.answer_path);
                        audit["usage"] = json!(p.usage);
                    }
                }
            }
            EventBody::LoopPhase(p) => {
                if p.sweep.is_some() {
                    verdicts.clone_from(&p.sweep);
                }
                phases.push(json!({
                    "at": e.ts,
                    "phase": p.phase,
                    "goal": p.goal,
                    "sweep": p.sweep,
                    "problems": p.problems,
                }))
            }
            EventBody::LoopReviewStarted(p) => {
                let i = round(&mut rounds, &p.round);
                rounds[i]["tier"] = json!(p.tier);
                rounds[i]["effort"] = json!(p.effort);
                if let Some(runs) = rounds[i]["runs"].as_array_mut() {
                    runs.push(json!({
                        "at": e.ts,
                        "retry": p.retry,
                        "diffs": p.diffs,
                        "prompt_digest": p.prompt_digest,
                    }));
                }
            }
            EventBody::LoopFindings(p) => {
                let i = round(&mut rounds, &p.round);
                if p.failed {
                    rounds[i]["failed"] = json!(true);
                    rounds[i]["reason"] = json!(p.reason);
                } else {
                    rounds[i]["failed"] = json!(false);
                    rounds[i]["findings"] = json!(p.findings);
                    rounds[i]["answer_path"] = json!(p.answer_path);
                    rounds[i]["usage"] = json!(p.usage);
                }
            }
            EventBody::LoopTriage(p) => {
                let i = round(&mut rounds, &p.round);
                rounds[i]["triage"] = json!({
                    "items": p.items,
                    "gates": p.gates,
                    "problems": p.problems,
                });
            }
            EventBody::LoopLedger(p) => ledger.extend(p.entries.iter().map(|e| json!(e))),
            EventBody::LoopTransition(p) => {
                transition = json!({
                    "reason": p.reason,
                    "round": p.round,
                    "verify_skipped": p.verify_skipped,
                    "at": e.ts,
                });
            }
            EventBody::LoopControl(p) => controls.push(json!({
                "at": e.ts,
                "action": p.action,
                "by": p.by,
                "why": p.why,
            })),
            EventBody::LoopEnded(p) => {
                ended = json!({
                    "at": e.ts,
                    "outcome": p.outcome,
                    "report_path": p.report_path,
                    "commits": p.commits,
                    "commit_problem": p.commit_problem,
                    "open_risks": p.open_risks,
                    "reason": p.reason,
                });
            }
            _ => {}
        }
    }
    let running = view.r#loop.as_ref().filter(|l| l.id == id);
    let last = view.last_loop.as_ref().filter(|l| l.id == id);
    // Each rule's audit with the count of its findings, and the thread's verdict on it.
    let rules = rules.map(|mut rules| {
        for r in &mut rules {
            let n = r["audit"]["findings"].as_array().map_or(0, Vec::len);
            r["audit"]["count"] = json!(n);
            let verdict = verdicts
                .iter()
                .flatten()
                .find(|v| r["name"].as_str() == Some(v.rule.as_str()));
            r["verdict"] = json!(verdict);
        }
        rules
    });
    let sweep = json!({
        "mode": sweep_mode,
        "rules": rules,
        "results": verdicts,
    });
    json!({
        "thread": view.id,
        "thread_name": view.name,
        "id": id,
        "kind": running.map(|l| l.kind).or(last.map(|l| l.kind)),
        "running": running.is_some(),
        "state": running,
        "line": running.map(line),
        "last": last,
        "started": started,
        "phases": phases,
        "rounds": rounds,
        "ledger": ledger,
        "transition": transition,
        "sweep": sweep,
        "controls": controls,
        "plans": plans,
        "plan_path": plans
            .last()
            .and_then(|p| p.get("path"))
            .cloned()
            .unwrap_or(Value::Null),
        "implemented": implemented,
        "commit_checks": commit_checks,
        "ended": ended,
        "folder": folder,
        "report_path": ended.get("report_path").cloned().unwrap_or(Value::Null),
        // What it leaves unfixed: so far while it runs, as its end says once it ended.
        "open_risks": running
            .map(|l| &l.open_risks)
            .or(last.map(|l| &l.open_risks))
            .map_or_else(
                || ended.get("open_risks").cloned().unwrap_or_else(|| json!([])),
                |r| json!(r),
            ),
        "outcome": ended
            .get("outcome")
            .cloned()
            .or_else(|| last.map(|l| json!(l.outcome)))
            .unwrap_or(Value::Null),
    })
}

// ---------------------------------------------------------------------------------------------
// Under the core lock
// ---------------------------------------------------------------------------------------------

impl Core {
    /// Folds `ev` into [`LoopsState`] (live and on replay): the saved settings, and the open
    /// setup cards (a raise by the hub marked `loop_setup` on a worker thread opens or
    /// replaces one, a resolution closes it, and a deleted thread's go with it, as the
    /// attention stack drops them).
    pub(super) fn track_loops(&mut self, ev: &Event) {
        self.loops.saved.apply(ev);
        match &ev.body {
            EventBody::AttentionRaised(p)
                if ev.source == Source::Hub
                    && ev.thread != HUB_THREAD
                    && is_loop_setup_card(&p.ext) =>
            {
                if let Some(setup) = setup_of(&p.ext) {
                    self.loops.cards.insert(
                        p.attn_id.clone(),
                        SetupCard {
                            thread: ev.thread.clone(),
                            setup,
                            start: start_of(&p.ext),
                        },
                    );
                }
            }
            EventBody::AttentionRaised(p)
                if ev.source == Source::Hub
                    && ev.thread != HUB_THREAD
                    && is_loop_stuck_item(&p.ext) =>
            {
                self.loops
                    .stuck
                    .insert(p.attn_id.clone(), ev.thread.clone());
            }
            EventBody::AttentionResolved(p) => {
                if let Some(card) = self.loops.cards.remove(&p.attn_id) {
                    let runs = p
                        .answer
                        .as_ref()
                        .is_some_and(|a| [START, RUN_WITHOUT].contains(&a.decision.as_str()));
                    if !runs {
                        self.queue_unset_loop_notice(ev, &card.thread);
                    }
                }
                self.loops.stuck.remove(&p.attn_id);
            }
            EventBody::ThreadDeleted(_) => {
                self.loops.cards.retain(|_, c| c.thread != ev.thread);
                self.loops.stuck.retain(|_, t| *t != ev.thread);
                self.loops.asks.remove(&ev.thread);
                self.loops.consumed.remove(&ev.thread);
                self.loop_runs.cancel(&ev.thread, "its thread was deleted");
            }
            // The turns a loop's prompts start (`hub::loops::driver`).
            EventBody::TurnStarted(p) => {
                if let (Some((loop_id, step)), Some(turn)) =
                    (prompts::parse_marker(&p.prompt), ev.turn)
                {
                    self.loops.asks.insert(
                        ev.thread.clone(),
                        Ask {
                            loop_id,
                            step,
                            turn,
                        },
                    );
                }
            }
            _ => {}
        }
        // The turn a loop's step took: the turn its facts are stamped with.
        if let (true, Some(turn)) = (ev.kind().starts_with("loop."), ev.turn) {
            let c = self.loops.consumed.entry(ev.thread.clone()).or_default();
            *c = (*c).max(turn);
        }
        // A loop that ended (stopped, its thread stopped or parked, or at its end): its review
        // run goes with it.
        if matches!(ev.body, EventBody::LoopEnded(_)) {
            self.loop_runs.cancel(&ev.thread, "the loop ended");
        }
    }

    /// Thread `thread`'s open setup card, if it has one: its attention id and card.
    pub(super) fn setup_card_of(&self, thread: &str) -> Option<(String, SetupCard)> {
        self.loops
            .cards
            .iter()
            .find(|(a, c)| c.thread == thread && self.attention.get(a).is_some())
            .map(|(a, c)| (a.clone(), c.clone()))
    }

    /// Setup card `attn_id` while it is open at `revision`: `not_found` for no card,
    /// `conflict` when it is closed or was raised again since.
    fn open_setup_card(&self, attn_id: &str, revision: u64) -> Result<SetupCard, RpcError> {
        let item = self.open_item(attn_id)?;
        let card = self
            .loops
            .cards
            .get(attn_id)
            .cloned()
            .ok_or_else(|| rpc(codes::NOT_FOUND, format!("{attn_id} is no loop setup card")))?;
        if item.revision != revision {
            return Err(rpc(
                codes::CONFLICT,
                format!(
                    "the setup card changed; look again: {attn_id} was raised again since \
                     revision {revision} (it is {attn_id}@{})",
                    item.revision
                ),
            ));
        }
        Ok(card)
    }

    /// The project `project` names for saved settings (`None`: the workspace's): a configured
    /// project, or one a thread was made for; `not_found` otherwise.
    fn loop_project(&self, hub: &Inner, project: Option<&str>) -> Result<Option<String>, RpcError> {
        let Some(p) = project.map(str::trim).filter(|p| !p.is_empty()) else {
            return Ok(None);
        };
        let known = hub.config.projects.contains_key(p)
            || self.loops.saved.projects.contains_key(p)
            || self
                .registry
                .list()
                .into_iter()
                .any(|v| v.project.as_deref() == Some(p));
        if !known {
            return Err(rpc(
                codes::NOT_FOUND,
                format!("no project {p:?}: name a configured project or one a thread works in"),
            ));
        }
        Ok(Some(p.to_string()))
    }

    /// Whether thread `id` may run a loop now (see the module docs), with the precise refusal
    /// when it may not.
    pub(super) fn loop_eligible(&self, id: &str) -> Result<(), RpcError> {
        if self.shutting_down {
            return Err(rpc(codes::CONFLICT, "hub is shutting down"));
        }
        let v = self.view(id)?;
        let name = &v.name;
        if v.is_orchestrator() {
            return Err(rpc(
                codes::BAD_REQUEST,
                format!("{name} is the orchestrator: a loop runs in a worker thread"),
            ));
        }
        self.refuse_deleting(id)?;
        if v.parked {
            return Err(rpc(
                codes::CONFLICT,
                format!("{name} is parked: resume it first (`twr resume {name}`)"),
            ));
        }
        if v.stopped && self.stopped_by_someone(id) {
            return Err(rpc(
                codes::CONFLICT,
                format!("{name} is stopped: send it a message to start it again first"),
            ));
        }
        if v.worktree.is_none() {
            return Err(rpc(
                codes::UNSUPPORTED,
                format!("{name} has no git workspace to diff"),
            ));
        }
        if let Some(e) = mode_refusal(name, &v.runtime, &v.mode) {
            return Err(e);
        }
        if let Some(l) = &v.r#loop {
            return Err(rpc(
                codes::CONFLICT,
                format!(
                    "{name} already runs a {} loop ({}): a thread runs one loop at a time; stop \
                     it first",
                    l.kind.as_str(),
                    line(l)
                ),
            ));
        }
        Ok(())
    }

    /// Whether thread `id`, which counts as stopped, was stopped by someone: not only by the
    /// hub's own shutdown (`ThreadView::stopped_by_hub`, from `thread.stopped`
    /// `ext.twr.reason`), after which a thread counts as stopped too, yet goes on (and so does
    /// its loop) as soon as it is sent something. Clients read the same field to offer a loop
    /// only where this does not refuse it.
    fn stopped_by_someone(&self, id: &str) -> bool {
        self.registry
            .get(id)
            .is_none_or(|v| v.stopped && !v.stopped_by_hub)
    }

    /// `loop.request`'s decision for eligible thread `id` (module docs): start on saved
    /// settings, or raise the setup card.
    #[allow(clippy::too_many_arguments)]
    fn decide_loop(
        &mut self,
        hub: &Arc<Inner>,
        id: &str,
        kind: LoopKind,
        req: &LoopRequest,
        from: StartFrom,
        caller: &Caller,
    ) -> Result<Value, RpcError> {
        let view = self.view(id)?.clone();
        let config = &hub.config.loops;
        let avail = availability(hub, &self.accounts, Some(&view));
        let saved = self
            .loops
            .saved
            .for_project(view.project.as_deref())
            .map(|(s, of)| (s.clone(), of));
        // The user's overrides apply to one run: checked now, whatever comes next.
        let overrides = req.overrides.clone();
        // (Before the first save, the reviewer is picked for the implementer they leave.)
        let run = match &saved {
            Some((s, _)) => overrides.apply(&s.settings, kind),
            None => LoopSettings::first_card_for(config, &avail, &overrides, kind),
        }
        .map_err(|e| rpc(codes::BAD_REQUEST, e))?;
        let user = !caller.is_orchestrator();
        // On a hub notice (a fired watch), the orchestrator never reviews a thread again before
        // it has done more work: a review whose report fired a standing review rule (one that
        // fixed findings fires repeating watches, for rules like "send each finished branch
        // on") would otherwise review that review, round after round. A turn the user's
        // message started ("review it again") goes, as the user's own request does.
        if !user && kind == LoopKind::Review && self.orch_in_notice_turn() {
            if let Some(last) = view
                .last_loop
                .as_ref()
                .filter(|l| l.kind == LoopKind::Review)
                // One that reviewed to its end: a stopped or failed one reviewed nothing.
                .filter(|l| {
                    !matches!(
                        l.outcome,
                        twr_core::loops::Outcome::Stopped | twr_core::loops::Outcome::Failed
                    )
                })
            {
                if last.ended_turn.is_some_and(|t| view.turns <= t) {
                    return Err(rpc(
                        codes::CONFLICT,
                        format!(
                            "{}'s work was reviewed and it has done nothing since: on a \
                             notice, a new review needs new work; the user can still ask for one",
                            view.name
                        ),
                    ));
                }
            }
        }
        // The orchestrator starts a loop only on the user's saved settings as they are: an
        // override of its that changes any of them raises the card; one that names what is
        // saved changes nothing, and is not recorded as this run's.
        let overrides = match &saved {
            Some((s, _)) if !user && run == s.settings => Overrides::default(),
            _ => overrides,
        };
        let why = match &saved {
            None => Some(SetupWhy::FirstRun),
            Some(_) if req.setup => Some(SetupWhy::Asked),
            Some((s, _)) => {
                let problems = validate_run(&s.settings, &avail, config, req.once);
                if problems.iter().any(|p| p.kind == ProblemKind::OtherRuntime) {
                    Some(SetupWhy::OtherRuntime)
                } else if !problems.is_empty() {
                    Some(SetupWhy::NoLongerHolds)
                } else if !user && !overrides.is_empty() {
                    Some(SetupWhy::Overrides)
                } else {
                    None
                }
            }
        };
        // Trimmed as a message is: a file's path that ends the task stays exact.
        let task = req
            .task
            .as_deref()
            .map(twr_core::upload::trim_message)
            .filter(|t| !t.is_empty())
            .map(str::to_string);
        // The orchestrator never starts a loop over a card the thread has open, nor raises it
        // again: the card is the user's, as they may have changed it. Its request is told
        // about that card, and, when the card asks for other work than this request (another
        // kind, a single pass or a whole loop, another scope than the request's, resolved as
        // its start would be when it names none, a task the request names otherwise), what
        // the card would start instead (`other`), since answering it starts that.
        if !user {
            if let Some((attn_id, card)) = self.setup_card_of(id) {
                if from.baseline_digests != card.setup.baseline_digests {
                    drop_from(hub, &from);
                }
                let s = &card.setup;
                let other = s.kind != kind
                    || s.once != req.once
                    || s.scope != from.scope
                    || task.as_ref().is_some_and(|t| s.task.as_ref() != Some(t));
                let revision = self.attention.get(&attn_id).map(|i| i.revision);
                let mut out = json!({
                    "status": "needs_setup",
                    "thread": id,
                    "thread_name": view.name,
                    "attn_id": attn_id,
                    "revision": revision,
                    "why": s.why,
                    "existing": true,
                });
                if other {
                    out["other"] = json!({
                        "kind": s.kind.as_str(),
                        "once": s.once,
                        "scope": s.scope.as_ref().map(ToString::to_string),
                        "task": s.task,
                    });
                }
                return Ok(out);
            }
        }
        // A card that holds a task (an implementation loop's, sent from the message box, its
        // files too) is never replaced by a request for other work, the user's own included:
        // the task would be lost with it. Answering or cancelling the card comes first.
        if user {
            if let Some((_, card)) = self.setup_card_of(id) {
                let s = &card.setup;
                let held = s.task.as_ref().filter(|t| !t.is_empty());
                if held.is_some() && (s.kind != kind || s.once != req.once || task.as_ref() != held)
                {
                    if from.baseline_digests != s.baseline_digests {
                        drop_from(hub, &from);
                    }
                    return Err(rpc(
                        codes::CONFLICT,
                        format!(
                            "{}'s loop setup card holds an implementation task: start it, run it \
                             without a loop, or cancel it first",
                            view.name
                        ),
                    ));
                }
            }
        }
        let Some(why) = why else {
            // Saved settings that hold: the run's own overrides must hold too.
            let problems = validate_run(&run, &avail, config, req.once);
            if !problems.is_empty() {
                return Err(rpc(
                    codes::BAD_REQUEST,
                    format!(
                        "this run's settings do not hold: {}",
                        problem_words(&problems)
                    ),
                ));
            }
            let (saved, of) = saved.ok_or_else(|| internal("no saved settings"))?;
            let run_settings = run.clone();
            let mut batch = Batch::default();
            // A card the thread still has (asked for before, never answered) goes: this
            // start supersedes it (and its kept baseline, unless it is this start's).
            let superseded = self.setup_card_of(id).map(|(attn, card)| {
                batch.push(
                    id,
                    None,
                    caller.source(),
                    resolved(&attn, ResolvedBy::User, Some(CANCEL)),
                );
                card
            });
            if let Some(card) = superseded
                .as_ref()
                .filter(|c| c.setup.baseline_digests != from.baseline_digests)
            {
                drop_baseline(hub, card);
            }
            let (rest, model) = self.stage_start(
                hub,
                &mut batch,
                &view,
                kind,
                run,
                Origin {
                    from: SettingsSource::Saved,
                    id: saved.id.clone(),
                    of: Some(of),
                    overrides,
                    task,
                    requested_by: requester(caller),
                    once: req.once,
                },
                from,
                caller,
            )?;
            self.append_batch(hub, batch).map_err(append_err)?;
            self.after_start(hub, id, rest, model);
            return Ok(json!({
                "status": "started",
                "thread": id,
                "thread_name": view.name,
                "loop": self.loop_json(id),
                "settings": run_settings,
                "settings_of": match of {
                    SettingsOf::Project => view.project.clone(),
                    SettingsOf::Workspace => None,
                },
            }));
        };
        // The card: saved settings (or, the first time, the first card's with the overrides
        // in them) with what is missing replaced; this run's overrides beside them.
        let run_reviewer = run.reviewer.runtime.clone();
        let (shown, card_overrides) = match &saved {
            Some((s, _)) => (s.settings.clone(), overrides),
            None => (run, Overrides::default()),
        };
        let mut proposal = propose_run(&shown, &avail, config, req.once);
        // This run's own reviewer (an override) whose review runs would fail where the loop runs
        // (Codex's sandbox): said too, as for the saved one.
        if let Some(w) = avail
            .runtime(&run_reviewer)
            .and_then(|r| r.review_warning.clone())
            .filter(|w| !proposal.warnings.contains(w))
        {
            proposal.warnings.push(w);
        }
        let setup = LoopSetup {
            kind,
            first_run: saved.is_none(),
            why,
            profile: config.profile(&proposal.settings.profile),
            settings: proposal.settings,
            save_for: match &saved {
                Some((_, SettingsOf::Project)) => SaveFor::Project,
                _ => SaveFor::All,
            },
            project: view.project.clone(),
            scope: from.scope.clone(),
            scope_summary: from.summary.clone(),
            bases: from.bases,
            baseline_digests: from.baseline_digests,
            task,
            overrides: card_overrides,
            requested_by: if user {
                ControlBy::User
            } else {
                ControlBy::Orchestrator
            },
            once: req.once,
            warnings: proposal.warnings,
            problems: proposal
                .problems
                .iter()
                .map(|p| p.message.clone())
                .collect(),
            held_prompt: None,
            // (Set where the card is raised.)
            no_workers: false,
        };
        // (A card raised again over another baseline: the one it kept goes.)
        let replaced = self
            .setup_card_of(id)
            .map(|(_, c)| c)
            .filter(|c| c.setup.baseline_digests != setup.baseline_digests);
        let (attn_id, revision) = self.raise_setup_card(hub, &view, setup, &from.facts)?;
        if let Some(c) = replaced {
            drop_baseline(hub, &c);
        }
        Ok(json!({
            "status": "needs_setup",
            "thread": id,
            "thread_name": view.name,
            "attn_id": attn_id,
            "revision": revision,
            "why": why,
        }))
    }

    /// Raises `setup` as the setup card of thread `view` (`facts`: what git said beyond it):
    /// again, under the same id and as a new revision, when the thread has one open. A card
    /// that holds a task has the option [`RUN_WITHOUT`] between [`START`] and [`CANCEL`].
    /// Returns its id and revision.
    fn raise_setup_card(
        &mut self,
        hub: &Inner,
        view: &ThreadView,
        setup: LoopSetup,
        facts: &StartFacts,
    ) -> Result<(String, u64), RpcError> {
        let attn_id = self.setup_card_of(&view.id).map_or_else(new_id, |(a, _)| a);
        let mut setup = setup;
        let avail = availability(hub, &self.accounts, Some(view));
        setup.no_workers = !twr_core::loops::settings::workers_apply(&setup.settings, &avail);
        let summary = card_text(&view.name, &setup, view);
        let options = card_options(&setup);
        let ext = twr_ext_map(json!({ LOOP_SETUP_KEY: setup, LOOP_START_KEY: facts }));
        self.append(
            hub,
            &view.id,
            None,
            Source::Hub,
            EventBody::AttentionRaised(AttentionRaised {
                attn_id: attn_id.clone(),
                reason: AttentionReason::Review,
                summary,
                options,
                ext,
                ..Default::default()
            }),
        )
        .map_err(append_err)?;
        let revision = self
            .attention
            .get(&attn_id)
            .map(|i| i.revision)
            .unwrap_or_default();
        Ok((attn_id, revision))
    }

    /// Stages a loop's start into `batch` (module docs): a `thread.model_changed` of the
    /// caller's when a named implementer on the thread's runtime runs another model or effort,
    /// then `loop.started`, the records [`LoopState::start`] returns and the scope turn's
    /// prompt ([`Core::stage`]). Returns what follows once the batch committed, and whether
    /// the thread's settings changed.
    #[allow(clippy::too_many_arguments)]
    fn stage_start(
        &mut self,
        hub: &Arc<Inner>,
        batch: &mut Batch,
        view: &ThreadView,
        kind: LoopKind,
        settings: LoopSettings,
        origin: Origin,
        from: StartFrom,
        caller: &Caller,
    ) -> Result<(driver::Staged, bool), RpcError> {
        let config = &hub.config.loops;
        let profile = config.profile(&settings.profile).ok_or_else(|| {
            rpc(
                codes::CONFLICT,
                format!("there is no profile {:?} any more", settings.profile),
            )
        })?;
        let mut model = false;
        if let Some(m) = settings
            .implementer
            .as_ref()
            .filter(|m| m.runtime == view.runtime)
        {
            let other_model = view.model.as_deref() != Some(m.model.as_str());
            let other_effort = m.effort.is_some() && m.effort != view.effort;
            if other_model || other_effort {
                let req = ModelRequest {
                    model: Some(&m.model),
                    effort: m.effort.as_deref(),
                    ..Default::default()
                };
                let change = self.model_change(hub, &view.id, &req, None, caller)?;
                if let Some(ev) = change.event {
                    batch.push(&view.id, None, caller.source(), ev);
                    model = true;
                }
            }
        }
        let id = new_id();
        let folder = hub
            .db_path
            .parent()
            .map(|d| d.join("loops").join(&id).to_string_lossy().into_owned());
        // A review loop under `match` commits its fixes when the thread had been committing
        // its work: decided now, and recorded.
        let commit_fixes = kind == LoopKind::Review
            && settings
                .review_commit
                .commits_fixes(from.facts.own_commits, from.facts.clean);
        if kind == LoopKind::Implement {
            place_baseline(hub, &from, folder.as_deref());
        }
        // On a remote box, the thread and the reviewer read the box's copy of the folder.
        let mut facts = from.facts.clone();
        facts.box_folder = place::Place::loops_dir(hub, &view.box_name)
            .map(|d| d.join(&id).to_string_lossy().into_owned());
        let started = LoopStarted {
            id,
            kind,
            profile,
            max_rounds_per_tier: config.max_rounds_per_tier,
            settings,
            settings_from: origin.from,
            settings_id: origin.id,
            settings_of: origin.of,
            overrides: origin.overrides,
            scope: from.scope,
            bases: from.bases,
            baseline_digests: from.baseline_digests,
            task: origin.task,
            commit_fixes,
            requested_by: origin.requested_by,
            once: origin.once,
            folder,
            ext: twr_ext_map(json!({ LOOP_START_KEY: facts })),
            ..Default::default()
        };
        let (state, actions) = LoopState::start(&started).map_err(start_err)?;
        let log = report::LoopLog {
            started: Some(started.clone()),
            ..Default::default()
        };
        batch.push(
            &view.id,
            None,
            Source::Hub,
            EventBody::LoopStarted(Box::new(started)),
        );
        let staged = self.stage(hub, batch, &view.id, &state, actions, None, None, Some(log));
        Ok((staged, model))
    }

    /// What follows a committed start: the thread's new model applied (a restart of its
    /// runtime once it is free, `hub::restart`), then the scope turn's prompt dispatched. A
    /// start is the user's (their request, or their answer to the card), so it lets the
    /// prompt go though a crash held the thread's queue, as the user's own message would.
    fn after_start(&mut self, hub: &Arc<Inner>, thread: &str, staged: driver::Staged, model: bool) {
        self.release_queue(thread);
        if model {
            let mut dispatch_error = None;
            self.apply_settings(hub, thread, &mut dispatch_error);
            if let Some(e) = dispatch_error {
                tracing::warn!(%thread, error = %e, "applying a loop's implementer failed");
            }
        }
        self.after_loop_batch(hub, thread, staged);
    }

    /// The running loop of `thread` as `loop.request` answers it.
    fn loop_json(&self, thread: &str) -> Value {
        match self.registry.get(thread).and_then(|v| v.r#loop.as_ref()) {
            Some(l) => {
                let mut j = json!(l);
                j["line"] = json!(line(l));
                j["thread"] = json!(thread);
                j
            }
            None => Value::Null,
        }
    }

    /// Answers setup card `item` (`card`) with `response` (see the module docs): only the
    /// user; [`START`] starts and saves, in one batch; [`RUN_WITHOUT`] (a card that holds a
    /// task) sends the task to the thread as an ordinary prompt of the user's, saving nothing,
    /// in the batch of the card's resolution; [`CANCEL`], or a dismissal, closes it (a task it
    /// held is dropped).
    pub(super) fn answer_loop_card(
        &mut self,
        hub: &Arc<Inner>,
        item: &AttentionItem,
        card: &SetupCard,
        response: Response,
        caller: &Caller,
    ) -> Result<Event, RpcError> {
        let attn_id = item.attn_id.as_str();
        if caller.is_orchestrator() {
            return Err(rpc(
                codes::RELAY_FORBIDDEN,
                format!(
                    "{attn_id} is a loop's setup card: only the user answers it ({START} or \
                     {CANCEL}); tell the user it is waiting for them"
                ),
            ));
        }
        let decision = match response {
            Response::Dismiss => CANCEL.to_string(),
            r => super::attention::answer_of(r, item, attn_id)?.decision,
        };
        let decision = decision.trim().to_ascii_lowercase();
        let held = card
            .setup
            .task
            .clone()
            .filter(|_| card.setup.kind == LoopKind::Implement);
        let start = match decision.as_str() {
            START | "start" => true,
            RUN_WITHOUT | "without" if held.is_some() => {
                return self.run_without_loop(hub, attn_id, card, held.unwrap_or_default(), caller)
            }
            CANCEL | "dismiss" => false,
            other => {
                return Err(rpc(
                    codes::BAD_REQUEST,
                    format!(
                        "{other:?} is no option of {attn_id}: {}",
                        card_options(&card.setup).join(", ")
                    ),
                ))
            }
        };
        let thread = card.thread.clone();
        if !start {
            let turn = self.registry.get(&thread).and_then(|v| v.current_turn);
            let ev = self
                .append(
                    hub,
                    &thread,
                    turn,
                    caller.source(),
                    resolved(attn_id, ResolvedBy::User, Some(CANCEL)),
                )
                .map_err(append_err)?;
            drop_baseline(hub, card);
            return Ok(ev);
        }
        // A paired device starts loops and saves their settings with `operate`.
        hub.require_scope(caller, "start a loop and save its settings", "operate")?;
        self.loop_eligible(&thread)?;
        let setup = &card.setup;
        if !setup.problems.is_empty() {
            return Err(rpc(
                codes::CONFLICT,
                format!(
                    "{attn_id} can't start as it is: {}; change it first (loop.setup.update)",
                    setup.problems.join("; ")
                ),
            ));
        }
        let view = self.view(&thread)?.clone();
        let config = &hub.config.loops;
        let avail = availability(hub, &self.accounts, Some(&view));
        let problems = validate_run(&setup.settings, &avail, config, setup.once);
        if !problems.is_empty() {
            return Err(rpc(
                codes::CONFLICT,
                format!(
                    "the settings on {attn_id} no longer hold: {}; change them first \
                     (loop.setup.update)",
                    problem_words(&problems)
                ),
            ));
        }
        let run = setup
            .overrides
            .apply(&setup.settings, setup.kind)
            .map_err(|e| rpc(codes::BAD_REQUEST, e))?;
        let problems = validate_run(&run, &avail, config, setup.once);
        if !problems.is_empty() {
            return Err(rpc(
                codes::CONFLICT,
                format!(
                    "this run's settings no longer hold: {}",
                    problem_words(&problems)
                ),
            ));
        }
        let project = match setup.save_for {
            SaveFor::All => None,
            SaveFor::Project => Some(setup.project.clone().ok_or_else(|| {
                rpc(
                    codes::BAD_REQUEST,
                    format!("{} has no project to save settings for", view.name),
                )
            })?),
        };
        let mut batch = Batch::default();
        let answered = batch.push(
            &thread,
            view.current_turn,
            caller.source(),
            resolved(attn_id, ResolvedBy::User, Some(START)),
        );
        batch.push(
            HUB_THREAD,
            None,
            caller.source(),
            EventBody::LoopSettingsSaved(Box::new(LoopSettingsSaved {
                id: new_id(),
                project,
                settings: setup.settings.clone(),
                by: SavedBy::User,
                from: SavedFrom::SetupItem,
                ..Default::default()
            })),
        );
        let (rest, model) = self.stage_start(
            hub,
            &mut batch,
            &view,
            setup.kind,
            run,
            Origin {
                from: SettingsSource::SetupItem,
                id: attn_id.to_string(),
                of: None,
                overrides: setup.overrides.clone(),
                task: setup.task.clone(),
                requested_by: setup.requested_by,
                once: setup.once,
            },
            StartFrom::card(card),
            caller,
        )?;
        let done = self.append_batch(hub, batch).map_err(append_err)?;
        self.after_start(hub, &thread, rest, model);
        done.events
            .get(answered)
            .cloned()
            .ok_or_else(|| internal("the answer was not recorded"))
    }

    /// [`RUN_WITHOUT`] on setup card `attn_id` (`card`), which holds `task`: the card's
    /// resolution and the task, queued as the user's own prompt to the thread (as `send`
    /// queues one), in one batch; then the thread's queue is dispatched. Nothing is saved and
    /// no loop starts.
    fn run_without_loop(
        &mut self,
        hub: &Arc<Inner>,
        attn_id: &str,
        card: &SetupCard,
        task: String,
        caller: &Caller,
    ) -> Result<Event, RpcError> {
        hub.require_scope(caller, "send a thread a prompt", "operate")?;
        let thread = card.thread.clone();
        let turn = self.registry.get(&thread).and_then(|v| v.current_turn);
        let mut batch = Batch::default();
        let answered = batch.push(
            &thread,
            turn,
            caller.source(),
            resolved(attn_id, ResolvedBy::User, Some(RUN_WITHOUT)),
        );
        self.push_prompt(
            &mut batch,
            &thread,
            &task,
            caller.from(),
            caller.source(),
            None,
        )?;
        if let Some(p) = batch.prompts.last_mut() {
            p.user_send = true;
        }
        let done = self.append_batch(hub, batch).map_err(append_err)?;
        drop_baseline(hub, card);
        if let Err(e) = self.try_dispatch(hub, &thread) {
            tracing::warn!(%thread, error = %format!("{e:#}"), "dispatching a held task failed");
        }
        done.events
            .get(answered)
            .cloned()
            .ok_or_else(|| internal("the answer was not recorded"))
    }

    /// What closes with thread `thread` when it is stopped, parked or deleted (`what`: how,
    /// for the record): its running loop ends `stopped` (`loop.ended`, which cancels its review
    /// run), and its open setup card and stuck item are resolved (`by: thread_stopped`). Recorded in the batch of the thread's own
    /// event, before it (`hub::closing`, `hub::delete`).
    pub(super) fn loop_closing(&self, thread: &str, what: &str) -> Vec<EventBody> {
        let mut out = Vec::new();
        let Some(view) = self.registry.get(thread) else {
            return out;
        };
        if let Some(l) = view.r#loop.as_ref().filter(|l| !l.ended) {
            out.push(EventBody::LoopEnded(LoopEnded {
                id: l.id.clone(),
                outcome: twr_core::loops::Outcome::Stopped,
                reason: Some(format!("{} was {what}", view.name)),
                open_risks: l.open_risks.clone(),
                ..Default::default()
            }));
        }
        let mut cards: Vec<&String> = self
            .loops
            .cards
            .iter()
            .filter(|(a, c)| c.thread == thread && self.attention.get(a).is_some())
            .map(|(a, _)| a)
            .chain(
                self.loops
                    .stuck
                    .iter()
                    .filter(|(a, t)| *t == thread && self.attention.get(a).is_some())
                    .map(|(a, _)| a),
            )
            .collect();
        cards.sort();
        for a in cards {
            out.push(resolved(a, ResolvedBy::ThreadStopped, None));
        }
        out
    }

    /// Whether `attn_id` is an open setup card.
    pub(super) fn loop_card(&self, attn_id: &str) -> bool {
        self.loops.cards.contains_key(attn_id)
    }

    /// Whether `attn_id` is an open stuck loop's item.
    pub(super) fn loop_stuck(&self, attn_id: &str) -> bool {
        self.loops.stuck.contains_key(attn_id)
    }

    /// Answers stuck item `item` of thread `thread` with `response` (module docs): only the
    /// user; `resume` or `stop` controls the loop in the batch of the item's resolution, a
    /// dismissal only closes it (the loop stays paused).
    pub(super) fn answer_stuck_item(
        &mut self,
        hub: &Arc<Inner>,
        item: &AttentionItem,
        thread: &str,
        response: Response,
        caller: &Caller,
    ) -> Result<Event, RpcError> {
        let attn_id = item.attn_id.as_str();
        if caller.is_orchestrator() {
            return Err(rpc(
                codes::RELAY_FORBIDDEN,
                format!(
                    "{attn_id} is a stuck loop's item: only the user answers it ({LOOP_STUCK_RESUME} \
                     or {LOOP_STUCK_STOP}); tell the user it is waiting for them"
                ),
            ));
        }
        let decision = match response {
            Response::Dismiss => "dismiss".to_string(),
            r => super::attention::answer_of(r, item, attn_id)?.decision,
        };
        let action = match decision.trim().to_ascii_lowercase().as_str() {
            LOOP_STUCK_RESUME => Some(ControlAction::Resume),
            LOOP_STUCK_STOP => Some(ControlAction::Stop),
            "dismiss" | "cancel" => None,
            other => {
                return Err(rpc(
                    codes::BAD_REQUEST,
                    format!(
                        "{other:?} is no option of {attn_id}: {LOOP_STUCK_RESUME} or \
                         {LOOP_STUCK_STOP}"
                    ),
                ))
            }
        };
        if action.is_some() {
            hub.require_scope(caller, "control a loop", "operate")?;
        }
        let mut batch = Batch::default();
        let answered = batch.push(
            thread,
            None,
            caller.source(),
            resolved(
                attn_id,
                ResolvedBy::User,
                Some(action.map_or("dismiss", |a| a.as_str())),
            ),
        );
        let mut staged = driver::Staged::default();
        if let (Some(action), Some(mut state)) = (action, self.loop_state(thread)) {
            match state.step(
                Input::Control {
                    action,
                    by: ControlBy::User,
                },
                Utc::now(),
            ) {
                Ok(actions) => {
                    staged = self.stage(
                        hub,
                        &mut batch,
                        thread,
                        &state,
                        actions,
                        None,
                        Some(caller.source()),
                        None,
                    );
                }
                Err(e) => {
                    tracing::info!(%thread, error = %e, "a stuck item's answer controls nothing now")
                }
            }
        }
        let done = self.append_batch(hub, batch).map_err(append_err)?;
        if action == Some(ControlAction::Resume) {
            self.release_queue(thread);
        }
        self.after_loop_batch(hub, thread, staged);
        done.events
            .get(answered)
            .cloned()
            .ok_or_else(|| internal("the answer was not recorded"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The card's text reads as rows a generic client shows whole.
    #[test]
    fn a_long_report_is_cut_at_a_line() {
        let short = "# Report\n\nshort\n";
        assert_eq!(
            report_text(short.as_bytes(), "/r.md"),
            (short.to_string(), false)
        );
        let line = "x".repeat(99) + "\n";
        let long = line.repeat(MAX_REPORT_TEXT / 100 + 10);
        let (text, cut) = report_text(long.as_bytes(), "/r.md");
        assert!(cut);
        assert!(text.len() < MAX_REPORT_TEXT + 300, "{}", text.len());
        let (body, marker) = text.split_once("\n[twr: the report is cut here").unwrap();
        assert!(body.ends_with('\n') && body.lines().all(|l| l.len() == 99));
        assert!(
            marker.contains(&format!("it is {} bytes", long.len())),
            "{marker}"
        );
        assert!(marker.contains("/r.md on the hub's machine"), "{marker}");
    }

    #[test]
    fn a_card_reads_well() {
        let config = twr_core::loops::config::LoopsConfig::default();
        let settings = LoopSettings::first_card(&config);
        let view = ThreadView {
            name: "api".into(),
            runtime: "claude-code".into(),
            model: Some("claude-opus-5-5".into()),
            effort: Some("high".into()),
            ..ThreadView::new("t1")
        };
        let setup = LoopSetup {
            first_run: true,
            profile: config.profile(&settings.profile),
            settings,
            scope: Some(Scope::Branch),
            scope_summary: Some("branch · 7 commits, 23 files".into()),
            overrides: Overrides {
                profile: Some("low".into()),
                ..Default::default()
            },
            warnings: vec!["codex isn't installed".into()],
            ..Default::default()
        };
        let text = card_text("api", &setup, &view);
        assert_eq!(
            text,
            "api: review loop setup (first run: choose its models). Start and save these \
             settings?\n\
             Profile      high · medium tier, then xhigh tier · sweep · 5 verify\n\
             Scope        branch · 7 commits, 23 files\n\
             Implementer  claude-code · claude-opus-5-5 · high (the thread's own)\n\
             Workers      claude-opus-5-6 · high\n\
             Reviewer     codex · gpt-6.3-astra · medium → xhigh\n\
             This run     profile low\n\
             Save for     all projects\n\
             Warning: codex isn't installed"
        );
    }

    #[test]
    fn kinds_and_shapes() {
        assert_eq!(parse_kind("review").unwrap(), LoopKind::Review);
        assert_eq!(parse_kind("implement").unwrap(), LoopKind::Implement);
        assert_eq!(parse_kind("x").unwrap_err().code, codes::BAD_REQUEST);
        let ok = LoopSettings::first_card(&Default::default());
        check_shape(&ok).unwrap();
        let mut runs = ok.clone();
        runs.sweep = twr_core::loops::config::SweepMode::Runs;
        check_shape(&runs).unwrap();
        let mut bad = ok;
        bad.reviewer.model = String::new();
        assert!(check_shape(&bad)
            .unwrap_err()
            .message
            .starts_with("reviewer"));
    }
}

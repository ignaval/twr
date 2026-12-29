//! Codex adapter. Tier: headless (`codex app-server --stdio`, JSON-RPC over stdin/stdout).
//!
//! `codex exec --json` has no approval channel, so twr drives the app server.
//! Verified against Codex 0.155.1. The binary is `codex` on `PATH` unless [`BIN_ENV`] (or
//! [`CodexAdapter::with_bin`]) names another one.
//!
//! Session: `initialize` → `initialized` → `thread/start` (or `thread/resume{threadId}`), then
//! one `turn/start` per prompt. The session id is the Codex thread id. See [`translate`] for
//! the wire facts and the event mapping:
//!
//! | Codex app-server                                   | twr event                                    |
//! |----------------------------------------------------|----------------------------------------------|
//! | `thread/start` / `thread/resume` response          | `thread.started{session_id: thread.id}` + `ext.twr.pid` |
//! | `item/agentMessage/delta`                          | `agent.text{delta:true}` (`ext.codex.phase` and `.item`, the phase its item's `item/started` gave) |
//! | `item/completed` agentMessage                      | `agent.text{final:true}` (`ext.codex.phase`, its start's when it has none and never upgraded from commentary; `ext.codex.item`) |
//! | `item/completed` reasoning (if `thinking`)         | `agent.thinking`                             |
//! | `item/started` commandExecution / fileChange / mcpToolCall | `agent.tool_call` (`shell` / `apply_patch` / `mcp__<server>__<tool>`) |
//! | `item/completed` of those                          | `agent.tool_result`                          |
//! | `item/commandExecution/requestApproval`            | `attention.raised{permission}` "Allow shell: <cmd>" (marked so every character shows; when cut, the whole command in `ext.codex.full_input`) |
//! | `item/fileChange/requestApproval`                  | `attention.raised{permission}` "Allow edit N files: a, b", prefixed with what a `grantRoot` grants (writes anywhere under it for the session) |
//! | `mcpServer/elicitation/request` (MCP tool approval) | `attention.raised{permission}`              |
//! | `mcpServer/elicitation/request` (form / URL)       | `attention.raised{question}`, options `decline` / `cancel` (answered only by the user) |
//! | any other server request                           | `-32601` error reply, recorded as `attention.raised{error}` + `attention.resolved{by: timeout}` |
//! | `item/permissions/requestApproval`                 | `attention.raised{permission}` "Allow network access, write a for this turn? <reason>" (every path listed; anything twr does not recognize, or a summary over 1000 chars, makes it deny-only) |
//! | `item/tool/requestUserInput`, `agentMessage.questions` | `attention.raised{question}` per question |
//! | `serverRequest/resolved` for an unanswered request | `attention.resolved{by: timeout}`            |
//! | `item/autoApprovalReview/completed` (`[codex] auto = "auto_review"`) | `agent.tool_call{auto_review}` (the action judged) + `agent.tool_result` (`ok` when approved; status, risk, rationale) |
//! | `turn/completed{status}`                           | `turn.ended{completed / interrupted / error}` (failed: `ext.twr.error` with the cause; not signed in: plus the `codex login` hint, never transient) |
//!
//! Answers: `allow` → `{decision: "accept"}`, anything else → `{decision: "decline"}` (MCP
//! tool approvals: `{action: "accept" | "decline"}`; permission requests: the recognized part
//! of the requested profile with `scope: "turn"`, or an empty profile); question answers go back as
//! `{answers}` or, for async questions, as `turn/steer`. Tokens per turn are the growth of the
//! thread's `tokenUsage.total`; Codex reports no USD cost (`usage.cost` is null). Duration is
//! `turn.durationMs`.
//!
//! ## `SpawnConfig` mapping
//!
//! | `SpawnConfig`          | Codex                                                                |
//! |------------------------|----------------------------------------------------------------------|
//! | `cwd`                  | process cwd + `cwd` param                                            |
//! | `mode`                 | `approvalPolicy` + `sandbox`, see "Permission modes" below; `approvalsReviewer: "user"`, but for an `auto` thread under `codex_auto` |
//! | `model`                | `model` param                                                        |
//! | `effort`               | `config.model_reasoning_effort` (one of [`EFFORTS`])                 |
//! | `system_append`        | `developerInstructions` (added to the developer message; `baseInstructions` would replace Codex's own prompt) |
//! | `mcp_config(_file)`    | `config.mcp_servers`, as an allowlist like Claude's `--strict-mcp-config`: Codex merges that table into the user's and the project's servers, so the translator reads the effective config first and turns every other server off by name, with plugins and apps off too ([`STRICT_MCP_FEATURES_OFF`]; [`translate`], "MCP allowlist"); with `keep_own_mcp` merged as Codex does, no allowlist; sent over stdin, so secrets in it (the orchestrator token) never reach a command line |
//! | `allowed_tools`        | `mcp__<server>` → that server's `default_tools_approval_mode = "approve"`; other rules have no Codex equivalent and are ignored (logged) |
//! | `builtin_tools`        | `None` = Codex's defaults; `Some(list)` = only the named built-in groups stay on, see [`builtin_overrides`] |
//! | `thinking`             | `agent.thinking` from reasoning items + `summary: "auto"` on `turn/start` |
//! | `env`                  | process environment                                                  |
//! | `repo`                 | where the `auto` sandbox's git roots come from, see "The `auto` sandbox" below |
//! | `codex_auto`           | who answers what the `auto` sandbox does not allow ([`run_policy`]) |
//! | `native_memory_off`    | [`MEMORY_OFF`] config overrides: Codex's memories feature off |
//! | `resume_session`       | `thread/resume{threadId}` with every setting passed again (Codex does not keep the permission settings across processes; a model or effort left out keeps the thread's, see [`crate::resume_keeps`]) |
//!
//! ## Permission modes
//!
//! A twr mode is the runtime's own permission mode (twr never answers a prompt for the user),
//! so a mapping may be narrower than what the user set (Codex asks more, or its sandbox allows
//! less) but never wider. Codex has no equivalent for several Claude-style modes; those map to
//! the nearest narrower policy, and `thread.started` carries `ext.codex.mode_note` saying so
//! ([`mode_note`]):
//!
//! | mode                                              | approvalPolicy | sandbox            | exact? |
//! |---------------------------------------------------|----------------|--------------------|--------|
//! | `manual` (twr default), `default`, `untrusted`, `""` | `untrusted`  | `workspace-write`  | yes |
//! | `plan`                                            | `untrusted`    | `read-only`        | no: Codex has no plan mode |
//! | `read-only`                                       | `on-request`   | `read-only`        | yes (Codex names) |
//! | `on-request`                                      | `on-request`   | `workspace-write`  | yes (Codex names) |
//! | `auto`                                            | `on-request`   | `workspace-write` + network, git metadata, caches (below) | no: sandboxed commands run without asking, anything beyond the sandbox asks |
//! | `acceptEdits`                                     | `untrusted`    | `workspace-write`  | no: Codex cannot accept edits alone; edits and commands still ask |
//! | `dontAsk`                                         | `never`        | `read-only`        | no: deny by default (like Claude's `dontAsk`); nothing asks, writes fail; MCP servers approved via `allowed_tools` still run |
//! | `never`                                           | `never`        | `workspace-write`  | yes (Codex names) |
//! | `bypassPermissions`, `danger-full-access`, `yolo` | `never`        | `danger-full-access` | yes |
//! | another spelling of one of these (`dont-ask`)    | as that mode   |                    | |
//! | another mode twr knows (`readOnly`, `ask`, `autoEdit`, `always-approve`, ...) | as its level: restricted → `plan`, ask → `manual`, accept-edits → `acceptEdits`, auto → `auto`, bypass → `bypassPermissions` | | |
//! | anything else                                     | refused: the runtime does not start | | |
//!
//! `untrusted` asks before every command that is not a known read-only one and before every
//! file change, which is what "manual" means in twr. With `builtin_tools: Some(list)` naming no
//! shell group and no file-editing tool ([`no_shell_or_edits`]: no built-ins at all, or only the
//! web group, e.g. the orchestrator) the sandbox is `read-only` whatever the mode (also noted in
//! `mode_note`).
//!
//! ### The sandbox's network and writable roots
//!
//! A `workspace-write` sandbox takes its network access and its writable roots from the
//! user's Codex config and the project's (`[sandbox_workspace_write] network_access`,
//! `writable_roots`), whatever the request says, unless the request overrides them (verified
//! with Codex 0.160.0). So every mode with that sandbox gets both as `config` overrides
//! ([`sandbox_overrides`]), always, even when empty: no network and no extra roots, except in
//! `auto` (below). The attach command passes the same overrides as `-c`.
//!
//! ### The `auto` sandbox
//!
//! Claude Code's auto mode lets routine builds, tests and commits run without asking. Codex's
//! plain `workspace-write` sandbox does not: it has no network, which also blocks every socket
//! (tests binding a unix socket in `/tmp` fail with `EPERM`), and a linked worktree's git
//! metadata lives in the main repository's `.git`, outside the worktree, so `git commit` fails
//! (Codex also keeps a worktree's own git dir read-only when a wider root holds it, verified
//! with Codex 0.160.0). An `auto` thread's sandbox therefore gets:
//!
//! - `sandbox_workspace_write.network_access = true`;
//! - `sandbox_workspace_write.writable_roots` = [`auto_writable_roots`]: the worktree's git dir
//!   and the common dir's `objects`, `refs` and `logs` (not its `config` or `hooks`), found
//!   from the repository the thread was made from ([`SpawnConfig::repo`]) and not from the
//!   worktree's own pointers, which the agent can rewrite; the cargo and npm caches and
//!   `$CARGO_TARGET_DIR` (each named as it is, outside anything the sandbox can write); and
//!   `/dev/shm` (Codex's sandbox otherwise mounts an empty one of its
//!   own). These replace any `writable_roots` of the user's Codex config.
//! - [`AUTO_SANDBOX_NOTE`] in its developer instructions: git cannot lock the common dir's
//!   `packed-refs` (deleting a ref prints an error; a rebase still succeeds), which Codex
//!   took for a failure and asked to rerun outside the sandbox.
//!
//! The common dir itself stays read-only: making it writable for `packed-refs.lock` would let
//! the agent create a `commondir` or `config.worktree` there, which the user's own git would
//! follow outside the sandbox.
//!
//! Network access opens every local socket too, the user's D-Bus included: a command could
//! start another one outside the sandbox (`systemd-run --user`). That is as open as Claude
//! Code's auto mode, which has no OS sandbox; writes elsewhere still ask.
//!
//! What the sandbox does not allow, Codex asks to run outside it, and
//! [`SpawnConfig::codex_auto`] (`[codex] auto`) decides who answers ([`run_policy`]): Codex's
//! reviewer agent (`auto_review`, the config's default: `approvalsReviewer: "auto_review"`;
//! its decisions show in the transcript as `auto_review` tool calls, [`translate`]), the user
//! (`ask`: `approvalsReviewer: "user"`, also what a [`SpawnConfig`] that names nothing asks
//! for), or nobody (`never`: `approvalPolicy: "never"`). `twr attach` of an `auto_review`
//! thread asks the user in Codex's terminal instead (reviewer `user`): twr records none of
//! what happens there ([`CodexAdapter::resume_command`]). Every other mode
//! sends `approvalsReviewer: "user"`: a user config with `approvals_reviewer = "auto_review"`
//! would otherwise send approvals to Codex's reviewer agent instead of twr.
//!
//! What the thread runs with is checked, not assumed: the `thread/start` / `thread/resume`
//! result must report an `approvalPolicy`, a `sandbox.type` and an `approvalsReviewer`, the
//! first two no wider than requested (policies `untrusted` < `on-request`/`on-failure` <
//! `never`; sandboxes `readOnly` < `workspaceWrite` < `dangerFullAccess`; anything else is
//! unknown) and the reviewer `user` (or `auto_review`, when asked for); short of `dangerFullAccess`, the sandbox's
//! `networkAccess` may be true only when twr asked for it, and each of its `writableRoots`
//! must be one twr asked for. Otherwise the session ends before any prompt
//! ([`translate::check_policy`]). The sandbox's `networkAccess` and `writableRoots` are
//! also reported as `ext.codex.sandbox_network` and `ext.codex.sandbox_writable_roots`.
//!
//! Process handling matches the Claude Code adapter: own session and process group, `SpawnConfig::env`
//! added and twr's secrets removed, stdout lines capped at [`crate::process::MAX_LINE`] (a
//! skipped `turn/completed` still ends the turn as an error), stdin written by a dedicated task, the last 4 KB of stderr kept for `Exited`, the
//! group killed on every exit path. `stop` interrupts a running turn (`turn/interrupt`), closes
//! stdin (Codex exits on EOF), waits up to [`STOP_GRACE`], then kills the group.
//!
//! `ext.twr.exe` is only reported when the binary is not a script: the npm `codex` is a Node
//! script, so its process's `argv[0]` is `node`, and the hub's stale-process check would never
//! match it. Without `exe` the hub still matches the start time and the `TWR_THREAD` marker.

pub mod translate;

use std::collections::VecDeque;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use serde_json::{json, Map, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin};
use tokio::sync::mpsc;
use twr_core::adapter::{
    Adapter, AdapterCmd, AdapterEnd, AdapterEvent, AdapterHandle, AdapterInfo, AttachApplies,
    CodexAuto, SpawnConfig, Tier,
};
use twr_core::fsread::read_git_file;

pub use translate::{Emitted, Open, Translated, Translator, TranslatorOptions};

use crate::acp::translate::{native_mode, ModeLevel};
use crate::process::{self, BoundedLines, Line};

/// Adapter name (`source = adapter:codex`).
pub const NAME: &str = "codex";

/// Environment variable overriding the `codex` binary (tests point it at a stub).
pub const BIN_ENV: &str = "TWR_CODEX_BIN";

/// How long `stop` waits for the process to exit after closing stdin.
pub const STOP_GRACE: Duration = Duration::from_secs(5);

/// How long stdout is still read after the process exited.
const DRAIN: Duration = Duration::from_secs(1);

/// Bytes of stderr kept for `Exited::stderr_tail`.
pub const STDERR_TAIL: usize = 4096;

/// The Codex runtime adapter.
#[derive(Debug, Clone)]
pub struct CodexAdapter {
    bin: Option<PathBuf>,
    stop_grace: Duration,
    max_line: usize,
}

impl Default for CodexAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl CodexAdapter {
    /// Uses [`BIN_ENV`] if set, else `codex` from `PATH`.
    pub fn new() -> Self {
        CodexAdapter {
            bin: None,
            stop_grace: STOP_GRACE,
            max_line: process::MAX_LINE,
        }
    }

    /// Uses `bin` as the `codex` binary.
    pub fn with_bin(bin: impl Into<PathBuf>) -> Self {
        CodexAdapter {
            bin: Some(bin.into()),
            stop_grace: STOP_GRACE,
            max_line: process::MAX_LINE,
        }
    }

    /// Changes how long `stop` waits before killing the process group.
    pub fn stop_grace(mut self, grace: Duration) -> Self {
        self.stop_grace = grace;
        self
    }

    /// Changes the longest stdout line buffered ([`process::MAX_LINE`] by default).
    pub fn max_line(mut self, bytes: usize) -> Self {
        self.max_line = bytes;
        self
    }

    /// The binary this adapter runs ([`crate::resolve::select_program`]: this adapter's own,
    /// else [`BIN_ENV`], else `codex`; an empty one counts as unset).
    pub fn bin(&self) -> PathBuf {
        crate::resolve::select_program(NAME, self.bin.as_deref(), |k| std::env::var_os(k))
            .unwrap_or_else(|| PathBuf::from("codex"))
    }
}

// ---------------------------------------------------------------------------------------------
// SpawnConfig mapping
// ---------------------------------------------------------------------------------------------

/// What to do when the `codex` program is not there ([`process::start_error`]).
fn missing_fix() -> String {
    format!("install Codex, or set {BIN_ENV}")
}

/// Arguments of the app-server process. Everything else goes over stdin.
pub fn build_args() -> Vec<String> {
    vec!["app-server".into(), "--stdio".into()]
}

/// `(approvalPolicy, sandbox)` for a permission mode: the table in the module doc
/// ("Permission modes"). Never wider than the mode; with `builtin_tools` naming no shell group
/// and no file-editing tool ([`no_shell_or_edits`]) the sandbox is `read-only` whatever the
/// mode. An unknown mode is an error ([`NATIVE_MODES`], [`crate::acp::translate::native_mode`]):
/// the runtime does not start.
pub fn policy(
    mode: &str,
    builtin_tools: Option<&[String]>,
) -> anyhow::Result<(&'static str, &'static str)> {
    let (approval, sandbox, _) = mode_policy(mode)?;
    let read_only = no_shell_or_edits(builtin_tools);
    Ok((approval, if read_only { "read-only" } else { sandbox }))
}

/// The names that select the shell group ([`builtin_overrides`]).
const SHELL_NAMES: &[&str] = &["shell", "Bash", "exec_command"];

/// The file-editing tools a `builtin_tools` list may name (Claude's names and Codex's own):
/// Codex cannot turn `apply_patch` off, so naming one of them keeps the mode's sandbox, and
/// leaving them all out makes it read-only, where `apply_patch` fails.
const EDIT_NAMES: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit", "apply_patch"];

/// Whether `builtin_tools` is a list (`Some`) that names neither the shell group nor a
/// file-editing tool ([`EDIT_NAMES`]): no built-in tools at all, or only others such as the web
/// group (the orchestrator's). Such a thread gets the `read-only` sandbox ([`policy`]).
pub fn no_shell_or_edits(builtin_tools: Option<&[String]>) -> bool {
    builtin_tools.is_some_and(|names| {
        !names
            .iter()
            .any(|n| SHELL_NAMES.contains(&n.as_str()) || EDIT_NAMES.contains(&n.as_str()))
    })
}

/// What a thread of `cfg` runs with: `(approvalPolicy, approvalsReviewer, sandbox)`. [`policy`]
/// with the reviewer `user`, except for an `auto` thread with a `workspace-write` sandbox,
/// where [`SpawnConfig::codex_auto`] decides who answers what the sandbox does not allow:
/// Codex's reviewer agent (`on-request`, `auto_review`: the config's default), the user
/// (`on-request`, `user`), or nobody (`never`).
pub fn run_policy(cfg: &SpawnConfig) -> anyhow::Result<(&'static str, &'static str, &'static str)> {
    let (approval, sandbox) = policy(&cfg.mode, cfg.builtin_tools.as_deref())?;
    if !is_auto_sandbox(cfg) {
        return Ok((approval, "user", sandbox));
    }
    Ok(match cfg.codex_auto {
        CodexAuto::Ask => (approval, "user", sandbox),
        CodexAuto::AutoReview => (approval, "auto_review", sandbox),
        CodexAuto::Never => ("never", "user", sandbox),
    })
}

/// Whether `cfg` is an `auto` thread with a `workspace-write` sandbox (not one with no shell or
/// file tools, whose sandbox is read-only): the widened sandbox of the module doc, and
/// [`SpawnConfig::codex_auto`].
fn is_auto_sandbox(cfg: &SpawnConfig) -> bool {
    matches!(native(&cfg.mode), Ok("auto"))
        && policy(&cfg.mode, cfg.builtin_tools.as_deref())
            .is_ok_and(|(_, sandbox)| sandbox == "workspace-write")
}

/// [`mode_note`] for `cfg`, plus what its [`SpawnConfig::codex_auto`] changes (an `auto`
/// thread's other than `ask`).
pub fn run_note(cfg: &SpawnConfig) -> Option<String> {
    let note = mode_note(&cfg.mode, cfg.builtin_tools.as_deref());
    let auto = match cfg.codex_auto {
        _ if !is_auto_sandbox(cfg) => None,
        CodexAuto::Ask => None,
        CodexAuto::AutoReview => Some(
            "codex auto = \"auto_review\": approvalsReviewer auto_review; Codex's reviewer agent, \
             not you, answers what the sandbox does not allow",
        ),
        CodexAuto::Never => Some(
            "codex auto = \"never\": approvalPolicy never; nothing asks, and what the sandbox \
             does not allow fails",
        ),
    };
    match (note, auto) {
        (Some(n), Some(a)) => Some(format!("{n}; {a}")),
        (n, a) => n.or(a.map(str::to_string)),
    }
}

/// Why the Codex policy for `mode` is not an exact match of it (None when it is, or when the
/// mode is unknown: [`policy`] refuses it).
pub fn mode_note(mode: &str, builtin_tools: Option<&[String]>) -> Option<String> {
    let (_, sandbox, note) = mode_policy(mode).ok()?;
    let mut parts: Vec<String> = note
        .map(|n| format!("mode {:?}: {n}", mode.trim()))
        .into_iter()
        .collect();
    if no_shell_or_edits(builtin_tools) && sandbox != "read-only" {
        parts.push("no shell or file-editing tools: sandbox read-only".into());
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// The reasoning efforts twr passes to Codex (`config.model_reasoning_effort`): every value the
/// models of Codex 0.159.2 advertise (`model/list` `supportedReasoningEfforts`, checked
/// 2026-10-03: `low` to `xhigh` for all, `max` and `ultra` for most) plus `minimal` of older
/// models. Codex itself takes any string at thread start (a made-up value is reported back
/// as is), so the hub checks against this list; whether the thread's model supports the value
/// is Codex's to say.
pub const EFFORTS: &[&str] = &["minimal", "low", "medium", "high", "xhigh", "max", "ultra"];

/// The models twr's pickers offer for Codex ([`crate::models`]): those Codex 0.180.0's
/// `model/list` reported on 2026-12-29, in its order (`gpt-6.3-astra` its default), with its
/// descriptions (hidden ones left out), then the older ones Codex 0.171.0 still listed on
/// 2026-11-20, so a setting that names one still holds. Codex takes other ids too, so the list
/// is a choice, not a check.
pub const MODELS: &[crate::KnownModel] = &[
    crate::KnownModel::new("gpt-6.3-astra", "most capable and intuitive model"),
    crate::KnownModel::new(
        "gpt-6.2-astra",
        "previous generation model for complex coding and professional work",
    ),
    crate::KnownModel::new(
        "gpt-6.2-sol",
        "fast, go-to model for coding and everyday work",
    ),
    crate::KnownModel::new(
        "gpt-6.1-terra",
        "efficient model for visual understanding and computer use",
    ),
    crate::KnownModel::new(
        "gpt-6.1-sol",
        "previous generation model for coding and everyday work",
    ),
    crate::KnownModel::new(
        "gpt-6-astra",
        "previous generation model for complex coding and professional work",
    ),
    crate::KnownModel::new("gpt-6-sol", "legacy model for coding and everyday work"),
    crate::KnownModel::new("gpt-6-luna", "fast and affordable model for easier tasks"),
    crate::KnownModel::new("gpt-5.6-luna", "legacy fast model for simpler tasks"),
    crate::KnownModel::new("gpt-5.6-sol", "legacy model for coding and everyday work"),
    crate::KnownModel::new("gpt-5.6-terra", "legacy balanced model for agentic coding"),
];

/// The mode ids this adapter maps exactly as written (twr's and Codex's own); any other
/// spelling of one of them (`Read_Only`, `dont-ask`) maps like it, and another known mode maps
/// by its level ([`level_mode`]).
pub const NATIVE_MODES: &[&str] = &[
    "manual",
    "default",
    "untrusted",
    "plan",
    "read-only",
    "on-request",
    "auto",
    "acceptEdits",
    "dontAsk",
    "never",
    "bypassPermissions",
    "danger-full-access",
    "yolo",
];

/// The [`NATIVE_MODES`] id a known mode of `level` maps like: restricted modes get the
/// read-only sandbox with every command asking (`plan`).
fn level_mode(level: ModeLevel) -> &'static str {
    match level {
        ModeLevel::Restricted => "plan",
        ModeLevel::Ask => "manual",
        ModeLevel::AcceptEdits => "acceptEdits",
        ModeLevel::Auto => "auto",
        ModeLevel::Bypass => "bypassPermissions",
    }
}

/// The [`NATIVE_MODES`] id `mode` maps like (`""` is `manual`); an unknown mode is an error.
fn native(mode: &str) -> anyhow::Result<&'static str> {
    match mode.trim() {
        "" => Ok("manual"),
        m => native_mode(m, NATIVE_MODES, level_mode).map_err(|e| anyhow::anyhow!("codex: {e}")),
    }
}

/// How much `mode` lets a Codex thread run without asking, by the [`NATIVE_MODES`] id it maps
/// like ([`native`]; `""` is `manual`); None for a mode Codex refuses. Codex's own ids classify
/// by their policy ([`mode_policy`]): `untrusted` and `on-request` ask, `never` is auto (nothing
/// asks; commands run in the workspace-write sandbox, and what it refuses fails), and
/// `danger-full-access` and `yolo` bypass. twr's ids keep their own level
/// ([`crate::acp::translate::mode_level`]): `acceptEdits` is accept-edits, though Codex asks
/// for its edits too.
pub fn mode_level(mode: &str) -> Option<ModeLevel> {
    Some(match native(mode).ok()? {
        "plan" | "read-only" | "dontAsk" => ModeLevel::Restricted,
        "manual" | "default" | "untrusted" | "on-request" => ModeLevel::Ask,
        "acceptEdits" => ModeLevel::AcceptEdits,
        "auto" | "never" => ModeLevel::Auto,
        "bypassPermissions" | "danger-full-access" | "yolo" => ModeLevel::Bypass,
        // Every NATIVE_MODES id is above (a test checks).
        _ => return None,
    })
}

/// What a Codex thread in `mode` may do, as capabilities to compare one by one (each higher:
/// more): its approval policy and its sandbox ([`policy`], ranked as
/// [`translate::check_policy`] ranks them), its network access and where it may write
/// besides the worktree. `auto` has network and extra roots (module doc); the full-access
/// sandbox (`bypassPermissions`, `danger-full-access`, `yolo`) has network and may write
/// anywhere, the top of both. Two modes of one level can differ here: `on-request` runs
/// sandboxed commands without asking where `manual` (`untrusted`) asks, and `auto` has
/// network and roots that `never` lacks. None for a mode Codex refuses.
///
/// `[codex] auto` ([`SpawnConfig::codex_auto`]) is left out: it is the same for every thread
/// of a project while the hub runs, so it never tells two settings of one thread apart, and
/// counting its `never` as `auto`'s `on-request` can only make a move to `auto` look like a
/// narrowing, which stops a thread's background work at once instead of waiting for it.
pub fn mode_capabilities(mode: &str) -> Option<[u8; 4]> {
    let (approval, sandbox) = policy(mode, None).ok()?;
    let sandbox = translate::sandbox_rank(sandbox)?;
    let auto = matches!(native(mode), Ok("auto"));
    let (network, writes) = match (sandbox, auto) {
        (2, _) => (1, 2),
        (_, true) => (1, 1),
        _ => (0, 0),
    };
    Some([
        translate::approval_rank(approval)?,
        sandbox,
        network,
        writes,
    ])
}

/// `(approvalPolicy, sandbox, note when inexact)` for a mode; see [`policy`].
fn mode_policy(mode: &str) -> anyhow::Result<(&'static str, &'static str, Option<&'static str>)> {
    Ok(match native(mode)? {
        "manual" | "default" | "untrusted" => ("untrusted", "workspace-write", None),
        "plan" => (
            "untrusted",
            "read-only",
            Some("Codex has no plan mode; read-only sandbox, every command and edit asks"),
        ),
        "read-only" => ("on-request", "read-only", None),
        "on-request" => ("on-request", "workspace-write", None),
        "auto" => (
            "on-request",
            "workspace-write",
            Some(
                "Codex has no auto mode; approvalPolicy on-request with a workspace-write \
                 sandbox that also has network access and can write the worktree's git \
                 metadata, /dev/shm and build caches: commands inside it run without \
                 asking, anything beyond it asks",
            ),
        ),
        "acceptEdits" => (
            "untrusted",
            "workspace-write",
            Some(
                "Codex cannot accept file edits without also widening shell autonomy; \
                 approvalPolicy untrusted: edits and commands still ask",
            ),
        ),
        "dontAsk" => (
            "never",
            "read-only",
            Some(
                "deny by default: approvalPolicy never with a read-only sandbox; nothing asks, \
                 writes and commands needing more fail (MCP tools approved via allowed_tools \
                 still run)",
            ),
        ),
        "never" => ("never", "workspace-write", None),
        "bypassPermissions" | "danger-full-access" | "yolo" => {
            ("never", "danger-full-access", None)
        }
        other => unreachable!("{other} is in NATIVE_MODES and mapped above"),
    })
}

/// The config key of the `workspace-write` sandbox's network access.
pub const NETWORK_KEY: &str = "sandbox_workspace_write.network_access";

/// The config key of the `workspace-write` sandbox's writable roots (besides the cwd and the
/// temp dirs).
pub const WRITABLE_ROOTS_KEY: &str = "sandbox_workspace_write.writable_roots";

/// The sandbox's config overrides for a thread (module doc, "The sandbox's network and
/// writable roots"): with a `workspace-write` sandbox, always both [`NETWORK_KEY`] (true only
/// in `auto`) and [`WRITABLE_ROOTS_KEY`] (in `auto` [`auto_writable_roots`], else none), even
/// when that is `[]`: the user's or a project's Codex config
/// (`[sandbox_workspace_write] network_access`, `writable_roots`) would otherwise widen any
/// mode's sandbox (verified with Codex 0.160.0). Empty for the other sandboxes (`read-only`,
/// also with no built-in tools; `danger-full-access`) and an unknown mode. Without
/// `local_roots` (a command for another box, whose paths twr cannot see from here) `auto`
/// gets no writable roots either.
pub fn sandbox_overrides(cfg: &SpawnConfig, local_roots: bool) -> Map<String, Value> {
    let mut m = Map::new();
    let Ok((_, sandbox)) = policy(&cfg.mode, cfg.builtin_tools.as_deref()) else {
        return m;
    };
    if sandbox != "workspace-write" {
        return m;
    }
    let auto = matches!(native(&cfg.mode), Ok("auto"));
    m.insert(NETWORK_KEY.into(), json!(auto));
    let roots: Vec<String> = if auto && local_roots {
        auto_writable_roots(&cfg.cwd, cfg.repo.as_deref(), |k| spawn_var(cfg, k))
            .iter()
            .map(|r| r.to_string_lossy().into_owned())
            .collect()
    } else {
        Vec::new()
    };
    m.insert(WRITABLE_ROOTS_KEY.into(), json!(roots));
    m
}

/// Variable `k` as the runtime process gets it: `cfg.env`, else twr's own environment.
fn spawn_var(cfg: &SpawnConfig, k: &str) -> Option<std::ffi::OsString> {
    match cfg.env.iter().rev().find(|(name, _)| name == k) {
        Some((_, v)) => Some(v.into()),
        None => std::env::var_os(k),
    }
}

/// The directories an `auto` thread in `cwd` may write besides `cwd` and the temp dirs
/// (canonical, each once, only those that exist as directories the runtime's user can
/// write: Codex's Linux sandbox fails every command when a writable root is one the user
/// cannot write):
///
/// - when `cwd` is in a linked worktree of `repo` (the repository the thread was made from,
///   [`SpawnConfig::repo`]), its git dir (`<common>/worktrees/<name>`: index, `HEAD`, rebase
///   state) and the common dir's `objects`, `refs` and `logs`: enough to stage, commit,
///   stash, tag and fetch. The common `config` and `hooks` stay read-only (git runs what they
///   name, outside the sandbox), and so do the git dirs of a main checkout and a submodule,
///   which hold them. The worktree's `.git` file and its git dir's `commondir` are the
///   agent's to rewrite (both are writable), so neither decides: the common dir is `repo`'s
///   ([`linked_worktree_git_dirs`]), and the worktree's pointers must lead to one of its
///   worktree records and back to it, through no symbolic link. Otherwise (or with no
///   `repo`) no git metadata is writable, and a commit asks;
/// - the cargo caches `$CARGO_HOME/registry` and `$CARGO_HOME/git` (`CARGO_HOME` defaulting
///   to `~/.cargo`; its `bin` and `config.toml` stay read-only), and `$CARGO_TARGET_DIR`
///   when the runtime's environment sets one (`[threads] env`, a project's `env`, the hub's);
/// - the npm cache, `$npm_config_cache` (or `NPM_CONFIG_CACHE`) else `~/.npm`: npm checks
///   its files against their hashes when it reads them, and copies them out (pnpm's store is
///   left out: pnpm hard-links its files into other checkouts' `node_modules`);
/// - [`SHARED_MEMORY`] (`/dev/shm`), scratch space like `/tmp`: without it the sandbox has
///   an empty one of its own, whose files are gone when the command ends.
///
/// The caches and the target dir come from variables, so each is checked and left out
/// unless:
/// - `$HOME` is known, and the path, as given, names a directory through no symbolic link;
/// - it is not and does not hold `$HOME`, `cwd`, the repository's git dir or any of its
///   checkouts (a `CARGO_TARGET_DIR` of `~` or of the worktrees' folder would open them all),
///   and does not lie in the git dir or a checkout;
/// - it is the runtime's user's (twr's effective uid: the sandbox runs as it, whoever owns
///   `cwd`), and no other user can replace it or a directory above it ([`held_by`]);
/// - it neither lies in nor holds anything the sandbox can write: `cwd`, `/tmp`, `$TMPDIR`,
///   the shared memory folder; nor lies in another root. Codex's sandbox finds its roots
///   again for each command, so a root in a folder the agent can write, or a scratch folder
///   below a root, could be swapped for a link to anywhere between two commands. A
///   `$TMPDIR` not named as it is (relative, missing, through a link or `..`) opens none, nor
///   the shared memory folder, which is also left out when it holds `$TMPDIR`;
/// - the repository's checkouts can be found ([`checkouts`]: from `repo`'s git dir, even
///   when it lies in `cwd`; `repo` the main checkout or a bare repository), so that none of
///   them is opened: otherwise neither these nor the shared memory folder are.
///
/// The shared memory folder qualifies as root's, sticky and writable by all, with no other
/// user able to replace it, and none of the repository's checkouts in it. (Codex lets every
/// command write `/tmp` already.)
///
/// `env` looks up variables (empty counts as unset).
pub fn auto_writable_roots(
    cwd: &Path,
    repo: Option<&Path>,
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    writable_roots(cwd, repo, env, Path::new(SHARED_MEMORY), Path::new("/tmp"))
}

/// [`auto_writable_roots`] with `shared_memory` for [`SHARED_MEMORY`] and `tmp` for `/tmp`.
fn writable_roots(
    cwd: &Path,
    repo: Option<&Path>,
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
    shared_memory: &Path,
    tmp: &Path,
) -> Vec<PathBuf> {
    use std::os::unix::fs::MetadataExt as _;
    let var = |k: &str| {
        env(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let Ok(canonical_cwd) = cwd.canonicalize() else {
        return Vec::new();
    };
    // The runtime's user, whom the sandbox runs as (not whoever owns `cwd`).
    let owner = twr_core::paths::effective_uid();
    // What to keep out, found even where it grants nothing (a thread in the main checkout,
    // whose git dir lies in its cwd). A repository whose checkouts can't be found gets no
    // root but its git metadata.
    let repo_git = repo.and_then(|r| common_dir_of(r, None));
    let repo_checkouts: Option<Vec<PathBuf>> = match (repo, &repo_git) {
        (Some(r), Some(g)) => checkouts(r, g),
        _ => None,
    };
    let repo_known = repo.is_none() || repo_checkouts.is_some();
    // Codex lets commands write `$TMPDIR` (resolving a relative one against the cwd, `..`
    // taken out): twr takes it only as a folder named as it is (absolute, existing, no link
    // or `..` on the way), and with any other opens neither named roots nor shared memory.
    let tmpdir = env("TMPDIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let tmpdir_known = tmpdir
        .as_ref()
        .is_none_or(|t| t.canonicalize().ok().as_ref() == Some(t));
    let home = var("HOME");
    let canonical_home = home.as_ref().and_then(|h| h.canonicalize().ok());
    // Roots twr found itself (canonical), and those a variable named.
    let mut found: Vec<PathBuf> = Vec::new();
    if let Some((git_dir, common)) = repo.and_then(|r| linked_worktree_git_dirs(cwd, r)) {
        found.push(git_dir);
        // Each a directory of the common dir itself, not a link out of it.
        found.extend(
            ["objects", "refs", "logs"]
                .map(|d| common.join(d))
                .into_iter()
                .filter(|p| p.canonicalize().is_ok_and(|c| c == *p)),
        );
    }
    let mut named: Vec<PathBuf> = Vec::new();
    if canonical_home.is_some() && tmpdir_known && repo_known {
        if let Some(cargo) = var("CARGO_HOME").or_else(|| home.as_ref().map(|h| h.join(".cargo"))) {
            named.extend(["registry", "git"].map(|d| cargo.join(d)));
        }
        named.extend(var("CARGO_TARGET_DIR"));
        named.extend(
            var("npm_config_cache")
                .or_else(|| var("NPM_CONFIG_CACHE"))
                .or_else(|| home.as_ref().map(|h| h.join(".npm"))),
        );
    }
    let shared = shared_memory.canonicalize().ok();
    // What no root may hold: the worktree, the repository's git dir and its other checkouts,
    // the home folder.
    let mut repo_checkouts: Vec<PathBuf> = repo_checkouts.unwrap_or_default();
    repo_checkouts.extend(repo.and_then(|r| r.canonicalize().ok()));
    let keep_out: Vec<PathBuf> = [
        Some(canonical_cwd.clone()),
        repo_git.clone(),
        canonical_home.clone(),
    ]
    .into_iter()
    .flatten()
    .chain(repo_checkouts.iter().cloned())
    .collect();
    // What commands can write besides the roots.
    let scratch: Vec<PathBuf> = [
        Some(canonical_cwd.clone()),
        tmp.canonicalize().ok(),
        tmpdir.clone().filter(|_| tmpdir_known),
        shared.clone(),
    ]
    .into_iter()
    .flatten()
    .collect();
    // The owner's directory, which no other user can replace (nor any directory above it).
    let writable = |r: &Path| {
        std::fs::metadata(r).is_ok_and(|m| m.is_dir() && m.uid() == owner && m.mode() & 0o200 != 0)
            && held_by(r, owner)
    };
    let holds_kept_out = |r: &Path| keep_out.iter().any(|k| k.starts_with(r));
    let mut out: Vec<PathBuf> = Vec::new();
    for r in found {
        if writable(&r) && !holds_kept_out(&r) && !out.contains(&r) {
            out.push(r);
        }
    }
    let mut from_vars: Vec<PathBuf> = Vec::new();
    for r in named {
        // As given: a link anywhere on the way leaves it out.
        if r.canonicalize().ok().as_ref() != Some(&r) {
            continue;
        }
        let lies_in_git = repo_git.as_ref().is_some_and(|c| r.starts_with(c))
            || repo_checkouts.iter().any(|c| r.starts_with(c));
        // In it, or holding it: a folder between the two could be swapped for a link.
        let lies_in_scratch = scratch
            .iter()
            .any(|s| r.starts_with(s) || s.starts_with(&r));
        if writable(&r)
            && !holds_kept_out(&r)
            && !lies_in_git
            && !lies_in_scratch
            && !from_vars.contains(&r)
        {
            from_vars.push(r);
        }
    }
    // None inside another (`CARGO_TARGET_DIR` inside the npm cache), nor any of twr's own.
    let all: Vec<PathBuf> = out.iter().chain(&from_vars).cloned().collect();
    for r in from_vars {
        let nested = all.iter().any(|o| *o != r && r.starts_with(o));
        if !nested && !out.contains(&r) {
            out.push(r);
        }
    }
    // Root's, sticky and writable by all, as `/tmp` is.
    let shared_dir = |r: &Path| {
        std::fs::metadata(r).is_ok_and(|m| m.is_dir() && m.mode() & 0o1002 == 0o1002)
            && held_by(r, owner)
    };
    if let Some(shm) = shared
        .filter(|s| repo_known && tmpdir_known && s.as_path() == shared_memory && shared_dir(s))
    {
        // Holding another scratch folder (`$TMPDIR` in it): a folder between the two could
        // become a link.
        let holds_scratch = scratch.iter().any(|x| *x != shm && x.starts_with(&shm));
        if !holds_kept_out(&shm) && !holds_scratch && !out.contains(&shm) {
            out.push(shm);
        }
    }
    out
}

/// The shared memory folder an `auto` sandbox may write ([`auto_writable_roots`]), where it
/// exists (Linux).
pub const SHARED_MEMORY: &str = "/dev/shm";

/// Whether no user but `owner` (and root) can replace `path` (canonical) or a directory above
/// it: each is `owner`'s or root's, and one every user may write to has the sticky bit. A
/// directory its group may write to passes, as for twr's own directories
/// (`twr_core::paths`): a umask of `002` makes them, with a group of the user's own.
fn held_by(path: &Path, owner: u32) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    path.ancestors().all(|a| {
        std::fs::symlink_metadata(a).is_ok_and(|m| {
            (m.uid() == owner || m.uid() == 0) && (m.mode() & 0o002 == 0 || m.mode() & 0o1000 != 0)
        })
    })
}

/// The absolute path `path` names: its deepest existing ancestor resolved, with the rest
/// after it, which holds no `..` (None otherwise, or for a relative path). The rest does
/// not exist, so no link in it can lead elsewhere.
fn resolved(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let (base, rest) = path
        .ancestors()
        .find_map(|a| Some((a.canonicalize().ok()?, path.strip_prefix(a).ok()?)))?;
    let plain = rest
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    plain.then(|| base.join(rest))
}

/// The checkouts of repository `repo`, whose git common dir is `common` (canonical): its main
/// checkout and each linked worktree its records name (a record's `gitdir` names the
/// worktree's `.git` file), as far as they resolve. Only where the main checkout is known:
/// `repo` is it (its `.git` is `common`), or the repository is bare (`common` is `repo`).
/// None otherwise (`repo` is a linked checkout, or the git dir lives apart from the main
/// checkout, `git init --separate-git-dir`: git itself can't find that main checkout), and
/// when the records can't all be read (only a missing `worktrees` folder means none).
fn checkouts(repo: &Path, common: &Path) -> Option<Vec<PathBuf>> {
    let repo = repo.canonicalize().ok()?;
    let dot_git = repo.join(".git");
    let main_here = std::fs::symlink_metadata(&dot_git).is_ok_and(|m| m.is_dir())
        && dot_git.canonicalize().is_ok_and(|g| g == common);
    if !main_here && repo != common {
        return None;
    }
    let mut out: Vec<PathBuf> = vec![repo];
    let records = match std::fs::read_dir(common.join("worktrees")) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(out),
        Err(_) => return None,
    };
    for record in records {
        let record = record.ok()?;
        // Through a link too, as git reads it.
        if !std::fs::metadata(record.path()).ok()?.is_dir() {
            continue;
        }
        // A record whose `gitdir` can't be read (without blocking and within a cap,
        // [`read_git_file`]) hides where its worktree is.
        let text = read_git_file(&record.path().join("gitdir")).ok()??;
        let named = record.path().join(text.trim_end_matches(['\n', '\r']));
        // One that is gone is kept out by its path, should it come back.
        out.push(resolved(named.parent()?)?);
    }
    Some(out)
}

/// `(git dir, common dir)` of the linked worktree of `repo` that `cwd` is in (canonical).
///
/// The common dir is `repo`'s ([`common_dir_of`]), found outside `cwd`: the worktree is the
/// agent's to write, and so are its git dir's files. Which of the common dir's worktree
/// records is this worktree's is git's own back-pointer, read from the records: the one whose
/// `gitdir` names this worktree's `.git` (what `git worktree list` reads). An agent can write
/// only its own record (its git dir), never a sibling's, so it cannot make another worktree's
/// record name it; when more than one record names it (a sibling's agent pointed its own
/// record here), none is taken. The worktree's own pointers must then agree: the nearest
/// `.git` at or above `cwd` (as git finds it) is a regular file, not a link, naming that
/// record (through no symbolic link: canonical, it is `<common>/worktrees/<name>`), and the
/// record's `commondir` leads back to the common dir. So a `.git` repointed at a sibling's
/// record, or linked to a sibling's `.git`, grants nothing. The pointers are read without
/// blocking and within a cap ([`read_git_file`]): the hub works them out under its core lock
/// (an attach), and an agent can put a FIFO in their place; one that can't be read so grants
/// nothing. None for a main checkout (`.git` is a directory), a submodule, a worktree of
/// another repository, any pointer that disagrees or can't be read, or no repository.
fn linked_worktree_git_dirs(cwd: &Path, repo: &Path) -> Option<(PathBuf, PathBuf)> {
    let cwd = cwd.canonicalize().ok()?;
    let common = common_dir_of(repo, Some(&cwd))?;
    let dot_git = cwd
        .ancestors()
        .map(|d| d.join(".git"))
        .find(|p| std::fs::symlink_metadata(p).is_ok())?;
    if !std::fs::symlink_metadata(&dot_git).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let record = worktree_record(&common, &dot_git)?;
    let text = read_git_file(&dot_git).ok()??;
    let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    let git_dir = dot_git.parent()?.join(target).canonicalize().ok()?;
    let name = git_dir.file_name()?;
    if git_dir != record || git_dir != common.join("worktrees").join(name) {
        return None;
    }
    let back = read_git_file(&git_dir.join("commondir")).ok()??;
    let back = git_dir.join(back.trim()).canonicalize().ok()?;
    (back == common).then_some((git_dir, common))
}

/// The one record of `<common>/worktrees` (canonical) whose `gitdir` names `dot_git` (a
/// worktree's `.git`, its parent canonical): its directory compared after resolving links,
/// the file name `.git`. None when no record or more than one does.
fn worktree_record(common: &Path, dot_git: &Path) -> Option<PathBuf> {
    let worktree = dot_git.parent()?;
    let mut found = None;
    for entry in std::fs::read_dir(common.join("worktrees")).ok()?.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let record = entry.path();
        let Ok(Some(text)) = read_git_file(&record.join("gitdir")) else {
            continue;
        };
        let named = record.join(text.trim_end_matches(['\n', '\r']));
        let names_it = named.file_name() == Some(std::ffi::OsStr::new(".git"))
            && named
                .parent()
                .and_then(|d| d.canonicalize().ok())
                .is_some_and(|d| d == worktree);
        if names_it {
            if found.is_some() {
                return None;
            }
            found = Some(record.canonicalize().ok()?);
        }
    }
    found
}

/// The git common dir of repository `repo` (canonical): `repo/.git` when it is a directory,
/// the common dir its `.git` file leads to (a linked worktree's `commondir`, else the git dir
/// itself), or `repo` when it is a bare repository. None when there is none, or when it, or
/// a pointer read on the way, lies inside `cwd` (the agent's to write), when one is given.
fn common_dir_of(repo: &Path, cwd: Option<&Path>) -> Option<PathBuf> {
    let repo = repo.canonicalize().ok()?;
    let inside = |p: &Path| cwd.is_some_and(|c| p.starts_with(c));
    let dot_git = repo.join(".git");
    let meta = std::fs::symlink_metadata(&dot_git);
    let common = match meta {
        Ok(m) if m.is_dir() => dot_git.canonicalize().ok()?,
        Ok(m) if m.is_file() => {
            if inside(&dot_git) {
                return None;
            }
            let text = read_git_file(&dot_git).ok()??;
            let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
            let git_dir = repo.join(target).canonicalize().ok()?;
            if inside(&git_dir) {
                return None;
            }
            match read_git_file(&git_dir.join("commondir")).ok()? {
                Some(c) => git_dir.join(c.trim()).canonicalize().ok()?,
                None => git_dir,
            }
        }
        Ok(_) => return None,
        Err(_) if repo.join("HEAD").is_file() && repo.join("objects").is_dir() => repo,
        Err(_) => return None,
    };
    (!inside(&common)).then_some(common)
}

/// Config overrides turning off the built-in tool groups `builtin_tools` does not name.
///
/// Codex cannot enable built-ins one by one; twr maps names to feature switches:
///
/// | group     | selected by                                 | turned off with                          |
/// |-----------|---------------------------------------------|------------------------------------------|
/// | shell     | `shell`, `Bash`, `exec_command`             | `features.shell_tool`, `features.unified_exec`, `features.code_mode_host` = false |
/// | web       | `web_search`, `WebSearch`, `WebFetch`       | `web_search = "disabled"`; named without `WebFetch`: `web_search = "cached"` |
/// | agents    | `spawn_agent`, `Task`, `Agent`              | `features.multi_agent`, `features.multi_agent_v2` = false |
/// | apps      | `apps`                                      | `features.apps` = false                  |
/// | browser   | `browser_use`, `computer_use`               | `features.browser_use`, `features.computer_use` = false |
/// | images    | `image_generation`                          | `features.image_generation` = false      |
///
/// The web group named for a search alone (`web_search` or `WebSearch`, not `WebFetch`) gets
/// `web_search = "cached"`: results from OpenAI's index, no live page fetches (Codex 0.169.0
/// takes `disabled`, `cached`, `indexed` and `live`, and refuses another value); with `WebFetch`
/// it is left to Codex and the user's config.
///
/// `apply_patch`, `view_image` and `request_user_input` cannot be turned off; file changes still
/// need approval under `untrusted` and fail in a `read-only` sandbox. Verified live: with the
/// shell group off, Codex reports no shell tool and cannot run commands.
pub fn builtin_overrides(builtin_tools: Option<&[String]>) -> Map<String, Value> {
    let mut m = Map::new();
    let Some(names) = builtin_tools else {
        return m;
    };
    let has = |any: &[&str]| names.iter().any(|n| any.contains(&n.as_str()));
    let off = |m: &mut Map<String, Value>, keys: &[&str]| {
        for k in keys {
            m.insert(format!("features.{k}"), json!(false));
        }
    };
    if !has(SHELL_NAMES) {
        off(&mut m, &["shell_tool", "unified_exec", "code_mode_host"]);
    }
    if !has(&["web_search", "WebSearch", "WebFetch"]) {
        m.insert("web_search".into(), json!("disabled"));
    } else if !has(&["WebFetch"]) {
        m.insert("web_search".into(), json!("cached"));
    }
    if !has(&["spawn_agent", "Task", "Agent"]) {
        off(&mut m, &["multi_agent", "multi_agent_v2"]);
    }
    if !has(&["apps"]) {
        off(&mut m, &["apps"]);
    }
    if !has(&["browser_use", "computer_use"]) {
        off(&mut m, &["browser_use", "computer_use"]);
    }
    if !has(&["image_generation"]) {
        off(&mut m, &["image_generation"]);
    }
    m
}

/// The MCP configuration of `cfg`: `mcp_config_file` (read now) wins over `mcp_config`.
fn mcp_source(cfg: &SpawnConfig) -> anyhow::Result<Option<Value>> {
    if let Some(file) = &cfg.mcp_config_file {
        let mut text = String::new();
        std::fs::File::open(file)
            .and_then(|mut f| f.read_to_string(&mut text))
            .with_context(|| format!("reading MCP config {}", file.display()))?;
        let v: Value = serde_json::from_str(&text)
            .with_context(|| format!("parsing MCP config {}", file.display()))?;
        return Ok(Some(v));
    }
    Ok(cfg.mcp_config.clone().filter(|v| !v.is_null()))
}

/// Codex `mcp_servers` table for an MCP configuration in Claude's shape
/// (`{"mcpServers": {name: {command, args, env}}}`) or Codex's (`{"mcp_servers": {...}}`).
///
/// Per server: `command`, `args`, `env`, `cwd`, `url` are kept; Claude's `headers` becomes
/// `http_headers`; Codex keys (`http_headers`, `bearer_token_env_var`, `enabled_tools`,
/// `disabled_tools`, `startup_timeout_sec`, `tool_timeout_sec`, `default_tools_approval_mode`,
/// `enabled`) pass through; anything else (e.g. Claude's `type`) is dropped. When
/// `allowed_tools` has `mcp__<name>` (Claude's rule for all of a server's tools), the server's
/// tools run without approval (`default_tools_approval_mode = "approve"`, verified live).
pub fn mcp_servers(config: &Value, allowed_tools: &[String]) -> anyhow::Result<Map<String, Value>> {
    let servers = config
        .get("mcpServers")
        .or_else(|| config.get("mcp_servers"))
        .unwrap_or(config);
    let servers = servers
        .as_object()
        .context("MCP config: expected an object of servers under \"mcpServers\"")?;
    let mut out = Map::new();
    for (name, spec) in servers {
        let spec = spec
            .as_object()
            .with_context(|| format!("MCP config: server {name:?} is not an object"))?;
        let mut s = Map::new();
        for key in [
            "command",
            "args",
            "env",
            "cwd",
            "url",
            "http_headers",
            "bearer_token_env_var",
            "enabled_tools",
            "disabled_tools",
            "startup_timeout_sec",
            "tool_timeout_sec",
            "default_tools_approval_mode",
            "enabled",
        ] {
            if let Some(v) = spec.get(key).filter(|v| !v.is_null()) {
                s.insert(key.into(), v.clone());
            }
        }
        if let Some(h) = spec.get("headers").filter(|v| !v.is_null()) {
            s.entry("http_headers").or_insert_with(|| h.clone());
        }
        let rule = format!("mcp__{name}");
        if allowed_tools
            .iter()
            .any(|t| *t == rule || *t == format!("{rule}__*"))
        {
            s.insert("default_tools_approval_mode".into(), json!("approve"));
        }
        out.insert(name.clone(), Value::Object(s));
    }
    Ok(out)
}

/// The `config` param (Codex config overrides) for `cfg`, if any.
pub fn thread_config(cfg: &SpawnConfig) -> anyhow::Result<Option<Map<String, Value>>> {
    let mut config = builtin_overrides(cfg.builtin_tools.as_deref());
    config.extend(sandbox_overrides(cfg, true));
    // `thread/start` and `thread/resume` have no effort param (only `turn/start` does); the
    // config override sets it for the thread (verified with Codex 0.159.2: the result's
    // `reasoningEffort` is the one given, on a resume in a new process too).
    if let Some(e) = cfg.effort.as_deref().filter(|e| !e.is_empty()) {
        config.insert("model_reasoning_effort".into(), json!(e));
    }
    if cfg.native_memory_off {
        for key in MEMORY_OFF {
            config.insert((*key).into(), json!(false));
        }
    }
    let mcp = mcp_source(cfg)?;
    let servers = match &mcp {
        Some(v) => Some(mcp_servers(v, &cfg.allowed_tools)?),
        None => None,
    };
    for t in &cfg.allowed_tools {
        let covered = servers.as_ref().is_some_and(|s| {
            s.keys()
                .any(|n| *t == format!("mcp__{n}") || *t == format!("mcp__{n}__*"))
        });
        if !covered {
            tracing::debug!(rule = %t, "codex: allowed_tools rule has no Codex equivalent; ignored");
        }
    }
    if let Some(servers) = servers {
        config.insert("mcp_servers".into(), Value::Object(servers));
        // A strict set: plugins and apps bring MCP servers of their own. The user's own
        // servers are turned off by name once the config is read (`translate`, "MCP
        // allowlist"). With `keep_own_mcp` all of them stay, beside these.
        if !cfg.keep_own_mcp {
            for feature in STRICT_MCP_FEATURES_OFF {
                config.insert(format!("features.{feature}"), json!(false));
            }
        }
    }
    Ok((!config.is_empty()).then_some(config))
}

/// The config overrides (each `false`) that turn Codex's own memory off for a thread with
/// [`SpawnConfig::native_memory_off`] (the orchestrator, which keeps twr's memory): the
/// `memories` feature, and its `use_memories` (memories read into the thread) and
/// `generate_memories` (the thread mined for memories). Codex 0.162.1 checks all three as
/// booleans on `thread/start` (an unknown key is ignored, a wrong type fails the thread).
/// With them on, Codex extracts memories from finished sessions in the background and merges
/// them into one store under `~/.codex`, shared by every Codex session of the user.
pub const MEMORY_OFF: &[&str] = &[
    "features.memories",
    "memories.use_memories",
    "memories.generate_memories",
];

/// The features turned off for a thread with an MCP allowlist (`mcp_config` /
/// `mcp_config_file`, such as the orchestrator's): plugins and apps (connectors) start MCP
/// servers of their own (`codex_apps` for apps, verified with Codex 0.160.0).
pub const STRICT_MCP_FEATURES_OFF: &[&str] = &["apps", "plugins"];

/// What twr adds to the developer instructions of an `auto` thread (after
/// [`SpawnConfig::system_append`]): what its sandbox lets it write, and the one git message
/// it prints for work that is done. Without it, Codex asked to run again outside the sandbox
/// a rebase that had already succeeded.
pub const AUTO_SANDBOX_NOTE: &str = "twr: this thread runs in Codex's workspace-write sandbox \
    with network access. Besides the working directory, its writable roots include /tmp, \
    $TMPDIR, /dev/shm (where there is one) and build caches, and, in a linked worktree, the \
    worktree's git metadata, so commit, stash, tag, fetch and rebase work. Git cannot lock the \
    repository's packed-refs file here, so a git command that deletes a ref prints \
    `error: Unable to create '.../packed-refs.lock': Read-only file system`. When that command \
    also reports success (a rebase's `Successfully rebased` or `is up to date`), its work is \
    done: check `git status` and `git log` before asking to run it again outside the sandbox. \
    `ps` here sees only the sandbox's own processes.";

/// How the thread is opened: `thread/start`, or `thread/resume` when `cfg.resume_session` is
/// set. Every setting is sent both ways (Codex does not keep the permission settings across
/// processes; a model or effort left out keeps the thread's: [`crate::resume_keeps`]).
pub fn thread_params(cfg: &SpawnConfig) -> anyhow::Result<Open> {
    let (approval, reviewer, sandbox) = run_policy(cfg)?;
    let mode_note = run_note(cfg);
    if let Some(note) = &mode_note {
        tracing::info!(mode = %cfg.mode, approval, reviewer, sandbox, %note, "codex: permission mode mapped inexactly");
    }
    let mut p = Map::new();
    if let Some(id) = &cfg.resume_session {
        p.insert("threadId".into(), json!(id));
    }
    if !cfg.cwd.as_os_str().is_empty() {
        p.insert("cwd".into(), json!(cfg.cwd.to_string_lossy()));
    }
    p.insert("approvalPolicy".into(), json!(approval));
    p.insert("approvalsReviewer".into(), json!(reviewer));
    p.insert("sandbox".into(), json!(sandbox));
    if let Some(m) = cfg.model.as_deref().filter(|m| !m.is_empty()) {
        p.insert("model".into(), json!(m));
    }
    let instructions: Vec<&str> = cfg
        .system_append
        .as_deref()
        .filter(|s| !s.is_empty())
        .into_iter()
        .chain(is_auto_sandbox(cfg).then_some(AUTO_SANDBOX_NOTE))
        .collect();
    if !instructions.is_empty() {
        p.insert(
            "developerInstructions".into(),
            json!(instructions.join("\n\n")),
        );
    }
    if let Some(c) = thread_config(cfg)? {
        p.insert("config".into(), Value::Object(c));
    }
    let method = if cfg.resume_session.is_some() {
        p.insert("excludeTurns".into(), json!(true));
        "thread/resume"
    } else {
        "thread/start"
    };
    Ok(Open {
        method,
        params: Value::Object(p),
        mode_note,
        added_instructions: is_auto_sandbox(cfg).then(|| AUTO_SANDBOX_NOTE.to_string()),
        keep_own_mcp: cfg.keep_own_mcp,
    })
}

/// The program to record as `ext.twr.exe`: `bin`, unless it is a script (`#!`), whose process
/// shows the interpreter as `argv[0]`. `found` is the file it resolved to
/// ([`crate::resolve::resolve`], on the runtime's `PATH`).
fn exe_of(bin: &Path, found: Option<&Path>) -> Option<String> {
    let path = found?;
    let mut head = [0u8; 2];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .ok()?;
    (n < 2 || &head != b"#!").then(|| bin.to_string_lossy().into_owned())
}

impl CodexAdapter {
    /// The attach command ([`Adapter::attach_command`]); `local_roots` as for
    /// [`sandbox_overrides`]. The built-in tool groups `cfg` turns off stay off
    /// ([`builtin_overrides`] as `-c`). None for a session id twr does not put on a command line
    /// ([`crate::valid_session_id`]), and for a thread with an MCP allowlist (`mcp_config` /
    /// `mcp_config_file`): `codex resume` would load the servers of the user's and the
    /// project's Codex config, which a `-c` override can only turn off by name (the hub refuses
    /// to attach the orchestrator).
    fn resume_command(
        &self,
        cfg: &SpawnConfig,
        session_id: &str,
        local_roots: bool,
    ) -> Option<std::process::Command> {
        if !crate::valid_session_id(session_id)
            || cfg.mcp_config_file.is_some()
            || cfg.mcp_config.as_ref().is_some_and(|v| !v.is_null())
        {
            return None;
        }
        // Attached, the user is at the terminal, and Codex's own TUI shows its reviews, which
        // twr never sees: an `auto_review` thread asks the user there instead, so that every
        // decision of the reviewer is one twr recorded.
        let attached = SpawnConfig {
            codex_auto: match cfg.codex_auto {
                CodexAuto::AutoReview => CodexAuto::Ask,
                other => other,
            },
            ..cfg.clone()
        };
        let (approval, reviewer, sandbox) = run_policy(&attached).ok()?;
        let mut cmd = std::process::Command::new(self.bin());
        cmd.args([
            "resume",
            session_id,
            "--ask-for-approval",
            approval,
            "--sandbox",
            sandbox,
            "-c",
            &format!("approvals_reviewer={}", json!(reviewer)),
        ]);
        for (k, v) in sandbox_overrides(cfg, local_roots) {
            cmd.args(["-c".to_string(), format!("{k}={v}")]);
        }
        for (k, v) in builtin_overrides(cfg.builtin_tools.as_deref()) {
            cmd.args(["-c".to_string(), format!("{k}={v}")]);
        }
        if let Some(m) = cfg.model.as_deref().filter(|m| !m.is_empty()) {
            cmd.args(["--model", m]);
        }
        if let Some(e) = cfg.effort.as_deref().filter(|e| !e.is_empty()) {
            cmd.args([
                "-c".to_string(),
                format!("model_reasoning_effort={}", json!(e)),
            ]);
        }
        process::apply_env_std(&mut cmd, process::attach_env(cfg), &cfg.env_remove);
        if !cfg.cwd.as_os_str().is_empty() {
            cmd.current_dir(&cfg.cwd);
        }
        Some(cmd)
    }
}

impl Adapter for CodexAdapter {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            name: NAME,
            tier: Tier::Headless,
            description: "Codex via `codex app-server --stdio` JSON-RPC (approvals over stdio)",
        }
    }

    fn program(&self) -> Option<(PathBuf, String)> {
        Some((self.bin(), missing_fix()))
    }

    /// `thread/compact/start`, queued like a prompt (`translate::Translator::compact`).
    fn compacts(&self) -> bool {
        true
    }

    fn spawn(&self, cfg: SpawnConfig, prompt: Option<String>) -> anyhow::Result<AdapterHandle> {
        let bin = self.bin();
        let open = thread_params(&cfg)?;
        let mut cmd = process::wrapped(&cfg.wrap, &bin);
        cmd.args(build_args())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        process::new_session(&mut cmd);
        process::apply_env(&mut cmd, cfg.env.iter().cloned(), &cfg.env_remove);
        if !cfg.cwd.as_os_str().is_empty() {
            cmd.current_dir(&cfg.cwd);
        }
        process::check_wrapped(&cfg.wrap, &bin, &cfg.env, &cfg.cwd, &missing_fix())?;
        let child = cmd
            .spawn()
            .map_err(|e| process::start_error(e, &bin, &cfg.env, &cfg.cwd, &missing_fix()))?;
        tracing::info!(
            thread = %cfg.thread,
            pid = ?child.id(),
            method = open.method,
            session = ?cfg.resume_session,
            "codex: started"
        );
        let translator = Translator::new(
            TranslatorOptions {
                thinking: cfg.thinking,
                pid: child.id(),
                exe: exe_of(
                    &bin,
                    crate::resolve::resolve(&bin, &cfg.env, None, &cfg.cwd)
                        .found
                        .as_deref(),
                ),
                client_version: env!("CARGO_PKG_VERSION").into(),
            },
            open,
        );
        let first = prompt.map(|p| (p, cfg.prompt_turn.unwrap_or(1)));
        let (handle, end) = AdapterHandle::pair();
        if let Some(pid) = child.id() {
            end.spawned(pid);
        }
        tokio::spawn(drive(
            child,
            translator,
            end,
            first,
            self.stop_grace,
            self.max_line,
        ));
        Ok(handle)
    }

    /// `codex resume <thread id>` in the thread's directory, with the same approval policy,
    /// sandbox (the `auto` sandbox's overrides too), reviewer, model and reasoning effort
    /// (`-c model_reasoning_effort=...`) as the headless session. MCP servers and developer
    /// instructions are not passed again (the orchestrator's token is never put on a command
    /// line).
    fn attach_command(&self, cfg: &SpawnConfig, session_id: &str) -> Option<std::process::Command> {
        self.resume_command(cfg, session_id, true)
    }

    /// [`Adapter::attach_command`] without the `auto` sandbox's writable roots: they are
    /// resolved from this box's files, and the command runs on another box. Its network
    /// override is kept; a commit there asks.
    fn remote_attach_command(
        &self,
        cfg: &SpawnConfig,
        session_id: &str,
    ) -> Option<std::process::Command> {
        self.resume_command(cfg, session_id, false)
    }

    /// Each setting the thread has (`--model`, `-c model_reasoning_effort=...`). One left to
    /// the runtime's default is not passed, and Codex keeps the session's own on resume
    /// (`crate::resume_keeps`).
    fn attach_applies(&self, cfg: &SpawnConfig) -> AttachApplies {
        AttachApplies {
            model: cfg.model.as_deref().is_some_and(|m| !m.is_empty()),
            effort: cfg.effort.as_deref().is_some_and(|e| !e.is_empty()),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// IO driver
// ---------------------------------------------------------------------------------------------

/// Last [`STDERR_TAIL`] bytes of a stream.
#[derive(Debug, Default)]
struct Tail(VecDeque<u8>);

impl Tail {
    fn push(&mut self, bytes: &[u8]) {
        self.0.extend(bytes);
        let excess = self.0.len().saturating_sub(STDERR_TAIL);
        self.0.drain(..excess);
    }

    fn text(&self) -> String {
        let (a, b) = self.0.as_slices();
        let mut v = Vec::with_capacity(self.0.len());
        v.extend_from_slice(a);
        v.extend_from_slice(b);
        String::from_utf8_lossy(&v).into_owned()
    }
}

async fn collect_tail(mut r: impl AsyncRead + Unpin, tail: Arc<Mutex<Tail>>) {
    let mut buf = [0u8; 4096];
    loop {
        match r.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => tail
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(&buf[..n]),
        }
    }
}

/// Queue of lines for the stdin writer task; None once stdin is closed (or the writer gave up).
type Stdin = Option<mpsc::UnboundedSender<String>>;

/// Writes queued lines to the runtime's stdin until the queue closes (then drops stdin: EOF)
/// or a write fails (the process is exiting and its exit is reported separately).
async fn write_stdin(mut w: ChildStdin, mut lines: mpsc::UnboundedReceiver<String>) {
    while let Some(line) = lines.recv().await {
        let mut bytes = line.into_bytes();
        bytes.push(b'\n');
        let res = async {
            w.write_all(&bytes).await?;
            w.flush().await
        }
        .await;
        if let Err(e) = res {
            tracing::warn!(error = %e, "codex: writing to stdin failed");
            return;
        }
    }
}

/// Queues one line for the runtime's stdin. Never waits.
fn queue_line(stdin: &mut Stdin, line: String) {
    let Some(tx) = stdin.as_ref() else {
        tracing::warn!("codex: stdin already closed; dropping a line");
        return;
    };
    if tx.send(line).is_err() {
        tracing::warn!("codex: stdin writer is gone; dropping a line");
        *stdin = None;
    }
}

/// Sends `SIGKILL` to process group `pgid` with the `kill` command (no libc in this crate).
fn kill_group(pgid: u32) {
    let mut cmd = std::process::Command::new("kill");
    cmd.args(["-KILL", "--", &format!("-{pgid}")])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    // No terminal: whatever `kill` on `PATH` is.
    process::new_session_std(&mut cmd);
    let status = cmd.status();
    tracing::debug!(pgid, ?status, "codex: killed process group");
}

/// Helper tasks of one runtime process.
struct Tasks {
    writer: Option<tokio::task::JoinHandle<()>>,
    stderr: Option<tokio::task::JoinHandle<()>>,
}

/// What the driver does after handling a translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    Continue,
    /// The hub dropped the event stream, or the session cannot go on.
    Stop,
}

async fn drive(
    mut child: Child,
    mut tr: Translator,
    mut end: AdapterEnd,
    first: Option<(String, u64)>,
    grace: Duration,
    max_line: usize,
) {
    let pid = child.id();
    let (mut stdin, writer): (Stdin, _) = match child.stdin.take() {
        Some(w) => {
            let (tx, rx) = mpsc::unbounded_channel();
            (Some(tx), Some(tokio::spawn(write_stdin(w, rx))))
        }
        None => (None, None),
    };
    let stdout = child.stdout.take().expect("stdout is piped");
    let tail = Arc::new(Mutex::new(Tail::default()));
    let stderr_task = child
        .stderr
        .take()
        .map(|e| tokio::spawn(collect_tail(e, Arc::clone(&tail))));
    let mut lines = BoundedLines::new(stdout, max_line);
    let tasks = Tasks {
        writer,
        stderr: stderr_task,
    };

    queue_line(&mut stdin, tr.start());
    if let Some((prompt, turn)) = first {
        for l in tr.send(&prompt, turn) {
            queue_line(&mut stdin, l);
        }
    }

    let mut stop_deadline: Option<tokio::time::Instant> = None;
    let mut stdout_open = true;
    let mut background_tick = tokio::time::interval(Duration::from_secs(5));
    background_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = background_tick.tick(), if stop_deadline.is_none() => {
                for line in tr.poll_background() { queue_line(&mut stdin, line); }
            }
            line = lines.next_line(), if stdout_open => match line {
                Ok(Some(l)) => {
                    let out = translate_line(&mut tr, l);
                    if emit(&mut stdin, &end, &tail, out) == After::Stop && stop_deadline.is_none() {
                        stop_deadline = Some(begin_stop(&mut tr, &mut stdin, grace));
                    }
                }
                Ok(None) => stdout_open = false,
                Err(e) => {
                    tracing::warn!(error = %e, "codex: reading stdout failed");
                    stdout_open = false;
                }
            },
            status = child.wait() => {
                // Leftovers in the group (e.g. commands Codex left running) die with it,
                // whatever the exit path. Lines already in the pipe stay readable.
                if let Some(p) = pid {
                    kill_group(p);
                }
                if stdout_open {
                    let drain_until = tokio::time::Instant::now() + DRAIN;
                    while let Ok(Ok(Some(l))) =
                        tokio::time::timeout_at(drain_until, lines.next_line()).await
                    {
                        let out = translate_line(&mut tr, l);
                        emit(&mut stdin, &end, &tail, out);
                    }
                }
                return finish(status, pid, &end, &tail, tasks).await;
            }
            cmd = end.cmds.recv(), if stop_deadline.is_none() => match cmd {
                Some(AdapterCmd::Send { text, turn }) => {
                    for l in tr.send(&text, turn) {
                        queue_line(&mut stdin, l);
                    }
                }
                Some(AdapterCmd::Respond { attn_id, answer }) => match tr.respond(&attn_id, &answer) {
                    Some(out) => {
                        if emit(&mut stdin, &end, &tail, out) == After::Stop {
                            stop_deadline = Some(begin_stop(&mut tr, &mut stdin, grace));
                        }
                    }
                    None => tracing::warn!(%attn_id, "codex: ignoring respond for an attention that is not pending"),
                },
                Some(AdapterCmd::Stop) | None => {
                    stop_deadline = Some(begin_stop(&mut tr, &mut stdin, grace));
                }
                Some(AdapterCmd::Interrupt) => {
                    let out = tr.interrupt_turn();
                    emit(&mut stdin, &end, &tail, out);
                },
                Some(AdapterCmd::Compact { turn }) => {
                    for l in tr.compact(turn) {
                        queue_line(&mut stdin, l);
                    }
                }
            },
            _ = sleep_until_opt(stop_deadline) => {
                tracing::warn!(?pid, "codex: runtime did not exit after stop; killing its process group");
                if let Some(p) = pid {
                    kill_group(p);
                }
                let status = child.wait().await;
                return finish(status, pid, &end, &tail, tasks).await;
            }
        }
    }
}

/// Translates one stdout line. An oversized line is dropped (warned about); a
/// `turn/completed` one still ends the turn ([`Translator::oversized`]).
fn translate_line(tr: &mut Translator, line: Line) -> Translated {
    match line {
        Line::Text(l) => tr.translate(&l),
        Line::Oversized { len, head } => {
            tracing::debug!(len, head = %translate::one_line(&head, 200), "codex: dropping an oversized stdout line");
            tr.oversized(&head, len)
        }
    }
}

/// Queues `out.replies` and emits `out.events`. A fatal translation is recorded in the stderr
/// tail (so `thread.crashed` says why) and stops the session.
fn emit(stdin: &mut Stdin, end: &AdapterEnd, tail: &Arc<Mutex<Tail>>, out: Translated) -> After {
    for reply in out.replies {
        queue_line(stdin, reply);
    }
    let mut after = After::Continue;
    for e in out.events {
        let ev = AdapterEvent::Emit {
            body: e.body,
            raw: e.raw,
            turn: e.turn,
        };
        if end.events.send(ev).is_err() {
            tracing::warn!("codex: hub dropped the event stream; stopping");
            after = After::Stop;
        }
    }
    if let Some(why) = out.fatal {
        tracing::warn!(%why, "codex: session cannot go on; stopping");
        tail.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!("twr: {why}\n").as_bytes());
        after = After::Stop;
    }
    after
}

async fn sleep_until_opt(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

/// Queues an interrupt for a running turn and closes the queue: the writer sends what it has,
/// then closes stdin (Codex exits on EOF). Returns the kill deadline, which starts now whether
/// or not the runtime still reads its stdin.
fn begin_stop(tr: &mut Translator, stdin: &mut Stdin, grace: Duration) -> tokio::time::Instant {
    let deadline = tokio::time::Instant::now() + grace;
    if let Some(line) = tr.interrupt() {
        queue_line(stdin, line);
    }
    *stdin = None;
    deadline
}

/// How long the stderr collector may keep reading after the process exited.
const STDERR_DRAIN: Duration = Duration::from_millis(500);

/// Reports the exit. The process group was already killed by the caller.
async fn finish(
    status: std::io::Result<std::process::ExitStatus>,
    pid: Option<u32>,
    end: &AdapterEnd,
    tail: &Arc<Mutex<Tail>>,
    tasks: Tasks,
) {
    if let Some(w) = tasks.writer {
        w.abort();
    }
    if let Some(mut t) = tasks.stderr {
        if tokio::time::timeout(STDERR_DRAIN, &mut t).await.is_err() {
            t.abort();
        }
    }
    let code = match status {
        Ok(s) => s.code(),
        Err(e) => {
            tracing::warn!(error = %e, "codex: waiting for the runtime failed");
            None
        }
    };
    let text = tail.lock().unwrap_or_else(|e| e.into_inner()).text();
    tracing::info!(?pid, ?code, "codex: exited");
    end.exited(code, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_map_to_policies() {
        let pol = |m: &str, b: Option<&[String]>| policy(m, b).unwrap();
        assert_eq!(pol("manual", None), ("untrusted", "workspace-write"));
        assert_eq!(pol("", None), ("untrusted", "workspace-write"));
        assert_eq!(pol("plan", None), ("untrusted", "read-only"));
        assert_eq!(pol("read-only", None), ("on-request", "read-only"));
        assert_eq!(pol("on-request", None), ("on-request", "workspace-write"));
        assert_eq!(pol("auto", None), ("on-request", "workspace-write"));
        // Never wider than the mode: edits alone cannot be auto-accepted, so everything asks.
        assert_eq!(pol("acceptEdits", None), ("untrusted", "workspace-write"));
        // Deny by default, like Claude's dontAsk: nothing asks and nothing can be written.
        assert_eq!(pol("dontAsk", None), ("never", "read-only"));
        assert_eq!(pol("never", None), ("never", "workspace-write"));
        assert_eq!(
            pol("bypassPermissions", None),
            ("never", "danger-full-access")
        );
        assert_eq!(pol("manual", Some(&[])), ("untrusted", "read-only"));
        assert_eq!(
            pol("manual", Some(&["shell".to_string()])),
            ("untrusted", "workspace-write")
        );
    }

    /// Other spellings of a mode map like it, other known modes map by
    /// their level (restricted → read-only sandbox), and an unknown mode is refused instead of
    /// being treated as `manual`.
    #[test]
    fn modes_map_by_level_and_unknown_modes_are_refused() {
        let pol = |m: &str| policy(m, None).unwrap();
        assert_eq!(pol("dont-ask"), ("never", "read-only"));
        assert_eq!(pol("Read_Only"), ("on-request", "read-only"));
        assert_eq!(pol("PLAN"), ("untrusted", "read-only"));
        assert_eq!(pol("readOnly"), ("on-request", "read-only"));
        assert_eq!(pol("ask"), ("untrusted", "workspace-write"));
        assert_eq!(pol("autoEdit"), ("untrusted", "workspace-write"));
        assert_eq!(pol("always-approve"), ("never", "danger-full-access"));
        for unknown in ["weird", "careful", "full"] {
            let e = policy(unknown, None).unwrap_err().to_string();
            assert!(e.contains("unknown permission mode"), "{e}");
            assert_eq!(mode_note(unknown, None), None);
            let cfg = SpawnConfig {
                mode: unknown.into(),
                ..Default::default()
            };
            assert!(thread_params(&cfg).is_err());
            assert!(CodexAdapter::with_bin("/bin/false")
                .attach_command(&cfg, "s")
                .is_none());
        }
    }

    #[test]
    fn inexact_modes_carry_a_note() {
        for exact in [
            "",
            "manual",
            "default",
            "untrusted",
            "read-only",
            "on-request",
            "never",
            "bypassPermissions",
            "yolo",
        ] {
            assert_eq!(mode_note(exact, None), None, "{exact}");
        }
        for (mode, needle) in [
            ("plan", "no plan mode"),
            ("auto", "on-request"),
            ("acceptEdits", "still ask"),
            ("dontAsk", "deny by default"),
        ] {
            let note = mode_note(mode, None).unwrap_or_else(|| panic!("{mode}: no note"));
            assert!(note.contains(needle), "{mode}: {note}");
            assert!(note.starts_with(&format!("mode {mode:?}")), "{note}");
        }
        assert_eq!(
            mode_note("manual", Some(&[])).as_deref(),
            Some("no shell or file-editing tools: sandbox read-only")
        );
        // The orchestrator's web search alone: still no shell or edits.
        let web = ["WebSearch".to_string()];
        assert_eq!(
            mode_note("manual", Some(&web)).as_deref(),
            Some("no shell or file-editing tools: sandbox read-only")
        );
        // A shell or an edit tool keeps the mode's sandbox, and its note.
        for tool in ["Bash", "shell", "Edit", "apply_patch"] {
            assert_eq!(
                mode_note("manual", Some(&[tool.to_string()])),
                None,
                "{tool}"
            );
        }
        // Already read-only: nothing more to say.
        assert_eq!(mode_note("read-only", Some(&[])), None);
        assert_eq!(mode_note("read-only", Some(&web)), None);
        assert!(mode_note("dontAsk", Some(&[]))
            .unwrap()
            .starts_with("mode \"dontAsk\""));
    }

    /// A main checkout at `<dir>/main` and its linked worktree at `<dir>/wt`, laid out the way
    /// `git worktree add` does (`gitdir` absolute unless `relative`).
    fn worktree(dir: &Path, relative: bool) -> (PathBuf, PathBuf) {
        let common = dir.join("main/.git");
        for d in ["objects", "refs/heads", "logs", "hooks", "worktrees/wt"] {
            std::fs::create_dir_all(common.join(d)).unwrap();
        }
        std::fs::write(common.join("config"), "").unwrap();
        std::fs::write(common.join("worktrees/wt/commondir"), "../..\n").unwrap();
        let wt = dir.join("wt");
        std::fs::create_dir_all(wt.join("src")).unwrap();
        // git's back-pointer from the record to the worktree.
        std::fs::write(
            common.join("worktrees/wt/gitdir"),
            format!("{}\n", wt.join(".git").display()),
        )
        .unwrap();
        let target = if relative {
            "../main/.git/worktrees/wt".to_string()
        } else {
            common.join("worktrees/wt").display().to_string()
        };
        std::fs::write(wt.join(".git"), format!("gitdir: {target}\n")).unwrap();
        (wt, common.canonicalize().unwrap())
    }

    fn no_env(_: &str) -> Option<std::ffi::OsString> {
        None
    }

    /// [`auto_writable_roots`] without a shared memory folder (the real `/dev/shm` would be in
    /// every list).
    fn roots(
        cwd: &Path,
        repo: Option<&Path>,
        env: impl Fn(&str) -> Option<std::ffi::OsString>,
    ) -> Vec<PathBuf> {
        writable_roots(
            cwd,
            repo,
            env,
            Path::new("/nonexistent/twr-test-shm"),
            Path::new("/nonexistent/twr-test-tmp"),
        )
    }

    /// The incident behind the `auto` sandbox: a Codex auto thread asked to `git commit`
    /// because its worktree's git metadata is in the main repository's `.git`. The worktree's
    /// git dir and the common objects, refs and logs become writable; config and hooks do not.
    #[test]
    fn auto_roots_cover_a_linked_worktrees_git_metadata() {
        for relative in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (wt, common) = worktree(dir.path(), relative);
            let main = dir.path().join("main");
            let repo = Some(main.as_path());
            let want: Vec<PathBuf> = ["worktrees/wt", "objects", "refs", "logs"]
                .iter()
                .map(|d| common.join(d))
                .collect();
            assert_eq!(roots(&wt, repo, no_env), want, "relative {relative}");
            // From a subdirectory too, like git.
            assert_eq!(roots(&wt.join("src"), repo, no_env), want);
            // A repository without logs (core.logAllRefUpdates off) just has fewer roots.
            std::fs::remove_dir(common.join("logs")).unwrap();
            assert_eq!(roots(&wt, repo, no_env), want[..3]);
        }
    }

    /// The git dir of a main checkout or a submodule holds `config` and `hooks`: nothing of it
    /// is made writable, and a directory outside any repository gets no git roots.
    #[test]
    fn auto_roots_leave_a_main_checkout_and_a_submodule_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (_, common) = worktree(dir.path(), false);
        let main = dir.path().join("main");
        let repo = Some(main.as_path());
        assert!(roots(&main, repo, no_env).is_empty());
        let sub = dir.path().join("main/sub");
        std::fs::create_dir_all(common.join("modules/sub")).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join(".git"), "gitdir: ../.git/modules/sub\n").unwrap();
        assert!(roots(&sub, repo, no_env).is_empty());
        let plain = tempfile::tempdir().unwrap();
        assert!(roots(plain.path(), repo, no_env).is_empty());
        assert!(roots(plain.path(), None, no_env).is_empty());
    }

    /// The cargo caches (not `bin` or `config.toml`) and the npm cache, from their variables or
    /// `HOME`; only directories that exist and the owner can write, each once.
    #[test]
    fn auto_roots_cover_the_cargo_and_npm_caches() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().canonicalize().unwrap();
        let home = d.join("home");
        for p in [
            ".cargo/registry",
            ".cargo/git",
            ".cargo/bin",
            ".npm",
            "cargo2/registry",
        ] {
            std::fs::create_dir_all(home.join(p)).unwrap();
        }
        let cwd = d.join("project");
        std::fs::create_dir_all(&cwd).unwrap();
        let env = |vars: &'static [(&'static str, &'static str)]| {
            let home = home.clone();
            move |k: &str| match k {
                "HOME" => Some(home.clone().into_os_string()),
                _ => vars
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| home.join(v).into_os_string()),
            }
        };
        assert_eq!(
            roots(&cwd, None, env(&[])),
            [
                home.join(".cargo/registry"),
                home.join(".cargo/git"),
                home.join(".npm")
            ]
        );
        // CARGO_HOME wins (its git cache does not exist yet: skipped); so does the npm cache
        // variable, here pointing at the cargo registry: listed once.
        assert_eq!(
            roots(
                &cwd,
                None,
                env(&[
                    ("CARGO_HOME", "cargo2"),
                    ("npm_config_cache", "cargo2/registry")
                ])
            ),
            [home.join("cargo2/registry")]
        );
        // A cache the owner cannot write would make Codex fail every command: left out.
        let git = home.join(".cargo/git");
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o555)).unwrap();
        assert!(!roots(&cwd, None, env(&[])).contains(&git));
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Empty or relative variables count as unset; a cwd that does not exist gets nothing.
        let blank = |k: &str| match k {
            "HOME" => Some(home.clone().into_os_string()),
            "CARGO_HOME" => Some("".into()),
            "npm_config_cache" => Some("relative/npm".into()),
            _ => None,
        };
        assert_eq!(roots(&cwd, None, blank).len(), 3);
        assert!(roots(&d.join("gone"), None, env(&[])).is_empty());
    }

    /// A worktree's own pointers are the agent's to rewrite (an `auto` thread can write its
    /// worktree and its git dir): repointed, they never make anything outside the
    /// repository's own git metadata writable. The audit's case: `commondir` rewritten to a
    /// directory of the git dir holding an `objects` link to the home directory.
    #[test]
    fn rewritten_worktree_pointers_grant_no_git_roots() {
        let dir = tempfile::tempdir().unwrap();
        let (wt, common) = worktree(dir.path(), false);
        let main = dir.path().join("main");
        let repo = Some(main.as_path());
        let git_dir = common.join("worktrees/wt");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let git_roots =
            |wt: &Path, repo: Option<&Path>| -> Vec<PathBuf> { roots(wt, repo, no_env) };
        assert_eq!(git_roots(&wt, repo).len(), 4);
        // Without the repository the thread was made from, nothing of git's.
        assert!(git_roots(&wt, None).is_empty());
        // `commondir` leading to a directory of the git dir with `objects` -> home.
        std::fs::create_dir_all(git_dir.join("control")).unwrap();
        std::os::unix::fs::symlink(&home, git_dir.join("control/objects")).unwrap();
        std::fs::write(git_dir.join("commondir"), "control\n").unwrap();
        assert!(git_roots(&wt, repo).is_empty());
        // ... or to home itself.
        std::fs::write(git_dir.join("commondir"), format!("{}\n", home.display())).unwrap();
        assert!(git_roots(&wt, repo).is_empty());
        std::fs::write(git_dir.join("commondir"), "../..\n").unwrap();
        assert_eq!(git_roots(&wt, repo).len(), 4);
        // The worktree's `.git` naming a git dir of its own making, or another repository's
        // worktree record.
        let fake = wt.join("fake");
        std::fs::create_dir_all(fake.join("worktrees/x")).unwrap();
        std::os::unix::fs::symlink(&home, fake.join("objects")).unwrap();
        std::fs::write(fake.join("worktrees/x/commondir"), "../..\n").unwrap();
        std::fs::write(
            wt.join(".git"),
            format!("gitdir: {}\n", fake.join("worktrees/x").display()),
        )
        .unwrap();
        assert!(git_roots(&wt, repo).is_empty());
        let other = tempfile::tempdir().unwrap();
        let (_, other_common) = worktree(other.path(), false);
        std::fs::write(
            wt.join(".git"),
            format!("gitdir: {}\n", other_common.join("worktrees/wt").display()),
        )
        .unwrap();
        assert!(git_roots(&wt, repo).is_empty());
        // A repository whose own `.git` lies in the worktree (the agent's) anchors nothing.
        assert!(git_roots(&wt, Some(&wt)).is_empty());
        // A common `objects` that is a link out of the common dir is left out.
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", git_dir.display())).unwrap();
        std::fs::remove_dir(common.join("objects")).unwrap();
        std::os::unix::fs::symlink(&home, common.join("objects")).unwrap();
        let roots = git_roots(&wt, repo);
        assert_eq!(roots.len(), 3, "{roots:?}");
        assert!(!roots.contains(&home.canonicalize().unwrap()));
    }

    /// A worktree pointer that is a FIFO (no writer: a blocking read would wait forever; the
    /// hub works these out under its core lock at an attach) grants nothing, at once: the git
    /// dir's `commondir`, or the worktree record's `gitdir`. Run on a thread of its own, so a
    /// read that blocks fails the test instead of hanging it. (Without the shared memory
    /// folder, [`roots`]: the git roots alone.)
    #[test]
    fn worktree_pointers_that_are_fifos_grant_nothing_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (wt, common) = worktree(dir.path(), false);
        let main = dir.path().join("main");
        let git_dir = common.join("worktrees/wt");
        assert_eq!(roots(&wt, Some(&main), no_env).len(), 4);
        let mkfifo = |p: &Path| {
            std::fs::remove_file(p).unwrap();
            let c = std::ffi::CString::new(p.to_str().unwrap()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        };
        let roots_soon = |wt: &Path, main: &Path| {
            let (tx, rx) = std::sync::mpsc::channel();
            let (wt, main) = (wt.to_path_buf(), main.to_path_buf());
            std::thread::spawn(move || {
                let _ = tx.send(roots(&wt, Some(&main), no_env));
            });
            rx.recv_timeout(Duration::from_secs(5))
                .expect("reading a FIFO in git's files blocked")
        };
        mkfifo(&git_dir.join("commondir"));
        assert!(roots_soon(&wt, &main).is_empty());
        std::fs::remove_file(git_dir.join("commondir")).unwrap();
        std::fs::write(git_dir.join("commondir"), "../..\n").unwrap();
        assert_eq!(roots_soon(&wt, &main).len(), 4);
        mkfifo(&git_dir.join("gitdir"));
        assert!(roots_soon(&wt, &main).is_empty());
    }

    /// Two worktrees of one repository, made by git: a worktree's `.git` repointed at its
    /// sibling's record, or linked to its sibling's `.git`, grants writes to neither record,
    /// and a sibling whose agent points its own record at this worktree makes this one's
    /// record ambiguous (nothing granted) without gaining it.
    #[test]
    fn a_worktree_cannot_pick_its_siblings_record() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().canonicalize().unwrap();
        let git = |cwd: &Path, args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        let main = d.join("main");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-q"]);
        git(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git(&main, &["worktree", "add", "-q", "-b", "a", "../a"]);
        git(&main, &["worktree", "add", "-q", "-b", "b", "../b"]);
        let common = main.join(".git");
        let (a, b) = (d.join("a"), d.join("b"));
        let repo = Some(main.as_path());
        let roots = |wt: &Path| roots(wt, repo, no_env);
        assert!(roots(&a).contains(&common.join("worktrees/a")));
        assert!(roots(&b).contains(&common.join("worktrees/b")));
        let original = std::fs::read_to_string(a.join(".git")).unwrap();
        // `.git` repointed at the sibling's record.
        std::fs::write(
            a.join(".git"),
            format!("gitdir: {}\n", common.join("worktrees/b").display()),
        )
        .unwrap();
        assert!(roots(&a).is_empty(), "{:?}", roots(&a));
        // `.git` linked to the sibling's `.git`.
        std::fs::remove_file(a.join(".git")).unwrap();
        std::os::unix::fs::symlink(b.join(".git"), a.join(".git")).unwrap();
        assert!(roots(&a).is_empty(), "{:?}", roots(&a));
        std::fs::remove_file(a.join(".git")).unwrap();
        std::fs::write(a.join(".git"), &original).unwrap();
        assert_eq!(roots(&a).len(), 4);
        // The sibling's agent points its own record at this worktree: neither is granted it.
        std::fs::write(
            common.join("worktrees/b/gitdir"),
            format!("{}\n", a.join(".git").display()),
        )
        .unwrap();
        assert!(roots(&a).is_empty(), "{:?}", roots(&a));
        assert!(roots(&b).is_empty(), "{:?}", roots(&b));
    }

    /// Every mode with a `workspace-write` sandbox gets both the network and the writable
    /// roots overrides, always (a user's Codex config would add its own otherwise): only
    /// `auto` with network and roots. No overrides for the other sandboxes, nor with no
    /// built-in tools (read-only then). Another spelling or level of `auto` is `auto`.
    /// `cfg.env` wins over twr's own.
    #[test]
    fn workspace_write_modes_pin_the_sandbox_extras() {
        let dir = tempfile::tempdir().unwrap();
        let (wt, common) = worktree(dir.path(), false);
        let cfg = |mode: &str| SpawnConfig {
            cwd: wt.clone(),
            mode: mode.into(),
            repo: Some(dir.path().join("main")),
            env: vec![
                ("HOME".into(), "/nonexistent-twr".into()),
                ("CARGO_HOME".into(), "".into()),
                ("CARGO_TARGET_DIR".into(), "".into()),
                ("npm_config_cache".into(), "".into()),
                ("NPM_CONFIG_CACHE".into(), "".into()),
                ("XDG_DATA_HOME".into(), "".into()),
            ],
            ..Default::default()
        };
        let m = sandbox_overrides(&cfg("auto"), true);
        assert_eq!(m[NETWORK_KEY], true);
        // The shared memory folder, where there is one, comes last.
        let shm = auto_writable_roots(dir.path(), None, no_env);
        let mut want: Vec<PathBuf> = ["worktrees/wt", "objects", "refs", "logs"]
            .iter()
            .map(|d| common.join(d))
            .collect();
        want.extend(shm.iter().cloned());
        assert_eq!(m[WRITABLE_ROOTS_KEY], json!(want));
        assert_eq!(sandbox_overrides(&cfg("AUTO"), true), m);
        let pinned = json!({NETWORK_KEY: false, WRITABLE_ROOTS_KEY: []});
        for other in ["manual", "on-request", "acceptEdits", "never", ""] {
            assert_eq!(
                Value::Object(sandbox_overrides(&cfg(other), true)),
                pinned,
                "{other}"
            );
        }
        for other in [
            "plan",
            "read-only",
            "dontAsk",
            "bypassPermissions",
            "nonsense",
        ] {
            assert!(sandbox_overrides(&cfg(other), true).is_empty(), "{other}");
        }
        for builtin_tools in [vec![], vec!["WebSearch".to_string()]] {
            let orch = SpawnConfig {
                builtin_tools: Some(builtin_tools),
                ..cfg("auto")
            };
            assert!(sandbox_overrides(&orch, true).is_empty());
            assert!(!is_auto_sandbox(&orch));
        }
        // No roots at all, or a command for another box: still an empty list, so the user's
        // own roots do not stay.
        let bare = SpawnConfig {
            cwd: dir.path().join("gone"),
            ..cfg("auto")
        };
        let network_only = json!({NETWORK_KEY: true, WRITABLE_ROOTS_KEY: []});
        assert_eq!(Value::Object(sandbox_overrides(&bare, true)), network_only);
        // Who answers is not the sandbox's business: the same overrides whatever it is.
        for codex_auto in CodexAuto::ALL {
            let c = SpawnConfig {
                codex_auto,
                ..cfg("auto")
            };
            assert_eq!(sandbox_overrides(&c, true), m);
        }
        assert_eq!(
            Value::Object(sandbox_overrides(&cfg("auto"), false)),
            network_only
        );
    }

    #[test]
    fn builtin_groups() {
        assert!(builtin_overrides(None).is_empty());
        let none = builtin_overrides(Some(&[]));
        assert_eq!(none["features.shell_tool"], false);
        assert_eq!(none["features.unified_exec"], false);
        assert_eq!(none["web_search"], "disabled");
        assert_eq!(none["features.multi_agent"], false);
        let shell = builtin_overrides(Some(&["Bash".to_string()]));
        assert!(!shell.contains_key("features.shell_tool"));
        assert_eq!(shell["web_search"], "disabled");
        // A search alone (the orchestrator's): cached results, no live fetches; every other
        // group stays off.
        for name in ["WebSearch", "web_search"] {
            let web = builtin_overrides(Some(&[name.to_string()]));
            assert_eq!(web["web_search"], "cached", "{name}");
            assert_eq!(web["features.shell_tool"], false, "{name}");
            assert_eq!(web["features.multi_agent"], false, "{name}");
            assert_eq!(web["features.apps"], false, "{name}");
        }
        // With WebFetch: Codex's own setting.
        let fetch = builtin_overrides(Some(&["WebSearch".to_string(), "WebFetch".to_string()]));
        assert!(!fetch.contains_key("web_search"));
    }

    /// The sandbox is read-only for a list of built-in tools naming no shell group and no
    /// file-editing tool, whatever the mode; anything else keeps the mode's sandbox.
    #[test]
    fn no_shell_or_edits_means_a_read_only_sandbox() {
        let names = |n: &[&str]| n.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        for list in [
            names(&[]),
            names(&["WebSearch"]),
            names(&["web_search", "image_generation"]),
        ] {
            assert!(no_shell_or_edits(Some(&list)), "{list:?}");
            for mode in ["manual", "auto", "never", "bypassPermissions"] {
                assert_eq!(
                    policy(mode, Some(&list)).unwrap().1,
                    "read-only",
                    "{mode} {list:?}"
                );
            }
        }
        assert!(!no_shell_or_edits(None));
        for list in [
            names(&["Bash"]),
            names(&["WebSearch", "Edit"]),
            names(&["apply_patch"]),
        ] {
            assert!(!no_shell_or_edits(Some(&list)), "{list:?}");
            assert_eq!(
                policy("manual", Some(&list)).unwrap().1,
                "workspace-write",
                "{list:?}"
            );
        }
        assert_eq!(
            policy("bypassPermissions", None).unwrap(),
            ("never", "danger-full-access")
        );
    }

    /// An MCP set that keeps the user's own servers (the orchestrator with full access):
    /// twr's server is added and approved, plugins and apps stay on, and the translator gets
    /// no allowlist; without it, the strict set as before.
    #[test]
    fn keep_own_mcp_adds_twrs_server_without_an_allowlist() {
        let mcp = json!({"mcpServers": {"twr": {"command": "/opt/twr", "args": ["mcp"]}}});
        let strict = SpawnConfig {
            mcp_config: Some(mcp.clone()),
            allowed_tools: vec!["mcp__twr".into()],
            ..Default::default()
        };
        let c = thread_config(&strict).unwrap().unwrap();
        assert_eq!(
            c["mcp_servers"]["twr"]["default_tools_approval_mode"],
            "approve"
        );
        assert_eq!(
            (&c["features.apps"], &c["features.plugins"]),
            (&json!(false), &json!(false))
        );
        assert!(!thread_params(&strict).unwrap().keep_own_mcp);
        let own = SpawnConfig {
            keep_own_mcp: true,
            ..strict
        };
        let c = thread_config(&own).unwrap().unwrap();
        assert_eq!(
            c["mcp_servers"]["twr"]["default_tools_approval_mode"],
            "approve"
        );
        assert!(!c.contains_key("features.apps") && !c.contains_key("features.plugins"));
        assert!(thread_params(&own).unwrap().keep_own_mcp);
    }

    /// What the `auto` sandbox also opens for routine work: `$CARGO_TARGET_DIR` and the
    /// shared memory folder (root's, sticky and writable by all, as `/dev/shm` is). Codex
    /// threads asked to use `/dev/shm`, which the sandbox otherwise replaces with an empty one
    /// of its own. pnpm's store is not among them: pnpm hard-links it into other checkouts.
    #[test]
    fn auto_roots_cover_the_target_dir_and_shared_memory() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().canonicalize().unwrap();
        let home = d.join("home");
        for p in ["home/.local/share/pnpm/store", "target", "shm", "cwd"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let shm = d.join("shm");
        std::fs::set_permissions(&shm, std::fs::Permissions::from_mode(0o1777)).unwrap();
        let cwd = d.join("cwd");
        let tmp = Path::new("/nonexistent/twr-test-tmp");
        let env = |target: Option<PathBuf>| {
            let home = home.clone();
            move |k: &str| match k {
                "HOME" => Some(home.clone().into_os_string()),
                "CARGO_TARGET_DIR" => target.clone().map(PathBuf::into_os_string),
                _ => None,
            }
        };
        assert_eq!(
            writable_roots(&cwd, None, env(None), &shm, tmp),
            std::slice::from_ref(&shm)
        );
        assert_eq!(
            writable_roots(&cwd, None, env(Some(d.join("target"))), &shm, tmp),
            [d.join("target"), shm.clone()]
        );
        // The real one is in the list where it qualifies: a directory, named as it is,
        // root's, sticky and writable by all.
        use std::os::unix::fs::MetadataExt as _;
        let real = Path::new(SHARED_MEMORY);
        let plain = tempfile::tempdir().unwrap();
        let qualifies = real.canonicalize().is_ok_and(|c| c == real)
            && std::fs::metadata(real)
                .is_ok_and(|m| m.is_dir() && m.uid() == 0 && m.mode() & 0o1002 == 0o1002);
        let want: Vec<PathBuf> = qualifies.then(|| real.to_path_buf()).into_iter().collect();
        assert_eq!(auto_writable_roots(plain.path(), None, no_env), want);
    }

    /// A root a variable names must be there as named, outside anything the sandbox can
    /// write: Codex's sandbox finds its roots again for each command, so one the agent could
    /// swap for a link (a target dir in the worktree, in `/tmp`, in `/dev/shm`) would let the
    /// next command write wherever the link points, such as the repository's `.git/hooks`.
    /// The review's case: `CARGO_TARGET_DIR=<worktree>/target`, replaced by a link to
    /// `hooks`.
    #[test]
    fn named_roots_cannot_be_redirected_by_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        let (wt, common) = worktree(dir.path(), false);
        let d = dir.path().canonicalize().unwrap();
        let home = d.join("home");
        for p in ["home/.npm/inner", "tmp/t", "shm/t", "target", "elsewhere"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let main = d.join("main");
        let repo = Some(main.as_path());
        let git: Vec<PathBuf> = ["worktrees/wt", "objects", "refs", "logs"]
            .iter()
            .map(|x| common.join(x))
            .collect();
        let (shm, tmp) = (d.join("shm"), d.join("tmp"));
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&shm, std::fs::Permissions::from_mode(0o1777)).unwrap();
        }
        let roots_with = |target: &Path, home_known: bool| {
            let home = home.clone();
            let target = target.to_path_buf();
            let env = move |k: &str| match k {
                "HOME" if home_known => Some(home.clone().into_os_string()),
                "CARGO_TARGET_DIR" => Some(target.clone().into_os_string()),
                _ => None,
            };
            writable_roots(&wt, repo, env, &shm, &tmp)
        };
        let base = {
            let mut b = git.clone();
            b.push(home.join(".npm"));
            b.push(shm.clone());
            b
        };
        let with = |extra: PathBuf| {
            let mut b = git.clone();
            b.push(extra);
            b.push(home.join(".npm"));
            b.push(shm.clone());
            b
        };
        assert_eq!(roots_with(&d.join("target"), true), with(d.join("target")));
        // A link in the worktree to the git dir's hooks, or one anywhere on the way.
        std::os::unix::fs::symlink(common.join("hooks"), wt.join("target")).unwrap();
        assert_eq!(roots_with(&wt.join("target"), true), base);
        std::os::unix::fs::symlink(d.join("elsewhere"), d.join("link")).unwrap();
        assert_eq!(roots_with(&d.join("link"), true), base);
        // In what the sandbox can write, or in the git dir.
        std::fs::create_dir_all(wt.join("build")).unwrap();
        for inside in [
            wt.join("build"),
            d.join("tmp/t"),
            d.join("shm/t"),
            common.join("hooks"),
            home.join(".npm/inner"),
        ] {
            assert_eq!(roots_with(&inside, true), base, "{}", inside.display());
        }
        // Not named as it is (`..`), or with no home to check against.
        assert_eq!(roots_with(&d.join("elsewhere/../target"), true), base);
        let mut no_home = git.clone();
        no_home.push(shm.clone());
        assert_eq!(roots_with(&d.join("target"), false), no_home);
    }

    /// What another user could replace is no root: a named folder (or one above it) that
    /// every user may write to without the sticky bit, or that another user owns, even
    /// sticky; a shared memory folder that is not sticky, or holds one of the repository's
    /// checkouts. A worktree of the repository put in `/dev/shm` would otherwise be writable.
    #[test]
    fn roots_others_could_replace_or_that_hold_a_checkout_are_left_out() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
        };
        let dir = tempfile::tempdir().unwrap();
        let (wt, common) = worktree(dir.path(), false);
        let d = dir.path().canonicalize().unwrap();
        let home = d.join("home");
        for p in ["home", "open/cache", "sticky/cache", "shm"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let (shm, tmp) = (d.join("shm"), d.join("tmp"));
        mode(&shm, 0o1777);
        let main = d.join("main");
        let repo = Some(main.as_path());
        let git: Vec<PathBuf> = ["worktrees/wt", "objects", "refs", "logs"]
            .iter()
            .map(|x| common.join(x))
            .collect();
        let roots_with = |target: &Path| {
            let home = home.clone();
            let target = target.to_path_buf();
            let env = move |k: &str| match k {
                "HOME" => Some(home.clone().into_os_string()),
                "CARGO_TARGET_DIR" => Some(target.clone().into_os_string()),
                _ => None,
            };
            writable_roots(&wt, repo, env, &shm, &tmp)
        };
        let mut only_shm = git.clone();
        only_shm.push(shm.clone());
        // Writable by all, not sticky: anyone could swap `cache` for a link.
        mode(&d.join("open"), 0o777);
        assert_eq!(roots_with(&d.join("open/cache")), only_shm);
        // Sticky above it is fine: only its owner (the user) can replace `cache`.
        mode(&d.join("sticky"), 0o1777);
        let mut want = git.clone();
        want.push(d.join("sticky/cache"));
        want.push(shm.clone());
        assert_eq!(roots_with(&d.join("sticky/cache")), want);
        // Writable by all itself: still the user's, and sticky, so it passes; without the
        // sticky bit it does not.
        mode(&d.join("sticky/cache"), 0o1777);
        assert_eq!(roots_with(&d.join("sticky/cache")), want);
        mode(&d.join("sticky/cache"), 0o777);
        assert_eq!(roots_with(&d.join("sticky/cache")), only_shm);
        // In another checkout of the repository (the main one).
        std::fs::create_dir_all(main.join("target")).unwrap();
        assert_eq!(roots_with(&main.join("target")), only_shm);
        // A shared memory folder that is not sticky, or that holds a worktree of the
        // repository (git's record names it), is left out.
        mode(&shm, 0o777);
        assert_eq!(roots_with(&d.join("none")), git);
        mode(&shm, 0o1777);
        let other = shm.join("other");
        std::fs::create_dir_all(common.join("worktrees/other")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(
            common.join("worktrees/other/gitdir"),
            format!("{}\n", other.join(".git").display()),
        )
        .unwrap();
        assert_eq!(roots_with(&d.join("none")), git);
    }

    /// The review's round 4 cases. A thread in the main checkout (whose git dir lies in its
    /// cwd, so it gets no git roots) still keeps the repository's other worktrees out: one in
    /// the shared memory folder leaves that out. A named root holding `$TMPDIR`, even one not
    /// made yet, is left out (a folder between them could become a link), and with a relative
    /// `$TMPDIR` no named root is opened at all.
    #[test]
    fn checkouts_and_tmpdir_are_kept_out_from_every_side() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let (_, common) = worktree(dir.path(), false);
        let d = dir.path().canonicalize().unwrap();
        let home = d.join("home");
        for p in ["home", "shm", "cache/build", "nowt"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let (shm, tmp) = (d.join("shm"), d.join("tmp"));
        std::fs::set_permissions(&shm, std::fs::Permissions::from_mode(0o1777)).unwrap();
        let main = d.join("main");
        let repo = Some(main.as_path());
        let roots_with = |cwd: &Path, vars: Vec<(&'static str, String)>| {
            let home = home.clone();
            let env = move |k: &str| match k {
                "HOME" => Some(home.clone().into_os_string()),
                _ => vars
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.clone().into()),
            };
            writable_roots(cwd, repo, env, &shm, &tmp)
        };
        let target = d.join("cache/build");
        let target_var = ("CARGO_TARGET_DIR", target.display().to_string());
        // The main checkout: no git roots, the target and the shared memory folder.
        assert_eq!(
            roots_with(&main, vec![target_var.clone()]),
            [target.clone(), shm.clone()]
        );
        // A worktree of the repository in the shared memory folder.
        let other = shm.join("other");
        std::fs::create_dir_all(common.join("worktrees/other")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(
            common.join("worktrees/other/gitdir"),
            format!("{}\n", other.join(".git").display()),
        )
        .unwrap();
        assert_eq!(
            roots_with(&main, vec![target_var.clone()]),
            std::slice::from_ref(&target)
        );
        std::fs::remove_dir_all(common.join("worktrees/other")).unwrap();
        // `$TMPDIR` below the target: the target is left out.
        std::fs::create_dir_all(target.join("temp/session")).unwrap();
        let tmpdir = ("TMPDIR", target.join("temp/session").display().to_string());
        assert_eq!(
            roots_with(&main, vec![target_var.clone(), tmpdir]),
            std::slice::from_ref(&shm)
        );
        // `$TMPDIR` in the shared memory folder: that is left out.
        std::fs::create_dir_all(shm.join("user/temp")).unwrap();
        let in_shm = ("TMPDIR", shm.join("user/temp").display().to_string());
        assert_eq!(
            roots_with(&main, vec![target_var.clone(), in_shm]),
            std::slice::from_ref(&target)
        );
        // A `$TMPDIR` not named as it is (relative, not made yet, `..` after a folder that
        // is not there): neither named roots nor shared memory.
        for odd in [
            "../scratch".to_string(),
            target.join("later/session").display().to_string(),
            format!("{}/missing/../cache/build/temp/session", d.display()),
        ] {
            let vars = vec![target_var.clone(), ("TMPDIR", odd.clone())];
            assert!(roots_with(&main, vars).is_empty(), "{odd}");
        }
        // A repository whose git dir can't be found: nothing but what twr found itself.
        let gone = d.join("gone");
        let env = |k: &str| match k {
            "HOME" => Some(home.clone().into_os_string()),
            _ => None,
        };
        assert!(writable_roots(&d.join("nowt"), Some(&gone), env, &shm, &tmp).is_empty());
    }

    /// A git dir that lives apart from its main checkout (`git init --separate-git-dir`): git
    /// can't find that checkout, so twr can't keep it out, and opens no named root and no
    /// shared memory folder (which could hold it); the worktree's own git metadata stays
    /// writable. The review's case: the project's `repo` is a linked checkout.
    #[test]
    fn a_main_checkout_twr_cannot_find_opens_no_optional_root() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().canonicalize().unwrap();
        let git = d.join("gitdata");
        for p in [
            "gitdata/objects",
            "gitdata/refs",
            "gitdata/logs",
            "gitdata/hooks",
            "home",
            "shm/main",
            "target",
        ] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        std::fs::write(
            d.join("shm/main/.git"),
            format!("gitdir: {}\n", git.display()),
        )
        .unwrap();
        let shm = d.join("shm");
        std::fs::set_permissions(&shm, std::fs::Permissions::from_mode(0o1777)).unwrap();
        // Two linked checkouts: the project's (`linked`) and the thread's (`wt`).
        for name in ["linked", "wt"] {
            let record = git.join("worktrees").join(name);
            std::fs::create_dir_all(&record).unwrap();
            std::fs::write(record.join("commondir"), "../..\n").unwrap();
            let checkout = d.join(name);
            std::fs::create_dir_all(&checkout).unwrap();
            std::fs::write(
                record.join("gitdir"),
                format!("{}\n", checkout.join(".git").display()),
            )
            .unwrap();
            std::fs::write(
                checkout.join(".git"),
                format!("gitdir: {}\n", record.display()),
            )
            .unwrap();
        }
        let home = d.join("home");
        let target = d.join("target");
        let env = |k: &str| match k {
            "HOME" => Some(home.clone().into_os_string()),
            "CARGO_TARGET_DIR" => Some(target.clone().into_os_string()),
            _ => None,
        };
        let linked = d.join("linked");
        let roots = writable_roots(&d.join("wt"), Some(&linked), env, &shm, &d.join("tmp"));
        let want: Vec<PathBuf> = ["worktrees/wt", "objects", "refs", "logs"]
            .iter()
            .map(|x| git.join(x))
            .collect();
        assert_eq!(roots, want);
    }

    /// The repository's worktree records must all be read to know its checkouts: a records
    /// folder that can't be listed, or a record whose `gitdir` can't be read (not UTF-8,
    /// unreadable), opens no named root and no shared memory folder. A record whose worktree
    /// is gone still keeps its path out.
    #[test]
    fn unreadable_worktree_records_open_no_optional_root() {
        use std::os::unix::ffi::OsStrExt as _;
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
        };
        let dir = tempfile::tempdir().unwrap();
        let (_, common) = worktree(dir.path(), false);
        let d = dir.path().canonicalize().unwrap();
        for p in ["home", "shm"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let (shm, tmp) = (d.join("shm"), d.join("tmp"));
        mode(&shm, 0o1777);
        let main = d.join("main");
        let home = d.join("home");
        let env = |k: &str| match k {
            "HOME" => Some(home.clone().into_os_string()),
            _ => None,
        };
        let roots = || writable_roots(&main, Some(&main), env, &shm, &tmp);
        assert_eq!(roots(), std::slice::from_ref(&shm));
        // A record naming a worktree in the shared memory folder that is gone: kept out.
        let gone = common.join("worktrees/gone");
        std::fs::create_dir_all(&gone).unwrap();
        std::fs::write(
            gone.join("gitdir"),
            format!("{}\n", shm.join("x/.git").display()),
        )
        .unwrap();
        assert!(roots().is_empty());
        std::fs::remove_dir_all(&gone).unwrap();
        // A relative record of a worktree that is gone, and one reached through a link.
        std::fs::create_dir_all(&gone).unwrap();
        std::fs::write(gone.join("gitdir"), "../../../../shm/y/.git\n").unwrap();
        assert!(roots().is_empty());
        std::fs::remove_dir_all(&gone).unwrap();
        let elsewhere = d.join("records/linked");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(
            elsewhere.join("gitdir"),
            format!("{}\n", shm.join("z/.git").display()),
        )
        .unwrap();
        std::os::unix::fs::symlink(&elsewhere, common.join("worktrees/linked")).unwrap();
        assert!(roots().is_empty());
        std::fs::remove_file(common.join("worktrees/linked")).unwrap();
        // A `gitdir` that is not UTF-8.
        let odd = common.join("worktrees/odd");
        std::fs::create_dir_all(&odd).unwrap();
        std::fs::write(
            odd.join("gitdir"),
            std::ffi::OsStr::from_bytes(b"/\xff/.git\n").as_bytes(),
        )
        .unwrap();
        assert!(roots().is_empty());
        std::fs::remove_dir_all(&odd).unwrap();
        assert_eq!(roots(), std::slice::from_ref(&shm));
        // A records folder that can't be listed (root reads it anyway).
        if twr_core::paths::effective_uid() != 0 {
            mode(&common.join("worktrees"), 0o300);
            let r = roots();
            mode(&common.join("worktrees"), 0o755);
            assert!(r.is_empty(), "{r:?}");
        }
    }

    /// No root may hold the home folder, the worktree or the repository's git dir: a
    /// `CARGO_TARGET_DIR` (or a cache variable) pointing at one of them, or above one, would
    /// open them all to the sandbox.
    #[test]
    fn auto_roots_never_hold_home_the_worktree_or_the_git_dir() {
        let dir = tempfile::tempdir().unwrap();
        let (wt, common) = worktree(dir.path(), false);
        let d = dir.path().canonicalize().unwrap();
        let home = d.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let main = d.join("main");
        let repo = Some(main.as_path());
        let git = ["worktrees/wt", "objects", "refs", "logs"].map(|x| common.join(x));
        for bad in [
            home.clone(),
            d.clone(),
            wt.clone(),
            main.clone(),
            common.clone(),
            PathBuf::from("/"),
        ] {
            let env = |k: &str| match k {
                "HOME" => Some(home.clone().into_os_string()),
                "CARGO_TARGET_DIR" | "npm_config_cache" => Some(bad.clone().into_os_string()),
                _ => None,
            };
            assert_eq!(roots(&wt, repo, env), git, "{}", bad.display());
        }
        // A folder beside them is fine.
        let beside = d.join("target");
        std::fs::create_dir_all(&beside).unwrap();
        let env = |k: &str| match k {
            "HOME" => Some(home.clone().into_os_string()),
            "CARGO_TARGET_DIR" => Some(beside.clone().into_os_string()),
            _ => None,
        };
        assert!(roots(&wt, repo, env).contains(&beside));
    }

    /// `[codex] auto` decides who answers what an `auto` thread's sandbox does not allow, and
    /// nothing else: other modes, and an `auto` thread without built-in tools (read-only
    /// sandbox), keep their policy and the reviewer `user`.
    #[test]
    fn codex_auto_picks_the_approval_policy_and_reviewer_of_auto() {
        // With an empty config: Codex's reviewer for `auto`, and only for `auto`.
        let default = twr_core::config::Config::default().codex_auto(None);
        assert_eq!(default, CodexAuto::AutoReview);
        let sent = |mode: &str| {
            let p = thread_params(&SpawnConfig {
                mode: mode.into(),
                codex_auto: default,
                ..Default::default()
            })
            .unwrap()
            .params;
            (
                p["approvalPolicy"].clone(),
                p["approvalsReviewer"].clone(),
                p["sandbox"].clone(),
            )
        };
        assert_eq!(
            sent("auto"),
            (
                json!("on-request"),
                json!("auto_review"),
                json!("workspace-write")
            )
        );
        for (mode, approval, sandbox) in [
            ("plan", "untrusted", "read-only"),
            ("read-only", "on-request", "read-only"),
            ("dontAsk", "never", "read-only"),
        ] {
            assert_eq!(
                sent(mode),
                (json!(approval), json!("user"), json!(sandbox)),
                "{mode}"
            );
        }
        let cfg = |mode: &str, codex_auto| SpawnConfig {
            mode: mode.into(),
            codex_auto,
            ..Default::default()
        };
        let ws = "workspace-write";
        for (codex_auto, want) in [
            (CodexAuto::Ask, ("on-request", "user", ws)),
            (CodexAuto::AutoReview, ("on-request", "auto_review", ws)),
            (CodexAuto::Never, ("never", "user", ws)),
        ] {
            assert_eq!(run_policy(&cfg("auto", codex_auto)).unwrap(), want);
            assert_eq!(run_policy(&cfg("Auto", codex_auto)).unwrap(), want);
            for (mode, approval, sandbox) in [
                ("manual", "untrusted", ws),
                ("on-request", "on-request", ws),
                ("never", "never", ws),
                ("plan", "untrusted", "read-only"),
                ("read-only", "on-request", "read-only"),
                ("dontAsk", "never", "read-only"),
                ("bypassPermissions", "never", "danger-full-access"),
            ] {
                assert_eq!(
                    run_policy(&cfg(mode, codex_auto)).unwrap(),
                    (approval, "user", sandbox),
                    "{mode} {codex_auto:?}"
                );
            }
            let no_tools = SpawnConfig {
                builtin_tools: Some(vec![]),
                ..cfg("auto", codex_auto)
            };
            assert_eq!(
                run_policy(&no_tools).unwrap(),
                ("on-request", "user", "read-only")
            );
            assert!(run_policy(&cfg("nonsense", codex_auto)).is_err());
        }
        assert_eq!(
            run_note(&cfg("auto", CodexAuto::Ask)),
            mode_note("auto", None)
        );
        let note = run_note(&cfg("auto", CodexAuto::AutoReview)).unwrap();
        assert!(note.contains("approvalsReviewer auto_review"), "{note}");
        let note = run_note(&cfg("auto", CodexAuto::Never)).unwrap();
        assert!(note.contains("approvalPolicy never"), "{note}");
        assert_eq!(run_note(&cfg("manual", CodexAuto::Never)), None);
    }

    /// The orchestrator's Codex runs with Codex's memories off (checked with Codex 0.162.1:
    /// each key is a boolean it checks); other threads send none of the keys.
    #[test]
    fn native_memory_off_turns_codex_memories_off() {
        let orch = SpawnConfig {
            mode: "manual".into(),
            native_memory_off: true,
            ..Default::default()
        };
        let p = thread_params(&orch).unwrap().params;
        for key in MEMORY_OFF {
            assert_eq!(p["config"][*key], json!(false), "{key}");
        }
        let worker = SpawnConfig {
            mode: "manual".into(),
            ..Default::default()
        };
        let p = thread_params(&worker).unwrap().params;
        let config = p.get("config").cloned().unwrap_or_default();
        for key in MEMORY_OFF {
            assert!(config.get(*key).is_none(), "{key}");
        }
    }

    /// What `thread/start` carries for each setting: the policy and reviewer, and the sandbox
    /// note in the developer instructions of an `auto` thread only, after twr's own text.
    #[test]
    fn auto_threads_start_with_their_reviewer_and_the_sandbox_note() {
        let cfg = |mode: &str, codex_auto, append: Option<&str>| SpawnConfig {
            mode: mode.into(),
            codex_auto,
            system_append: append.map(str::to_string),
            ..Default::default()
        };
        let params = |c: &SpawnConfig| thread_params(c).unwrap().params;
        let p = params(&cfg("auto", CodexAuto::AutoReview, None));
        assert_eq!(
            (&p["approvalPolicy"], &p["approvalsReviewer"], &p["sandbox"]),
            (
                &json!("on-request"),
                &json!("auto_review"),
                &json!("workspace-write")
            )
        );
        assert_eq!(p["developerInstructions"], AUTO_SANDBOX_NOTE);
        let p = params(&cfg("auto", CodexAuto::Never, Some("be brief")));
        assert_eq!(
            (&p["approvalPolicy"], &p["approvalsReviewer"]),
            (&json!("never"), &json!("user"))
        );
        assert_eq!(
            p["developerInstructions"],
            format!("be brief\n\n{AUTO_SANDBOX_NOTE}")
        );
        let p = params(&cfg("manual", CodexAuto::AutoReview, Some("be brief")));
        assert_eq!(
            (&p["approvalPolicy"], &p["approvalsReviewer"]),
            (&json!("untrusted"), &json!("user"))
        );
        assert_eq!(p["developerInstructions"], "be brief");
        assert!(params(&cfg("manual", CodexAuto::Ask, None))
            .get("developerInstructions")
            .is_none());
        let open = thread_params(&cfg("auto", CodexAuto::Never, None)).unwrap();
        assert!(open.mode_note.unwrap().contains("approvalPolicy never"));
    }

    /// `twr attach` runs the interactive CLI with the same policy, and the reviewer `user`: an
    /// `auto_review` thread attached asks the user at the terminal, as twr would record none
    /// of the reviewer's decisions there.
    #[test]
    fn attach_passes_the_reviewer_and_policy_of_codex_auto() {
        let args = |mode: &str, codex_auto| {
            let cfg = SpawnConfig {
                mode: mode.into(),
                codex_auto,
                ..Default::default()
            };
            let cmd = CodexAdapter::with_bin("codex")
                .attach_command(&cfg, "sess-1")
                .unwrap();
            cmd.get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let has = |a: &[String], pair: [&str; 2]| a.windows(2).any(|w| w == pair);
        let a = args("auto", CodexAuto::AutoReview);
        assert!(has(&a, ["--ask-for-approval", "on-request"]), "{a:?}");
        assert!(has(&a, ["-c", "approvals_reviewer=\"user\""]), "{a:?}");
        assert!(!a.iter().any(|x| x.contains("auto_review")), "{a:?}");
        let a = args("auto", CodexAuto::Never);
        assert!(has(&a, ["--ask-for-approval", "never"]), "{a:?}");
        assert!(has(&a, ["-c", "approvals_reviewer=\"user\""]), "{a:?}");
        let a = args("manual", CodexAuto::AutoReview);
        assert!(has(&a, ["--ask-for-approval", "untrusted"]), "{a:?}");
        assert!(has(&a, ["-c", "approvals_reviewer=\"user\""]), "{a:?}");
    }

    #[test]
    fn exe_is_not_reported_for_scripts() {
        let dir = std::env::temp_dir().join(format!("twr-codex-exe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("script");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        let binary = dir.join("binary");
        std::fs::write(&binary, [0x7f, b'E', b'L', b'F']).unwrap();
        assert_eq!(exe_of(&script, Some(&script)), None);
        assert_eq!(
            exe_of(&binary, Some(&binary)),
            Some(binary.to_string_lossy().into_owned())
        );
        // A bare name is recorded as named, once it resolved to a binary.
        assert_eq!(
            exe_of(Path::new("codex"), Some(&binary)),
            Some("codex".to_string())
        );
        assert_eq!(exe_of(Path::new("/nonexistent/codex"), None), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

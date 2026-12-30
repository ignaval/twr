//! Slash commands of the input line: `/open`, `/back`, `/unsend`, `/mode`, `/model`,
//! `/account`, `/accounts`, `/rename`, `/orch`, `/access`, `/new`, `/review`, `/implement`, `/loop`,
//! `/park`, `/resume`,
//! `/compact-context`,
//! `/stop`, `/pin`, `/delete`, `/trash`, `/attach`,
//! `/parked`, `/sidebar`, `/spaces`, `/focus`, `/grid`, `/decisions`, `/mouse`, `/read`, `/ws`,
//! `/settings`, `/help`, `/quit`. Pure parsing, the
//! suggestions of the popup above the input line ([`suggest`]) and Tab completion;
//! `the client` turns a parsed command into actions, confirmations or a status line. The same
//! popup completes an `@` mention of a worker thread anywhere in a message ([`mention`]).
//!
//! A line that starts with `/` is a command and never a message: an unknown one is an error
//! in the status bar. `//` at the start says the rest as a message (`//tmp is full` says
//! `/tmp is full`).

/// A responsive client's selected pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize)]
pub enum CompactPane {
    #[default]
    Chat,
    Needs,
    Threads,
}

/// One parsed command.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", content = "args")]
pub enum Slash {
    /// Show a private one-time code to use this terminal host as a runner.
    Runner,
    /// Pair a phone: a private invitation (QR code, link, code) with this access level
    /// (`read-only`, `operate`, `terminal`, `admin`), or a choice of one when `None`.
    Phone { level: Option<String> },
    /// `/clear`: reset the orchestrator without carrying the conversation over.
    Clear,
    /// `/open [thread]`: talk to a worker thread directly (dive in); default: the selected card.
    Open(Option<String>),
    /// `/back`: back to the orchestrator conversation.
    Back,
    /// `/unsend`: take back the last message sent, while it still can be (as Esc twice on an
    /// empty line).
    Unsend,
    /// `/mode [thread] <mode>`: set a thread's permission mode (in a dive the thread may be
    /// left out).
    Mode {
        /// The thread; `None` = the one dived into.
        thread: Option<String>,
        /// The mode id.
        mode: String,
    },
    /// `/model <thread> [model] [--effort e] [--runtime r]`: show a thread's model and
    /// reasoning effort, or set either one (`default` or blank: the runtime's default; the hub
    /// checks the effort), or move the thread to another runtime. The first word is always the
    /// thread, as in `twr model`; in a dive it may be left out when no model is given
    /// (`/model`, `/model --effort high`).
    Model {
        /// The thread; `None` = the one dived into.
        thread: Option<String>,
        /// The model, as typed; `None` keeps it (on another runtime: that runtime's default).
        model: Option<String>,
        /// The reasoning effort, as typed; `None` keeps it (on another runtime: that
        /// runtime's default).
        effort: Option<String>,
        /// The runtime to move the thread to, as typed (the hub checks it); `None` keeps it.
        runtime: Option<String>,
    },
    /// `/account [thread] [name] [--outside-pin]`: show the account a thread runs on, or move
    /// it to account `name` (`thread.set_model {account}`: a new session with a handoff, even
    /// on the same runtime; `--outside-pin` leaves the thread's or its project's pin). One
    /// word is a thread, but in a dive the account to move to unless it names a thread and no
    /// account of the dived thread's runtime (`the client` decides).
    Account {
        /// The thread; `None` = the one dived into, else the selected one.
        thread: Option<String>,
        /// The account to move to; `None` shows the thread's.
        account: Option<String>,
        /// Leave the thread's or its project's pin (`outside_pin`).
        outside_pin: bool,
    },
    /// `/account add <runtime> <name>`: the `twr account add` command to run in another
    /// terminal (its login needs the terminal).
    AccountAdd {
        /// The runtime, as typed.
        runtime: String,
        /// The account's name, as typed.
        name: String,
    },
    /// `/accounts`: every runtime's accounts and their logins.
    Accounts,
    /// `/rename [thread] <name>`: give a worker thread a new name (in a dive the thread may
    /// be left out).
    Rename {
        /// The thread; `None` = the one dived into.
        thread: Option<String>,
        /// The new name, as typed (the hub checks it).
        name: String,
    },
    /// `/orch <runtime> [model]` (alias `/orchestrator`): switch the orchestrator.
    Orch {
        /// Runtime.
        runtime: String,
        /// Model; `None` = the runtime's default.
        model: Option<String>,
    },
    /// `/orch` without arguments: pick the runtime to switch the orchestrator to.
    OrchPick,
    /// `/access [limited|full]`: show the orchestrator's access level, or set it
    /// (`orchestrator.access`; `full` asks first, `the client`).
    Access(Option<String>),
    /// `/new <project> [--runtime r] [--name n] [--account a [--outside-pin]] [--implement
    /// [--setup] <task>]`: a new thread; with `--implement`, one whose first prompt is the task,
    /// run as an implementation loop (`thread.new {loop: {kind: implement, setup?}}`).
    New {
        /// A configured project name or a path.
        project: String,
        /// Runtime (default: the project's).
        runtime: Option<String>,
        /// Thread name (default: derived from the project).
        name: Option<String>,
        /// The account (a name, a glob or a comma-separated list; default: the project's pin,
        /// else the runtime's default account).
        account: Option<String>,
        /// Open it on `account` although the project's pin leaves it out (`outside_pin`).
        outside_pin: bool,
        /// Run the task as an implementation loop (`--implement`).
        implement: bool,
        /// With `implement`: show the setup card first (`--setup`).
        setup: bool,
        /// With `implement`: the task, the words after the project (required).
        task: Option<String>,
    },
    /// `/review [thread] [--setup] [--once] [--scope s] [--profile p] [--reviewer r]
    /// [--implementer m] [--workers w] [--commit c]`: start a review loop on a thread's work
    /// (`loop.request {kind: review}`; `--once`: a single pass, `once: true`). The hub decides whether it starts on the saved settings or raises the
    /// setup card; every value is checked here with the loop settings' own parsers, so a typo
    /// is a usage error.
    Review {
        /// The thread; `None` = the one dived into, else the selected one.
        thread: Option<String>,
        /// Show the setup card first, even with saved settings that hold.
        setup: bool,
        /// A single pass: one review, its triage, the report (`--once`).
        once: bool,
        /// The scope, as [`crate::loops::settings::Scope`] writes it (`branch`,
        /// `uncommitted`, `since <ref>`, `last <n>`).
        scope: Option<String>,
        /// This run's profile.
        profile: Option<String>,
        /// This run's reviewer (`runtime[:account]/model`).
        reviewer: Option<String>,
        /// This run's implementer (`thread` or `runtime[:account]/model[:effort]`).
        implementer: Option<String>,
        /// This run's workers (`model[:effort]`).
        workers: Option<String>,
        /// This run's commit (`match` or `none`).
        commit: Option<String>,
    },
    /// `/implement [thread] [--setup] [--profile p] [--reviewer r] [--implementer m]
    /// [--workers w] [--commit c] [--plan-check v] [task…]`: start an implementation loop on a
    /// thread (`loop.request {kind: implement, task?}`). The parser can't know which words
    /// name a thread: it keeps them, as typed, for [`implement_target`] to split into the
    /// thread and the task. Every flag value is checked with the loop settings' own parsers.
    /// After `--`, every word is the task's.
    Implement {
        /// The words that are no flag, in order: a thread first, perhaps, then the task.
        words: Vec<String>,
        /// Show the setup card first, even with saved settings that hold.
        setup: bool,
        /// This run's profile.
        profile: Option<String>,
        /// This run's reviewer (`runtime[:account]/model`).
        reviewer: Option<String>,
        /// This run's implementer (`thread` or `runtime[:account]/model[:effort]`).
        implementer: Option<String>,
        /// This run's workers (`model[:effort]`).
        workers: Option<String>,
        /// This run's commit (`end`, `per-round` or `none`).
        commit: Option<String>,
        /// This run's plan check (`contracts`, `always` or `never`).
        plan_check: Option<String>,
    },
    /// `/loop [thread] [status|pause|resume|stop|skip]`, `/loop settings [--project p]`: a
    /// thread's loop (`loop.get`, `loop.control`), or the saved loop settings (bare `/loop` is
    /// `status`). It never starts a loop: `/review` and `/implement` do.
    Loop {
        /// The thread; `None` = the one dived into, else the selected one (`settings`: none).
        thread: Option<String>,
        /// What to do.
        action: LoopAction,
        /// `settings` of one project (`--project`).
        project: Option<String>,
    },
    /// `/park [thread]`.
    Park(Option<String>),
    /// `/resume [thread]`.
    Resume(Option<String>),
    /// `/trim [thread]`: delete the build output of a thread's worktree (`thread.trim`).
    Trim(Option<String>),
    /// `/compact-context [thread]`: compact a thread's context (`thread.compact`, what the
    /// agent's own `/compact` does; `/compact` is the TUI's phone layout).
    CompactContext(Option<String>),
    /// `/stop [thread]`.
    Stop(Option<String>),
    /// `/pin [thread]`: pin or unpin a thread's card (default: the selected one).
    Pin(Option<String>),
    /// `/delete <thread>...`: ask the hub to delete one or more threads (`thread.delete`); it
    /// raises one delete card for all of them, and nothing goes until the user answers Delete
    /// on it; then they go to the trash.
    Delete(Vec<String>),
    /// `/land [thread]`: ask the hub to merge a thread's branch into its base
    /// (`thread.land`); it raises a land card, and nothing merges until the user answers Land.
    Land(Option<String>),
    /// `/trash ...`: list the trash, purge items now, or restore a deleted thread.
    Trash(TrashCmd),
    /// `/attach [thread]`.
    Attach(Option<String>),
    /// `/parked [on|off]`: list parked threads among the cards or hide them; `None` toggles.
    Parked(Option<bool>),
    /// `/sidebar [on|off]`: show or hide the sidebar (Ctrl-B); `None` toggles.
    Sidebar(Option<bool>),
    /// `/compact [on|off]`: the compact layout, one screen at a time; `None` toggles.
    Compact(Option<bool>),
    /// `/c`, `/n`, `/t`: the compact layout's screen.
    Pane(CompactPane),
    /// `/focus [on|off]`: list working threads and threads needing attention; `None` toggles.
    Focus(Option<bool>),
    /// `/grid`: the grid view, or back to the stack view (as Ctrl-G).
    Grid,
    /// `/decisions`: open the decisions overlay, or close it.
    Decisions,
    /// `/mouse [on|off]`: take the mouse (select and copy in the TUI) or leave it to the
    /// terminal; `None` toggles.
    Mouse(Option<bool>),
    /// `/suggest [on|off]`: next-message suggestions for this TUI (`the client`).
    Suggest(Option<bool>),
    /// `/summaries [on|off]`: summaries of the threads' routine updates for this TUI
    /// (`the client`).
    Summaries(Option<bool>),
    /// `/read ...`: read the conversation aloud on the speakers connected to the hub
    /// (`docs/read-aloud.md`, [`crate::speech`]), or control them.
    Read {
        /// What to do.
        cmd: ReadCmd,
        /// `--on <speaker>`: only that speaker (its name or device); `None`: every one.
        on: Option<String>,
    },
    /// `/ws [name]` (alias `/workspace`): list the workspaces, or switch to one (a new name
    /// asks to create it).
    Ws(Option<String>),
    /// `/ws new [name]`: create a workspace and switch to it; without a name, ask for it
    /// (the new-workspace dialog, `the client`).
    WsNew(Option<String>),
    /// `/ws menu [name]`: the workspace menu of one (the current one without a name): open,
    /// rename, make default, delete (`the client`).
    WsMenu(Option<String>),
    /// `/ws rename [name] <new>`: rename one (the current one without a name), asking first.
    WsRename(Option<String>, String),
    /// `/ws rm <name>` (or `delete`): what deleting it would remove, and Delete to do it.
    WsRm(String),
    /// `/spaces [on|off]`: the same as `/sidebar` (Ctrl-T); `None` toggles.
    Spaces(Option<bool>),
    /// `/settings`: the settings overlay (`the client`).
    Settings,
    /// `/help`.
    Help,
    /// `/quit`: leave the TUI (as Ctrl-C).
    Quit,
}

/// What `/trash` does.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", content = "args")]
pub enum TrashCmd {
    /// `/trash` (or `/trash list`, `/trash ls`): show the trash (`trash.list`).
    List,
    /// `/trash empty <item>...` or `/trash empty --all`: purge items now (`trash.empty`,
    /// asks y first).
    Empty {
        /// Items as typed (an id, a unique end of one, or a thread name).
        items: Vec<String>,
        /// Every item.
        all: bool,
    },
    /// `/trash restore <item> [as <name>]`: bring a deleted thread back, copied from the item,
    /// which stays until purged (`trash.restore`).
    Restore {
        /// The item as typed.
        item: String,
        /// The name to restore it under.
        as_name: Option<String>,
    },
}

/// What `/read` does ([`Slash::Read`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", content = "args")]
pub enum ReadCmd {
    /// `/read on`: live mode, every new message of the orchestrator read as it comes.
    On,
    /// `/read off`: live mode off.
    Off,
    /// `/read [N] [--orch]`: the last `n` messages (1 to [`READ_MAX`]; alone, 1), oldest
    /// first, of the thread dived into, or with `orch` (or outside a dive) the orchestrator's.
    Last {
        /// How many.
        n: u32,
        /// The orchestrator's, even in a dive.
        orch: bool,
    },
    /// `/read stop`: stop now and empty the queue.
    Stop,
    /// `/read pause`.
    Pause,
    /// `/read resume`.
    Resume,
    /// `/read skip`: end the message being read.
    Skip,
    /// `/read status`: the speakers connected, as last polled.
    Status,
    /// `/read voice <name>`: the speakers' voice.
    Voice(String),
    /// `/read rate <wpm>`: their speed, [`RATE_MIN`] to [`RATE_MAX`] words per minute.
    Rate(u32),
    /// `/read this`: the long message selected in the conversation.
    This,
}

/// The most messages `/read N` reads (the hub's `speech.request` limit).
pub const READ_MAX: u32 = crate::speech::REQUEST_MAX;
/// The slowest `/read rate`, in words per minute.
pub const RATE_MIN: u32 = 80;
/// The fastest `/read rate`.
pub const RATE_MAX: u32 = 500;

/// `/read`'s first words, with what each does: its popup rows and Tab completion.
pub const READ_WORDS: &[(&str, &str)] = &[
    (
        "on",
        "read each new message of the orchestrator aloud as it comes",
    ),
    ("off", "stop reading new messages as they come"),
    ("stop", "stop now and empty the queue (Ctrl-R)"),
    ("pause", "pause reading"),
    ("resume", "go on reading"),
    ("skip", "end the message being read; go to the next"),
    (
        "status",
        "the speakers connected, live mode on each, what is read",
    ),
    ("this", "the long message selected in the conversation"),
    (
        "voice",
        "the speakers' voice: /read voice <name> (`twr voices list`; kokoro/af_heart is one of twr's natural voices)",
    ),
    (
        "rate",
        "the speakers' speed: /read rate <80-500 words per minute>",
    ),
];

/// Parses `/read`'s arguments (`usage` for the errors).
fn parse_read(args: &[String], usage: &str) -> Result<Slash, String> {
    let bad = || {
        format!("usage: {usage} [--orch] [--on <speaker>], /read voice <name>, /read rate <wpm>")
    };
    let (mut words, mut orch, mut on) = (Vec::new(), false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let speaker = match a.split_once('=') {
            Some(("--on", v)) => Some(v.to_string()),
            _ if a == "--on" => it.next().cloned().or(Some(String::new())),
            _ => None,
        };
        match speaker {
            Some(_) if on.is_some() => return Err(bad()),
            Some(s) => on = Some(s),
            None if a == "--orch" => orch = true,
            None if a.starts_with("--") => return Err(format!("unknown option {a}; {}", bad())),
            None => words.push(a.as_str()),
        }
    }
    if on.as_deref().is_some_and(|s| s.trim().is_empty()) {
        return Err("--on takes a speaker: its name or device".into());
    }
    let last = |n: &str| match n.parse::<u32>() {
        Ok(n) if (1..=READ_MAX).contains(&n) => Ok(ReadCmd::Last { n, orch }),
        _ => Err(format!("/read N reads the last 1 to {READ_MAX} messages")),
    };
    let cmd = match words.as_slice() {
        [] => ReadCmd::Last { n: 1, orch },
        [n] if n.starts_with(|c: char| c.is_ascii_digit()) => last(n)?,
        _ if orch => return Err("--orch goes with /read N: /read N --orch".into()),
        ["on"] => ReadCmd::On,
        ["off"] => ReadCmd::Off,
        ["stop"] => ReadCmd::Stop,
        ["pause"] => ReadCmd::Pause,
        ["resume"] => ReadCmd::Resume,
        ["skip"] => ReadCmd::Skip,
        ["status"] if on.is_none() => ReadCmd::Status,
        ["status"] => return Err("/read status lists every speaker; --on is for the others".into()),
        ["this"] => ReadCmd::This,
        ["voice"] => return Err(
            "usage: /read voice <name> (quote a name with spaces; `twr voices list` names them, and a voice per language is `[speech] voices`)".into(),
        ),
        ["voice", name @ ..] => ReadCmd::Voice(name.join(" ")),
        ["rate", wpm] => match wpm.parse::<u32>() {
            Ok(r) if (RATE_MIN..=RATE_MAX).contains(&r) => ReadCmd::Rate(r),
            _ => {
                return Err(format!(
                    "/read rate takes {RATE_MIN} to {RATE_MAX} words per minute"
                ))
            }
        },
        ["rate", ..] => {
            return Err(format!(
                "usage: /read rate <wpm> ({RATE_MIN} to {RATE_MAX} words per minute)"
            ))
        }
        _ => return Err(bad()),
    };
    Ok(Slash::Read { cmd, on })
}

/// What `/loop` does ([`Slash::Loop`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopAction {
    /// Where the thread's loop is (`loop.get`).
    Status,
    /// `loop.control pause`.
    Pause,
    /// `loop.control resume`.
    Resume,
    /// `loop.control stop`.
    Stop,
    /// `loop.control skip_to_verify` (typed `skip`).
    SkipToVerify,
    /// The saved loop settings: show or change them.
    Settings,
}

/// `/loop`'s words, with what each does: its popup rows and Tab completion.
pub const LOOP_WORDS: &[(&str, &str)] = &[
    ("status", "where the thread's loop is: phase, round, ledger"),
    ("pause", "hold the loop's next step; what runs finishes"),
    ("resume", "go on; after a stuck step, ask for it again"),
    (
        "stop",
        "end the loop; the thread and its work stay as they are",
    ),
    (
        "skip",
        "end the ladder after this round and go to verification",
    ),
    (
        "settings",
        "the saved loop settings: see or change them (--project p: one project's)",
    ),
];

/// `/review`'s flags, with what each does: its popup rows.
pub const REVIEW_FLAGS: &[(&str, &str)] = &[
    (
        "--setup",
        "show the settings card first; start and save from it",
    ),
    (
        "--once",
        "a single pass: one review, the thread's triage, the report",
    ),
    (
        "--scope",
        "what to review: branch, uncommitted, since <ref> or last <n>",
    ),
    (
        "--profile",
        "this run's profile: low, medium, high or one of yours",
    ),
    ("--reviewer", "this run's reviewer: runtime[:account]/model"),
    (
        "--implementer",
        "this run's implementer: thread, or runtime[:account]/model[:effort]",
    ),
    ("--workers", "this run's workers: model[:effort]"),
    (
        "--commit",
        "this run's commit: match (as the thread does) or none",
    ),
];

/// `/implement`'s flags, with what each does: its popup rows.
pub const IMPLEMENT_FLAGS: &[(&str, &str)] = &[
    (
        "--setup",
        "show the settings card first; start and save from it",
    ),
    (
        "--profile",
        "this run's profile: low, medium, high or one of yours",
    ),
    ("--reviewer", "this run's reviewer: runtime[:account]/model"),
    (
        "--implementer",
        "this run's implementer: thread, or runtime[:account]/model[:effort]",
    ),
    ("--workers", "this run's workers: model[:effort]"),
    (
        "--commit",
        "this run's commit: end (one at the end), per-round or none",
    ),
    (
        "--plan-check",
        "this run's plan check: contracts (when the plan says so), always or never",
    ),
];

/// `/implement --commit`'s values, with what each does: its popup rows.
pub const IMPLEMENT_COMMITS: &[(&str, &str)] = &[
    ("end", "one commit of the loop's work at the end"),
    (
        "per-round",
        "commit after implementing and after every round that fixed something",
    ),
    ("none", "leave the work uncommitted"),
];

/// `/implement --plan-check`'s values, with what each does: its popup rows.
pub const PLAN_CHECKS: &[(&str, &str)] = &[
    (
        "contracts",
        "a review of the plan when it touches money, schemas or cross-repo contracts",
    ),
    ("always", "a review of the plan, always"),
    ("never", "no review of the plan"),
];

/// What `/loop` says to a word that is no action of its: it never starts a loop.
pub const LOOP_STARTS_NONE: &str =
    "/loop controls a running loop and opens the settings; it starts none: /implement <task> \
     starts an implementation loop, /review a review loop";

/// `--scope`'s first words, with what each reviews: its popup rows.
pub const SCOPE_WORDS: &[(&str, &str)] = &[
    (
        "branch",
        "the thread's branch since it left its base, and its working tree",
    ),
    ("uncommitted", "what is not committed yet"),
    ("since", "since <ref>: everything after a ref"),
    ("last", "last <n>: the last n commits"),
];

/// What `--scope` takes, for its errors.
pub const SCOPE_FORMS: &str = "branch, uncommitted, since <ref> or last <n> (also \"since <ref>\" \
                               quoted, since=<ref> and since:<ref>)";

/// A `--scope` value given as one word, as [`crate::loops::settings::Scope`] writes it:
/// `branch`, `uncommitted`, `since <ref>` (also `since=<ref>`, `since:<ref>`), `last <n>` (also
/// `last=<n>`, `last:<n>`). The error says what it takes. `twr loop review --scope` reads its
/// value with it; `/review` too, once it joined `since <ref>` typed as two words.
pub fn scope_value(value: &str) -> Result<String, String> {
    let value = value.trim();
    let value = match value.split_once(':') {
        Some((w @ ("since" | "last"), rest)) => format!("{w} {rest}"),
        _ => value.to_string(),
    };
    value
        .parse::<crate::loops::settings::Scope>()
        .map(|s| s.to_string())
        .map_err(|e| format!("{e}; it takes {SCOPE_FORMS}"))
}

/// Parses `/review`'s arguments (`usage` for the errors). `--scope since <ref>` and `--scope
/// last <n>` take the next word too; `--scope "since main"`, `--scope=since=main` and
/// `--scope=since:main` say the same.
fn parse_review(args: &[String], usage: &str) -> Result<Slash, String> {
    use crate::loops::config::{
        check_profile_name, parse_implementer, ReviewCommit, ReviewerChoice, WorkersChoice,
    };
    let bad = || format!("usage: {usage}");
    let (mut thread, mut setup, mut once) = (None, false, false);
    let (mut scope, mut profile, mut reviewer, mut implementer, mut workers, mut commit) =
        (None, None, None, None, None, None);
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let slot = match flag {
            "--setup" if inline.is_none() => {
                setup = true;
                continue;
            }
            "--setup" => return Err(format!("--setup takes no value; {}", bad())),
            "--once" if inline.is_none() => {
                once = true;
                continue;
            }
            "--once" => return Err(format!("--once takes no value; {}", bad())),
            "--scope" => &mut scope,
            "--profile" => &mut profile,
            "--reviewer" => &mut reviewer,
            "--implementer" => &mut implementer,
            "--workers" => &mut workers,
            "--commit" => &mut commit,
            f if f.starts_with("--") => return Err(format!("unknown option {f}; {}", bad())),
            _ if thread.is_none() => {
                thread = Some(a.clone());
                continue;
            }
            _ => return Err(bad()),
        };
        if slot.is_some() {
            return Err(format!("{flag} is given twice; {}", bad()));
        }
        let mut value = match inline.or_else(|| it.next().cloned()) {
            Some(v) if !v.trim().is_empty() => v.trim().to_string(),
            _ => return Err(format!("{flag} takes a value; {}", bad())),
        };
        if flag == "--scope" {
            // `since main`, `last 3` as two words.
            if matches!(value.as_str(), "since" | "last") {
                match it.next_if(|next| !next.starts_with("--")) {
                    Some(next) => value = format!("{value} {next}"),
                    None => {
                        return Err(format!(
                            "--scope {value} takes {}; --scope takes {SCOPE_FORMS}",
                            if value == "since" {
                                "a ref"
                            } else {
                                "a number"
                            }
                        ))
                    }
                }
            }
            value = scope_value(&value).map_err(|e| format!("--scope: {e}"))?;
        }
        let check = match flag {
            "--profile" => check_profile_name(&value),
            "--reviewer" => ReviewerChoice::parse(&value).map(drop),
            "--implementer" => parse_implementer(&value).map(drop),
            "--workers" => WorkersChoice::parse(&value).map(drop),
            "--commit" => ReviewCommit::parse(&value).map(drop),
            _ => Ok(()),
        };
        check.map_err(|e| format!("{flag}: {e}"))?;
        *slot = Some(value);
    }
    Ok(Slash::Review {
        thread,
        setup,
        once,
        scope,
        profile,
        reviewer,
        implementer,
        workers,
        commit,
    })
}

/// Parses `/implement`'s arguments (`usage` for the errors): flags anywhere (`--flag value` or
/// `--flag=value`), every other word kept in order for [`implement_target`]; after `--`, every
/// word is a word of the task, even one that starts with `--`.
fn parse_implement(args: &[String], usage: &str) -> Result<Slash, String> {
    use crate::loops::config::{
        check_profile_name, parse_implementer, ImplCommit, PlanCheck, ReviewerChoice, WorkersChoice,
    };
    let bad = || format!("usage: {usage}");
    let (mut words, mut setup) = (Vec::new(), false);
    let (mut profile, mut reviewer, mut implementer, mut workers, mut commit, mut plan_check) =
        (None, None, None, None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--" {
            words.extend(it.by_ref().cloned());
            break;
        }
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let slot =
            match flag {
                "--setup" if inline.is_none() => {
                    setup = true;
                    continue;
                }
                "--setup" => return Err(format!("--setup takes no value; {}", bad())),
                "--profile" => &mut profile,
                "--reviewer" => &mut reviewer,
                "--implementer" => &mut implementer,
                "--workers" => &mut workers,
                "--commit" => &mut commit,
                "--plan-check" => &mut plan_check,
                "--scope" => return Err(
                    "an implementation loop has no scope: what the worktree holds when it starts \
                     is its baseline (--scope is /review's)"
                        .into(),
                ),
                f if f.starts_with("--") => {
                    return Err(format!(
                    "unknown option {f}; {} (a task with words that start with -- goes after --)",
                    bad()
                ))
                }
                _ => {
                    words.push(a.clone());
                    continue;
                }
            };
        if slot.is_some() {
            return Err(format!("{flag} is given twice; {}", bad()));
        }
        let value = match inline.or_else(|| it.next().cloned()) {
            Some(v) if !v.trim().is_empty() => v.trim().to_string(),
            _ => return Err(format!("{flag} takes a value; {}", bad())),
        };
        let check = match flag {
            "--profile" => check_profile_name(&value),
            "--reviewer" => ReviewerChoice::parse(&value).map(drop),
            "--implementer" => parse_implementer(&value).map(drop),
            "--workers" => WorkersChoice::parse(&value).map(drop),
            "--commit" => ImplCommit::parse(&value).map(drop),
            _ => PlanCheck::parse(&value).map(drop),
        };
        check.map_err(|e| format!("{flag}: {e}"))?;
        *slot = Some(value);
    }
    let task_len: usize = words.iter().map(|w| w.len() + 1).sum();
    if task_len > crate::loops::settings::MAX_TASK_BYTES {
        return Err(format!(
            "the task is longer than {} bytes: put the details in a file and name it",
            crate::loops::settings::MAX_TASK_BYTES
        ));
    }
    Ok(Slash::Implement {
        words,
        setup,
        profile,
        reviewer,
        implementer,
        workers,
        commit,
        plan_check,
    })
}

/// Where `/implement`'s words go ([`Slash::Implement`]), the same for every client: in a dive
/// (`dive`), the thread is that one and every word is the task's; elsewhere the first word is
/// the thread when it names a live thread (`names_live_thread`: a name, alias or id of a thread
/// that is not stopped, parked or deleted), else the thread is the selected card's, and the
/// other words are the task. Returns the thread named (`None`: the one dived into, or the
/// selected one) and the task, its words joined by single spaces (`None`: no words, so the
/// task is what the conversation already settled).
pub fn implement_target(
    words: &[String],
    dive: bool,
    names_live_thread: impl Fn(&str) -> bool,
) -> (Option<String>, Option<String>) {
    let (thread, task) = match words.split_first() {
        Some((first, rest)) if !dive && names_live_thread(first) => (Some(first.clone()), rest),
        _ => (None, words),
    };
    let task = task
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (thread, (!task.is_empty()).then_some(task))
}

/// The `/loop` action word `w` names: one of [`LOOP_WORDS`] (`skip` also as
/// `skip-to-verify` or `skip_to_verify`).
fn loop_action(w: &str) -> Option<LoopAction> {
    Some(match w {
        "status" => LoopAction::Status,
        "pause" => LoopAction::Pause,
        "resume" => LoopAction::Resume,
        "stop" => LoopAction::Stop,
        "skip" | "skip-to-verify" | "skip_to_verify" => LoopAction::SkipToVerify,
        "settings" => LoopAction::Settings,
        _ => return None,
    })
}

/// Parses `/loop`'s arguments (`usage` for the errors): `[thread] [action]`, one word being
/// the action if it is one, else the thread (its `status`); `--project` only with `settings`.
fn parse_loop(args: &[String], usage: &str) -> Result<Slash, String> {
    let bad = || format!("usage: {usage}");
    let (mut words, mut project) = (Vec::new(), None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        match flag {
            "--project" if project.is_some() => {
                return Err(format!("--project is given twice; {}", bad()))
            }
            "--project" => match inline.or_else(|| it.next().cloned()) {
                Some(p) if !p.trim().is_empty() => project = Some(p.trim().to_string()),
                _ => return Err(format!("--project takes a project; {}", bad())),
            },
            f if f.starts_with("--") => return Err(format!("unknown option {f}; {}", bad())),
            _ => words.push(a.as_str()),
        }
    }
    // (`review` and `implement` are what one may type to start a loop: never a thread here.)
    let starts = |w: &str| matches!(w, "review" | "implement" | "start");
    let (thread, action) = match words.as_slice() {
        [] => (None, LoopAction::Status),
        [w] if starts(w) => return Err(LOOP_STARTS_NONE.into()),
        [w] => match loop_action(w) {
            Some(a) => (None, a),
            None => (Some(w.to_string()), LoopAction::Status),
        },
        [t, w] => match loop_action(w) {
            Some(a) if !starts(t) => (Some(t.to_string()), a),
            Some(_) => return Err(LOOP_STARTS_NONE.into()),
            None => {
                return Err(format!(
                    "{w:?} is nothing /loop does (status, pause, resume, stop, skip, settings); \
                     {LOOP_STARTS_NONE}"
                ))
            }
        },
        _ => return Err(format!("{LOOP_STARTS_NONE}; {}", bad())),
    };
    if action == LoopAction::Settings && thread.is_some() {
        return Err(
            "/loop settings takes no thread: they are the workspace's, or a project's with \
             --project <p>"
                .into(),
        );
    }
    if action != LoopAction::Settings && project.is_some() {
        return Err("--project goes with /loop settings: /loop settings --project <p>".into());
    }
    Ok(Slash::Loop {
        thread,
        action,
        project,
    })
}

/// What an argument of a command completes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    /// A runtime that can host the orchestrator.
    Runtime,
    /// A thread name.
    Thread,
    /// A thread name, as is every argument after it.
    Threads,
    /// A permission mode.
    Mode,
    /// `/mode`'s first argument: a mode in a dive (then a thread name), else a thread name.
    ModeOrThread,
    /// `on` or `off`.
    OnOff,
    /// An orchestrator access level ([`ACCESS_LEVELS`]).
    Access,
    /// A workspace name.
    Workspace,
    /// An account of the thread named before it (else of the thread dived into or selected).
    Account,
    /// `/account`'s first argument: a thread name, and in a dive an account too.
    AccountOrThread,
    /// `/read`'s first word ([`READ_WORDS`]).
    Read,
    /// `/review`'s arguments: a thread, then its flags ([`REVIEW_FLAGS`]) and their values
    /// (`--scope`: [`SCOPE_WORDS`]; `--profile`: [`Pools::profiles`]; `--commit`: `match`,
    /// `none`).
    Review,
    /// `/implement`'s arguments: a thread, then its flags ([`IMPLEMENT_FLAGS`]) and their
    /// values (`--profile`: [`Pools::profiles`]; `--commit`: [`IMPLEMENT_COMMITS`];
    /// `--plan-check`: [`PLAN_CHECKS`]), then the task.
    Implement,
    /// `/loop`'s arguments: an action ([`LOOP_WORDS`]) or a thread, then an action; `--project`
    /// after `settings`.
    Loop,
    /// Nothing to complete.
    Free,
}

/// Every command: name, usage, what it does, what its arguments complete to (by position).
pub const COMMANDS: &[(&str, &str, &str, &[ArgKind])] = &[
    (
        "/open",
        "/open [thread]",
        "talk to a worker directly (default: the selected card)",
        &[ArgKind::Thread],
    ),
    (
        "/back",
        "/back",
        "back to the orchestrator conversation (like Esc in a dive)",
        &[],
    ),
    (
        "/unsend",
        "/unsend",
        "take back your last message while nothing was done with it yet (like Esc twice)",
        &[],
    ),
    (
        "/mode",
        "/mode [thread] <mode>",
        "set a permission mode (in a dive: /mode <mode>)",
        &[ArgKind::ModeOrThread, ArgKind::Mode],
    ),
    (
        "/model",
        "/model <thread> [model] [--effort e] [--runtime r]",
        "show or set a model and reasoning effort, or move to another runtime (in a dive: \
         /model [--effort e])",
        &[ArgKind::Thread],
    ),
    (
        "/account",
        "/account [thread] [name] [--outside-pin] | add <runtime> <name>",
        "show the account a thread runs on, or move it to another (a new session with a \
         handoff; in a dive: /account [name]); add: the command that adds one",
        &[ArgKind::AccountOrThread, ArgKind::Account],
    ),
    (
        "/runner",
        "/runner",
        "use this machine as a runner; shows a private pairing code",
        &[],
    ),
    (
        "/phone",
        "/phone [access]",
        "pair a phone: shows a private QR code and one-use code; access: read-only, operate (the \
         default), terminal or admin",
        &[],
    ),
    (
        "/accounts",
        "/accounts",
        "every runtime's accounts and their logins",
        &[],
    ),
    (
        "/rename",
        "/rename [thread] <name>",
        "rename a worker thread; its worktree and branch keep theirs (in a dive: /rename <name>)",
        &[ArgKind::Thread, ArgKind::Free],
    ),
    (
        "/orch",
        "/orch [<runtime> [model]]",
        "switch the orchestrator (y: with a summary, s: without); alone, pick its runtime; \
         alias /orchestrator",
        &[ArgKind::Runtime],
    ),
    (
        "/access",
        "/access [limited|full]",
        "show the orchestrator's access, or set it: limited (twr's tools and a web search) or \
         full (every tool, its shell included, without asking; asks y); applies now, after its \
         current turn",
        &[ArgKind::Access],
    ),
    (
        "/clear",
        "/clear",
        "fresh orchestrator session, no handoff (asks y; history stays in the log)",
        &[],
    ),
    (
        "/new",
        "/new <project> [--runtime r] [--name n] [--account a [--outside-pin]] [--implement \
         [--setup] <task>]",
        "start a thread in a project (a configured name or a path); --implement: its first \
         prompt is the task, run as an implementation loop",
        &[],
    ),
    (
        "/review",
        "/review [thread] [--setup] [--once] [--scope s] [--profile p] [--reviewer r] \
         [--implementer m] [--workers w] [--commit c]",
        "start a review loop on a thread's work (in a dive: that thread); the first one shows \
         its settings card; --setup shows it again; --once runs a single pass (one review, its \
         triage, the report); --scope is branch, uncommitted, since <ref> or last <n>; the \
         other flags change this run only",
        &[ArgKind::Review],
    ),
    (
        "/implement",
        "/implement [thread] [--setup] [--profile p] [--reviewer r] [--implementer m] \
         [--workers w] [--commit c] [--plan-check v] [task…]",
        "start an implementation loop on a thread (in a dive: that thread): plan, a review of \
         the plan, implement, then the review ladder; no task: what the conversation settled; \
         the first one shows its settings card; --setup shows it again; the other flags change \
         this run only",
        &[ArgKind::Implement],
    ),
    (
        "/loop",
        "/loop [thread] [status|pause|resume | stop|skip] | /loop settings [--project p]",
        "a thread's loop: where it is, pause, resume, stop, skip to verification; settings: \
         the saved loop settings (/review and /implement start loops)",
        &[ArgKind::Loop],
    ),
    (
        "/park",
        "/park [thread]",
        "park a thread (default: the selected one; asks y)",
        &[ArgKind::Thread],
    ),
    (
        "/resume",
        "/resume [thread]",
        "resume a parked thread",
        &[ArgKind::Thread],
    ),
    (
        "/trim",
        "/trim [thread]",
        "delete an idle thread's build output (target/, node_modules/, ...)",
        &[ArgKind::Thread],
    ),
    (
        "/compact-context",
        "/compact-context [thread]",
        "compact a thread's context, as its agent's own /compact does (in a dive: that thread)",
        &[ArgKind::Thread],
    ),
    (
        "/stop",
        "/stop [thread]",
        "stop a thread (asks y)",
        &[ArgKind::Thread],
    ),
    (
        "/pin",
        "/pin [thread]",
        "pin or unpin a thread's card (default: the selected one)",
        &[ArgKind::Thread],
    ),
    (
        "/delete",
        "/delete <thread>...",
        "delete threads: their worktrees and branches go to the trash (asks on a card)",
        &[ArgKind::Threads],
    ),
    (
        "/land",
        "/land [thread]",
        "merge a thread's branch into its base (asks on a card)",
        &[ArgKind::Thread],
    ),
    (
        "/trash",
        "/trash [empty <item>...|--all] [restore <item> [as <name>]]",
        "show the trash, purge items now (asks y) or restore a deleted thread (copied)",
        &[ArgKind::Free],
    ),
    (
        "/attach",
        "/attach [thread]",
        "show the `twr attach` command to run in another terminal",
        &[ArgKind::Thread],
    ),
    (
        "/parked",
        "/parked [on|off]",
        "list parked threads among the cards, or hide them",
        &[ArgKind::OnOff],
    ),
    (
        "/sidebar",
        "/sidebar [on|off]",
        "show or hide Threads, the sidebar: the workspaces with their threads (Ctrl-B)",
        &[ArgKind::OnOff],
    ),
    (
        "/spaces",
        "/spaces [on|off]",
        "the same as /sidebar (Ctrl-T)",
        &[ArgKind::OnOff],
    ),
    (
        "/compact",
        "/compact [on|off]",
        "the phone layout: one screen at a time (on by itself below [tui] compact_width columns)",
        &[ArgKind::OnOff],
    ),
    ("/c", "/c", "compact layout: the conversation", &[]),
    (
        "/n",
        "/n",
        "compact layout: what needs you (Enter opens an item)",
        &[],
    ),
    ("/t", "/t", "compact layout: the threads", &[]),
    (
        "/w",
        "/w",
        "compact layout: the workspaces and their threads (as /t)",
        &[],
    ),
    (
        "/focus",
        "/focus [on|off]",
        "Focus mode: working threads and anything needing you (Ctrl-F)",
        &[ArgKind::OnOff],
    ),
    (
        "/grid",
        "/grid",
        "the grid of threads, or back to the stack view (Ctrl-G)",
        &[],
    ),
    (
        "/decisions",
        "/decisions",
        "the decision audit view (Esc closes it)",
        &[],
    ),
    (
        "/mouse",
        "/mouse [on|off]",
        "mouse selection and wheel in the TUI, or the terminal's own",
        &[ArgKind::OnOff],
    ),
    (
        "/suggest",
        "/suggest [on|off]",
        "suggest your next message after a turn (a small model; Tab takes it)",
        &[ArgKind::OnOff],
    ),
    (
        "/summaries",
        "/summaries [on|off]",
        "a line on where a thread stands in its folded routine updates (a small model)",
        &[ArgKind::OnOff],
    ),
    (
        "/read",
        // (A space inside: on a phone's help, no word is wider than its rows.)
        "/read [on|off|N|this|status | stop|pause|resume|skip]",
        "read aloud on the speakers of this hub: on/off as messages come, N the last N (1-50; \
         in a dive the thread's, --orch the orchestrator's; --on <speaker> one speaker), this \
         the long message selected, the controls (Ctrl-R stops), voice <name>, rate <wpm>",
        &[ArgKind::Read],
    ),
    (
        "/ws",
        "/ws [name] | /ws new [name] | /ws menu [name] | /ws rename [name] <new> | /ws rm <name>",
        "list the workspaces, or switch to one (Alt-1..9, Ctrl-PgUp/PgDn); a new name asks to \
         create it; /ws new creates one; /ws menu (the ⋯ on a workspace's card) renames, \
         deletes or makes one the default; alias /workspace",
        &[ArgKind::Workspace],
    ),
    (
        "/settings",
        "/settings",
        "the settings: suggestions, card order, notifications, compact width, ...",
        &[],
    ),
    (
        "/help",
        "/help",
        "this help (↑↓ scroll it, Esc closes it; ? on an empty line opens it too)",
        &[],
    ),
    ("/quit", "/quit", "leave the TUI (Ctrl-C)", &[]),
];

/// twr's permission modes, as `thread.set_mode` takes them on every runtime (the hub's
/// `SHARED_MODES`; a runtime may take ids of its own too, which `/mode` passes on as typed).
pub const MODES: &[&str] = &[
    "manual",
    "default",
    "plan",
    "read-only",
    "dontAsk",
    "acceptEdits",
    "auto",
    "bypassPermissions",
];

/// The orchestrator's access levels, as `/access` takes them, with what each gives.
pub const ACCESS_LEVELS: &[(&str, &str)] = &[
    ("limited", "twr's tools and a web search only"),
    ("full", "every tool, its shell included, without asking"),
];

/// The access levels `/phone` offers, narrowest first.
pub const PHONE_LEVELS: &[&str] = &["read-only", "operate", "terminal", "admin"];

/// Whether command `name` (canonical) takes arguments at all.
pub fn takes_args(name: &str) -> bool {
    COMMANDS
        .iter()
        .find(|c| c.0 == name)
        .is_some_and(|c| c.1.contains(['<', '[']))
}

/// Aliases: `(alias, command)`.
const ALIASES: &[(&str, &str)] = &[("/orchestrator", "/orch"), ("/workspace", "/ws")];

/// Byte offset in `s` just after its last whitespace character, whatever its UTF-8 width
/// (U+2003, U+00A0...): where the last word starts. `None` when `s` has no whitespace.
fn after_last_space(s: &str) -> Option<usize> {
    s.char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map(|(i, c)| i + c.len_utf8())
}

/// Splits `line` into words: whitespace separates, `'...'` and `"..."` quote (no escapes).
pub fn words(line: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.get_or_insert_with(String::new).push(c),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                cur.get_or_insert_with(String::new);
            }
            None if c.is_whitespace() => {
                if let Some(w) = cur.take() {
                    out.push(w);
                }
            }
            None => cur.get_or_insert_with(String::new).push(c),
        }
    }
    if quote.is_some() {
        return Err("unclosed quote".into());
    }
    out.extend(cur);
    Ok(out)
}

/// The command `name` names (an alias resolved), if any.
pub fn canonical(name: &str) -> Option<&'static str> {
    COMMANDS
        .iter()
        .map(|c| c.0)
        .find(|c| *c == name)
        .or_else(|| ALIASES.iter().find(|a| a.0 == name).map(|a| a.1))
}

/// Parses a line that starts with `/` (not `//`). The error is for the status bar.
pub fn parse(line: &str) -> Result<Slash, String> {
    let words = words(line.trim())?;
    let Some((name, args)) = words.split_first() else {
        return Err("empty command; /help lists them".into());
    };
    let Some(cmd) = canonical(name) else {
        return Err(format!(
            "unknown command {name} (/help lists them; start with // to say a line that \
             begins with /)"
        ));
    };
    let usage = COMMANDS.iter().find(|c| c.0 == cmd).map_or("", |c| c.1);
    let bad = || Err(format!("usage: {usage}"));
    let one = |args: &[String]| match args {
        [] => Ok(None),
        [t] => Ok(Some(t.clone())),
        _ => Err(format!("usage: {usage}")),
    };
    match cmd {
        "/clear" if args.is_empty() => Ok(Slash::Clear),
        "/open" => one(args).map(Slash::Open),
        "/back" if args.is_empty() => Ok(Slash::Back),
        "/unsend" if args.is_empty() => Ok(Slash::Unsend),
        "/mode" => match args {
            [mode] => Ok(Slash::Mode {
                thread: None,
                mode: mode.clone(),
            }),
            [thread, mode] => Ok(Slash::Mode {
                thread: Some(thread.clone()),
                mode: mode.clone(),
            }),
            _ => bad(),
        },
        "/rename" => match args {
            [name] => Ok(Slash::Rename {
                thread: None,
                name: name.clone(),
            }),
            [thread, name] => Ok(Slash::Rename {
                thread: Some(thread.clone()),
                name: name.clone(),
            }),
            _ => bad(),
        },
        "/model" => {
            let (mut words, mut effort, mut runtime) = (Vec::new(), None, None);
            let mut it = args.iter();
            while let Some(a) = it.next() {
                let (flag, inline) = match a.split_once('=') {
                    Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
                    _ => (a.as_str(), None),
                };
                let slot = match flag {
                    "--effort" => &mut effort,
                    "--runtime" => &mut runtime,
                    f if f.starts_with("--") => {
                        return Err(format!("unknown option {f}; usage: {usage}"))
                    }
                    _ => {
                        words.push(a.clone());
                        continue;
                    }
                };
                let value = match inline.or_else(|| it.next().cloned()) {
                    Some(v) if slot.is_none() => v,
                    _ => return bad(),
                };
                *slot = Some(value);
            }
            let (thread, model) = match words.as_slice() {
                [] => (None, None),
                [thread] => (Some(thread.clone()), None),
                [thread, model] => (Some(thread.clone()), Some(model.clone())),
                _ => return bad(),
            };
            Ok(Slash::Model {
                thread,
                model,
                effort,
                runtime,
            })
        }
        "/orch" => match args {
            [] => Ok(Slash::OrchPick),
            [runtime] => Ok(Slash::Orch {
                runtime: runtime.clone(),
                model: None,
            }),
            [runtime, model] => Ok(Slash::Orch {
                runtime: runtime.clone(),
                model: Some(model.clone()),
            }),
            _ => bad(),
        },
        "/access" => match one(args)?.as_deref() {
            None => Ok(Slash::Access(None)),
            Some(level) if ACCESS_LEVELS.iter().any(|(l, _)| *l == level) => {
                Ok(Slash::Access(Some(level.to_string())))
            }
            Some(_) => bad(),
        },
        "/account" => {
            if let [add, runtime, name] = args {
                if add == "add" {
                    return Ok(Slash::AccountAdd {
                        runtime: runtime.clone(),
                        name: name.clone(),
                    });
                }
            }
            let mut outside_pin = false;
            let mut words = Vec::new();
            for a in args {
                match a.as_str() {
                    "--outside-pin" => outside_pin = true,
                    f if f.starts_with("--") => {
                        return Err(format!("unknown option {f}; usage: {usage}"))
                    }
                    _ => words.push(a.clone()),
                }
            }
            let (thread, account) = match words.as_slice() {
                [] => (None, None),
                [one] => (Some(one.clone()), None),
                [thread, account] => (Some(thread.clone()), Some(account.clone())),
                _ => return bad(),
            };
            // Leaving a pin is for a move; in a dive one word is the account.
            if outside_pin && account.is_none() && thread.is_none() {
                return bad();
            }
            Ok(Slash::Account {
                thread,
                account,
                outside_pin,
            })
        }
        "/runner" if args.is_empty() => Ok(Slash::Runner),
        "/phone" => match args {
            [] => Ok(Slash::Phone { level: None }),
            [level] if PHONE_LEVELS.contains(&level.as_str()) => Ok(Slash::Phone {
                level: Some(level.to_string()),
            }),
            _ => bad(),
        },
        "/accounts" if args.is_empty() => Ok(Slash::Accounts),
        "/new" => {
            let mut project = None;
            let (mut runtime, mut name, mut account) = (None, None, None);
            let (mut outside_pin, mut implement, mut setup) = (false, false, false);
            let mut task: Vec<String> = Vec::new();
            let mut it = args.iter();
            while let Some(a) = it.next() {
                // `--account=work` as `--account work`.
                let (flag, inline) = match a.split_once('=') {
                    Some((f, v)) if f.starts_with("--") => (f, Some(v)),
                    _ => (a.as_str(), None),
                };
                let slot = match flag {
                    "--runtime" => &mut runtime,
                    "--name" => &mut name,
                    "--account" => &mut account,
                    "--outside-pin" if inline.is_none() => {
                        outside_pin = true;
                        continue;
                    }
                    "--implement" if inline.is_none() => {
                        implement = true;
                        continue;
                    }
                    "--setup" if inline.is_none() => {
                        setup = true;
                        continue;
                    }
                    "--outside-pin" | "--implement" | "--setup" => return bad(),
                    // After the project, with `--implement`: the task's words.
                    "--" if project.is_some() => {
                        task.extend(it.by_ref().cloned());
                        break;
                    }
                    flag if flag.starts_with("--") => {
                        return Err(format!("unknown option {flag}; usage: {usage}"))
                    }
                    _ if project.is_none() => {
                        project = Some(a.clone());
                        continue;
                    }
                    _ => {
                        task.push(a.clone());
                        continue;
                    }
                };
                match inline.map(str::to_string).or_else(|| it.next().cloned()) {
                    Some(v) if slot.is_none() => *slot = Some(v),
                    _ => return bad(),
                }
            }
            let task = task
                .iter()
                .map(|w| w.trim())
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !implement && (setup || !task.is_empty()) {
                return bad();
            }
            if implement && task.is_empty() {
                return Err(
                    "--implement takes the task: what the new thread is to build, after the \
                     project"
                        .into(),
                );
            }
            if task.len() > crate::loops::settings::MAX_TASK_BYTES {
                return Err(format!(
                    "the task is longer than {} bytes: put the details in a file and name it",
                    crate::loops::settings::MAX_TASK_BYTES
                ));
            }
            let task = (!task.is_empty()).then_some(task);
            match project {
                // Leaving the pin is for an account given (`--account`, or the account part
                // of `--runtime <runtime>:<account>`).
                Some(_)
                    if outside_pin
                        && account.is_none()
                        && !runtime
                            .as_deref()
                            .is_some_and(|r| crate::account::split_runtime(r).1.is_some()) =>
                {
                    bad()
                }
                Some(project) => Ok(Slash::New {
                    project,
                    runtime,
                    name,
                    account,
                    outside_pin,
                    implement,
                    setup,
                    task,
                }),
                None => bad(),
            }
        }
        "/review" => parse_review(args, usage),
        "/implement" => parse_implement(args, usage),
        "/loop" => parse_loop(args, usage),
        "/park" => one(args).map(Slash::Park),
        "/resume" => one(args).map(Slash::Resume),
        "/trim" => one(args).map(Slash::Trim),
        "/compact-context" => one(args).map(Slash::CompactContext),
        "/stop" => one(args).map(Slash::Stop),
        "/pin" => one(args).map(Slash::Pin),
        "/delete" => match args {
            [] => bad(),
            threads => Ok(Slash::Delete(threads.to_vec())),
        },
        "/land" => one(args).map(Slash::Land),
        "/trash" => {
            let words: Vec<&str> = args.iter().map(String::as_str).collect();
            match words.as_slice() {
                [] | ["list" | "ls"] => Ok(Slash::Trash(TrashCmd::List)),
                ["empty", "--all"] => Ok(Slash::Trash(TrashCmd::Empty {
                    items: Vec::new(),
                    all: true,
                })),
                ["empty", items @ ..] if !items.is_empty() && !items.contains(&"--all") => {
                    Ok(Slash::Trash(TrashCmd::Empty {
                        items: items.iter().map(|i| i.to_string()).collect(),
                        all: false,
                    }))
                }
                ["restore", item] => Ok(Slash::Trash(TrashCmd::Restore {
                    item: item.to_string(),
                    as_name: None,
                })),
                ["restore", item, "as" | "--as", name] => Ok(Slash::Trash(TrashCmd::Restore {
                    item: item.to_string(),
                    as_name: Some(name.to_string()),
                })),
                _ => bad(),
            }
        }
        "/attach" => one(args).map(Slash::Attach),
        "/read" => parse_read(args, usage),
        "/ws" => match args {
            [new] if new == "new" => Ok(Slash::WsNew(None)),
            // A name may hold spaces: the words after `new` are one (quoted, or not).
            [new, name @ ..] if new == "new" => Ok(Slash::WsNew(Some(name.join(" ")))),
            [menu] if menu == "menu" => Ok(Slash::WsMenu(None)),
            [menu, name] if menu == "menu" => Ok(Slash::WsMenu(Some(name.clone()))),
            [rename, to] if rename == "rename" => Ok(Slash::WsRename(None, to.clone())),
            [rename, name, to] if rename == "rename" => {
                Ok(Slash::WsRename(Some(name.clone()), to.clone()))
            }
            [rm, name] if rm == "rm" || rm == "delete" => Ok(Slash::WsRm(name.clone())),
            [rm] if rm == "rm" || rm == "delete" => Err("usage: /ws rm <name>".into()),
            [rename] if rename == "rename" => Err("usage: /ws rename [name] <new name>".into()),
            _ => one(args).map(Slash::Ws),
        },
        "/parked" | "/sidebar" | "/spaces" | "/focus" | "/mouse" | "/compact" | "/suggest"
        | "/summaries" => {
            let on = match one(args)?.as_deref() {
                None => None,
                Some("on") => Some(true),
                Some("off") => Some(false),
                Some(_) => return bad(),
            };
            Ok(match cmd {
                "/parked" => Slash::Parked(on),
                "/sidebar" => Slash::Sidebar(on),
                "/spaces" => Slash::Spaces(on),
                "/focus" => Slash::Focus(on),
                "/compact" => Slash::Compact(on),
                "/suggest" => Slash::Suggest(on),
                "/summaries" => Slash::Summaries(on),
                _ => Slash::Mouse(on),
            })
        }
        "/help" if args.is_empty() => Ok(Slash::Help),
        "/grid" if args.is_empty() => Ok(Slash::Grid),
        "/c" if args.is_empty() => Ok(Slash::Pane(CompactPane::Chat)),
        "/n" if args.is_empty() => Ok(Slash::Pane(CompactPane::Needs)),
        "/t" if args.is_empty() => Ok(Slash::Pane(CompactPane::Threads)),
        "/w" if args.is_empty() => Ok(Slash::Pane(CompactPane::Threads)),
        "/settings" if args.is_empty() => Ok(Slash::Settings),
        "/decisions" if args.is_empty() => Ok(Slash::Decisions),
        "/quit" if args.is_empty() => Ok(Slash::Quit),
        _ => bad(),
    }
}

/// Tab completion of `input` (a line starting with `/`): a command name, the runtime of
/// `/orch`, or a thread name. Returns the new line when it can extend it, and the candidates
/// when there are several (for the status bar).
pub fn complete(
    input: &str,
    runtimes: &[String],
    threads: &[String],
    workspaces: &[String],
) -> (Option<String>, Vec<String>) {
    let (head, last) = match after_last_space(input) {
        Some(at) => input.split_at(at),
        None => ("", input),
    };
    let candidates: Vec<String> = if head.is_empty() {
        COMMANDS
            .iter()
            .map(|c| c.0)
            .chain(ALIASES.iter().map(|a| a.0))
            .filter(|c| c.starts_with(last))
            .map(str::to_string)
            .collect()
    } else {
        // Only the first argument completes, or any of a list of threads.
        let words: Vec<&str> = head.split_whitespace().collect();
        let first = words
            .first()
            .and_then(|cmd| canonical(cmd))
            .and_then(|c| COMMANDS.iter().find(|x| x.0 == c))
            .and_then(|c| c.3.first().copied())
            .unwrap_or(ArgKind::Free);
        let kind = match (words.len(), first) {
            (1, k) | (_, k @ ArgKind::Threads) => k,
            _ => ArgKind::Free,
        };
        let modes: Vec<String> = MODES.iter().map(|m| m.to_string()).collect();
        let on_off = ["on".to_string(), "off".into()];
        let levels: Vec<String> = ACCESS_LEVELS.iter().map(|l| l.0.to_string()).collect();
        let read: Vec<String> = READ_WORDS.iter().map(|w| w.0.to_string()).collect();
        let loop_words: Vec<String> = LOOP_WORDS
            .iter()
            .map(|w| w.0.to_string())
            .chain(threads.iter().cloned())
            .collect();
        let pool = match kind {
            ArgKind::Review | ArgKind::Implement => threads,
            ArgKind::Loop => &loop_words[..],
            ArgKind::Runtime => runtimes,
            ArgKind::Thread
            | ArgKind::Threads
            | ArgKind::ModeOrThread
            | ArgKind::AccountOrThread => threads,
            ArgKind::Mode => &modes[..],
            ArgKind::OnOff => &on_off[..],
            ArgKind::Access => &levels[..],
            ArgKind::Workspace => workspaces,
            ArgKind::Read => &read[..],
            ArgKind::Account | ArgKind::Free => &[][..],
        };
        pool.iter()
            .filter(|c| c.starts_with(last))
            .cloned()
            .collect()
    };
    match candidates.as_slice() {
        [] => (None, Vec::new()),
        [one] => (Some(format!("{head}{one} ")), Vec::new()),
        many => {
            let common = many[1..].iter().fold(many[0].clone(), |acc, c| {
                acc.chars()
                    .zip(c.chars())
                    .take_while(|(a, b)| a == b)
                    .map(|(a, _)| a)
                    .collect()
            });
            let line = (common.len() > last.len()).then(|| format!("{head}{common}"));
            (line, many.to_vec())
        }
    }
}

/// One row of the suggestion popup above the input line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// What replaces the word being typed.
    pub value: String,
    /// What the row shows first: a command's usage, else the value.
    pub label: String,
    /// What it shows after (dimmed): a command's description, a thread's status.
    pub detail: String,
    /// Typing goes on after it, so completing it adds a space: a command that takes
    /// arguments, or an argument.
    pub more: bool,
}

/// The popup's rows for a `/` line or an `@` mention, and where the word they complete is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Suggestions {
    /// Byte offset in the line of the word the rows replace.
    pub start: usize,
    /// Byte offset in the line where the text the rows replace ends: the end of a `/` line,
    /// the end of the mention's word for a mention (the next whitespace after the cursor, or
    /// the end of the line), so completing inside a word leaves none of it behind.
    pub end: usize,
    /// The rows are command names (else values of an argument, or mentions).
    pub command: bool,
    /// The rows are `@` mentions of threads ([`mention`]): Enter puts the picked one in
    /// instead of sending the line.
    pub mention: bool,
    /// The matching rows, best first: for a `/` line those that start with the word, then
    /// those that contain it; for a mention see [`mention`].
    pub items: Vec<Suggestion>,
}

/// What arguments complete to, each with the detail its row shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pools {
    /// Runtimes that can host the orchestrator (`/orch`).
    pub runtimes: Vec<(String, String)>,
    /// Thread names.
    pub threads: Vec<(String, String)>,
    /// In a dive, `/mode`'s first argument is the mode.
    pub dive: bool,
    /// Workspace names (`/ws`).
    pub workspaces: Vec<(String, String)>,
    /// Each runtime's accounts that are not removed, with their state (`/account`:
    /// `work`, `logged in`).
    pub accounts: std::collections::BTreeMap<String, Vec<(String, String)>>,
    /// Each thread's runtime, by name: whose accounts `/account <thread>` completes.
    pub thread_runtimes: std::collections::BTreeMap<String, String>,
    /// The runtime of the thread dived into, else of the selected one: whose accounts
    /// `/account` completes when no thread is named.
    pub account_runtime: Option<String>,
    /// Each configured project's runtime as far as the TUI knows it, by project name: the
    /// runtime of the latest thread made for it (`/new <project> --account` completes its
    /// accounts).
    pub project_runtimes: std::collections::BTreeMap<String, String>,
    /// The hub's `default_runtime`, when the TUI knows it (`/new --account` without a
    /// runtime or a project it knows).
    pub default_runtime: Option<String>,
    /// The threads an `@` mention can name: workers only, never an orchestrator (current or
    /// retired) or the hub, which are no relay targets.
    pub mentions: Vec<Mentionable>,
    /// The loop profiles (`/review --profile`), with what each does (`loop.settings.get`
    /// `profiles`; the built-in `low`, `medium`, `high` and the config file's).
    pub profiles: Vec<(String, String)>,
}

/// A worker thread an `@` mention can name ([`mention`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mentionable {
    /// The thread's name: what the mention puts in, exact, so that `@name` resolves under the
    /// strict command grammar.
    pub name: String,
    /// Its aliases: what is typed matches them too, but the name goes in.
    pub aliases: Vec<String>,
    /// What its row shows after the name (status, runtime, mode).
    pub detail: String,
    /// Not stopped: listed before the stopped ones.
    pub live: bool,
}

/// `rows` whose keys match `word` (case does not matter): those with a key that starts with
/// it first, then those with a key that contains it, each group in the given order.
fn ranked<T>(word: &str, rows: Vec<(Vec<String>, T)>) -> Vec<T> {
    let word = word.to_lowercase();
    let (mut prefix, mut inner) = (Vec::new(), Vec::new());
    for (keys, row) in rows {
        let keys: Vec<String> = keys.iter().map(|k| k.to_lowercase()).collect();
        if keys.iter().any(|k| k.starts_with(&word)) {
            prefix.push(row);
        } else if keys.iter().any(|k| k.contains(&word)) {
            inner.push(row);
        }
    }
    prefix.extend(inner);
    prefix
}

/// The suggestions for `line` while it is typed: command names while the first word is
/// typed, then the values of the argument under way (thread names, modes, runtimes,
/// `on`/`off`). Empty for a line that is not a command (no `/`, or `//`), an unknown command,
/// or an argument with nothing to offer.
pub fn suggest(line: &str, pools: &Pools) -> Suggestions {
    if !line.starts_with('/') || line.starts_with("//") {
        return Suggestions::default();
    }
    let Some(start) = after_last_space(line) else {
        let word = line.trim_start_matches('/');
        let rows = COMMANDS
            .iter()
            .map(|c| {
                let mut keys = vec![c.0.trim_start_matches('/').to_string()];
                keys.extend(
                    ALIASES
                        .iter()
                        .filter(|a| a.1 == c.0)
                        .map(|a| a.0.trim_start_matches('/').to_string()),
                );
                let row = Suggestion {
                    value: c.0.to_string(),
                    label: c.1.to_string(),
                    detail: c.2.to_string(),
                    more: takes_args(c.0),
                };
                (keys, row)
            })
            .collect();
        return Suggestions {
            start: 0,
            end: line.len(),
            command: true,
            mention: false,
            items: ranked(word, rows),
        };
    };
    let (head, word) = line.split_at(start);
    let words: Vec<&str> = head.split_whitespace().collect();
    let Some(cmd) = words.first().and_then(|w| canonical(w)) else {
        return Suggestions::default();
    };
    // `/new <project> --account <name>` (or `--account=<name>`): the accounts of the runtime
    // the line names.
    if cmd == "/new" {
        let inline = word.strip_prefix("--account=");
        if inline.is_some() || (words.last() == Some(&"--account") && !word.starts_with("--")) {
            let (start, word) = match inline {
                Some(rest) => (line.len() - rest.len(), rest),
                None => (start, word),
            };
            let rows = new_accounts(&words[1..], pools)
                .into_iter()
                .map(|(value, detail)| {
                    let row = Suggestion {
                        label: value.clone(),
                        value: value.clone(),
                        detail,
                        more: true,
                    };
                    (vec![value], row)
                })
                .collect();
            return Suggestions {
                start,
                end: line.len(),
                command: false,
                mention: false,
                items: ranked(word, rows),
            };
        }
    }
    if cmd == "/review" || cmd == "/implement" || cmd == "/loop" {
        let (start, rows) = match cmd {
            "/review" => review_rows(&words[1..], word, start, pools),
            "/implement" => implement_rows(&words[1..], word, start, pools),
            _ => loop_rows(&words[1..], word, start, pools),
        };
        let word = &line[start..];
        let rows = rows
            .into_iter()
            .map(|(value, detail)| {
                let row = Suggestion {
                    label: value.clone(),
                    value: value.clone(),
                    detail,
                    more: true,
                };
                (vec![value], row)
            })
            .collect();
        return Suggestions {
            start,
            end: line.len(),
            command: false,
            mention: false,
            items: ranked(word, rows),
        };
    }
    let kinds = COMMANDS
        .iter()
        .find(|c| c.0 == cmd)
        .map_or(&[][..], |c| c.3);
    let modes = || {
        MODES
            .iter()
            .map(|m| (m.to_string(), "permission mode".to_string()))
            .collect::<Vec<_>>()
    };
    // A list of threads goes on to the end of the line.
    let kind = kinds
        .get(words.len() - 1)
        .or_else(|| kinds.last().filter(|k| **k == ArgKind::Threads));
    let pool: Vec<(String, String)> = match kind {
        Some(ArgKind::Runtime) => pools.runtimes.clone(),
        Some(ArgKind::Thread | ArgKind::Threads) => pools.threads.clone(),
        Some(ArgKind::Mode) => modes(),
        Some(ArgKind::ModeOrThread) if pools.dive => {
            let mut all = modes();
            all.extend(pools.threads.iter().cloned());
            all
        }
        Some(ArgKind::ModeOrThread) => pools.threads.clone(),
        Some(ArgKind::OnOff) if cmd == "/parked" => vec![
            ("on".into(), "parked threads are listed".into()),
            ("off".into(), "parked threads are hidden".into()),
        ],
        Some(ArgKind::OnOff) if cmd == "/sidebar" => vec![
            ("on".into(), "thread cards are shown".into()),
            ("off".into(), "conversation uses the full area".into()),
        ],
        Some(ArgKind::OnOff) if cmd == "/compact" => vec![
            ("on".into(), "one screen at a time".into()),
            ("off".into(), "the full layout".into()),
        ],
        Some(ArgKind::OnOff) if cmd == "/focus" => vec![
            (
                "on".into(),
                "working threads and anything needing you".into(),
            ),
            ("off".into(), "all unparked threads are listed".into()),
        ],
        Some(ArgKind::OnOff) => vec![
            ("on".into(), "the TUI selects and copies".into()),
            ("off".into(), "the terminal selects".into()),
        ],
        Some(ArgKind::Workspace) => pools.workspaces.clone(),
        // `/account add <runtime> <name>`: the runtimes that take accounts, then a new name.
        Some(ArgKind::Account) if words.get(1) == Some(&"add") => pools
            .accounts
            .keys()
            .map(|r| (r.clone(), "runtime".to_string()))
            .collect(),
        Some(ArgKind::Account) => {
            let runtime = words
                .get(1)
                .and_then(|w| pools.thread_runtimes.get(*w))
                .or(pools.account_runtime.as_ref());
            runtime
                .and_then(|r| pools.accounts.get(r))
                .cloned()
                .unwrap_or_default()
        }
        Some(ArgKind::AccountOrThread) => {
            let mut all: Vec<(String, String)> = if pools.dive {
                pools
                    .account_runtime
                    .as_ref()
                    .and_then(|r| pools.accounts.get(r))
                    .cloned()
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            all.extend(pools.threads.iter().cloned());
            all
        }
        Some(ArgKind::Read) => READ_WORDS
            .iter()
            .map(|(w, what)| (w.to_string(), what.to_string()))
            .collect(),
        Some(ArgKind::Access) => ACCESS_LEVELS
            .iter()
            .map(|(l, what)| (l.to_string(), what.to_string()))
            .collect(),
        // (Answered before: `review_rows`, `implement_rows`, `loop_rows`.)
        Some(ArgKind::Review | ArgKind::Implement | ArgKind::Loop | ArgKind::Free) | None => {
            Vec::new()
        }
    };
    let rows = pool
        .into_iter()
        .map(|(value, detail)| {
            let row = Suggestion {
                label: value.clone(),
                value: value.clone(),
                detail,
                more: true,
            };
            (vec![value], row)
        })
        .collect();
    Suggestions {
        start,
        end: line.len(),
        command: false,
        mention: false,
        items: ranked(word, rows),
    }
}

/// `rows` of `(word, what)` as popup rows.
fn word_rows(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter()
        .map(|(w, what)| (w.to_string(), what.to_string()))
        .collect()
}

/// `/review`'s popup rows for `word`, typed at byte `start` after the arguments `args`: the
/// value of the flag before it (`--scope`, `--profile`, `--commit`; `--scope=…` inline), the
/// flags not given yet while a `-` word is typed, else the threads (until one is named) and
/// those flags. Returns where the rows' text starts and the rows.
fn review_rows(
    args: &[&str],
    word: &str,
    start: usize,
    pools: &Pools,
) -> (usize, Vec<(String, String)>) {
    let values = |flag: &str| -> Option<Vec<(String, String)>> {
        Some(match flag {
            "--scope" => word_rows(SCOPE_WORDS),
            "--profile" => pools.profiles.clone(),
            "--commit" => vec![
                (
                    "match".into(),
                    "commit the fixes if the thread commits its work".into(),
                ),
                ("none".into(), "leave the fixes uncommitted".into()),
            ],
            "--reviewer" | "--implementer" | "--workers" => Vec::new(),
            _ => return None,
        })
    };
    if let Some((flag, _)) = word.split_once('=') {
        let at = start + flag.len() + 1;
        return (at, values(flag).unwrap_or_default());
    }
    // A flag's value: the word after the flag (and after `--scope since|last`, a ref or a
    // number: nothing).
    if let Some(v) = args.last().and_then(|f| values(f)) {
        return (start, v);
    }
    let mut thread = false;
    let mut given: Vec<&str> = Vec::new();
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        let flag = a.split_once('=').map_or(*a, |(f, _)| f);
        if flag.starts_with("--") {
            given.push(flag);
            if !a.contains('=') && values(flag).is_some() {
                let v = it.next();
                if flag == "--scope" && matches!(v, Some(&"since" | &"last")) {
                    it.next();
                }
            }
        } else {
            thread = true;
        }
    }
    if args.len() >= 2
        && args[args.len() - 2] == "--scope"
        && matches!(args[args.len() - 1], "since" | "last")
    {
        return (start, Vec::new());
    }
    let flags: Vec<(String, String)> = REVIEW_FLAGS
        .iter()
        .filter(|(f, _)| !given.contains(f))
        .map(|(f, what)| (f.to_string(), what.to_string()))
        .collect();
    if word.starts_with('-') || thread {
        return (start, flags);
    }
    let mut rows = pools.threads.clone();
    rows.extend(flags);
    (start, rows)
}

/// `/implement`'s popup rows for `word`, typed at byte `start` after the arguments `args`:
/// the value of the flag before it (`--profile`, `--commit`, `--plan-check`; `--commit=…`
/// inline), the flags not given yet while a `-` word is typed, the threads and those flags
/// before any other word, and nothing once the task is being typed (or after `--`). Returns
/// where the rows' text starts and the rows.
fn implement_rows(
    args: &[&str],
    word: &str,
    start: usize,
    pools: &Pools,
) -> (usize, Vec<(String, String)>) {
    let values = |flag: &str| -> Option<Vec<(String, String)>> {
        Some(match flag {
            "--profile" => pools.profiles.clone(),
            "--commit" => word_rows(IMPLEMENT_COMMITS),
            "--plan-check" => word_rows(PLAN_CHECKS),
            "--reviewer" | "--implementer" | "--workers" => Vec::new(),
            _ => return None,
        })
    };
    if args.contains(&"--") {
        return (start, Vec::new());
    }
    if let Some((flag, _)) = word.split_once('=') {
        let at = start + flag.len() + 1;
        return (at, values(flag).unwrap_or_default());
    }
    if let Some(v) = args.last().and_then(|f| values(f)) {
        return (start, v);
    }
    let mut other = false;
    let mut given: Vec<&str> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let flag = a.split_once('=').map_or(*a, |(f, _)| f);
        if flag.starts_with("--") {
            given.push(flag);
            if !a.contains('=') && values(flag).is_some() {
                it.next();
            }
        } else {
            other = true;
        }
    }
    let flags: Vec<(String, String)> = IMPLEMENT_FLAGS
        .iter()
        .filter(|(f, _)| !given.contains(f))
        .map(|(f, what)| (f.to_string(), what.to_string()))
        .collect();
    if word.starts_with('-') {
        return (start, flags);
    }
    if other {
        return (start, Vec::new());
    }
    let mut rows = pools.threads.clone();
    rows.extend(flags);
    (start, rows)
}

/// `/loop`'s popup rows for `word`, typed after the arguments `args`: the action words and
/// the threads first, the action words after a thread, `--project` after `settings`.
fn loop_rows(
    args: &[&str],
    word: &str,
    start: usize,
    pools: &Pools,
) -> (usize, Vec<(String, String)>) {
    let words: Vec<&&str> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if args.last() == Some(&"--project") || word.starts_with("--project=") {
        return (start, Vec::new());
    }
    let settings = words.iter().any(|w| **w == "settings");
    if word.starts_with('-') || settings {
        let rows = if settings && !args.contains(&"--project") {
            vec![(
                "--project".to_string(),
                "the settings of one project, in place of the workspace's".to_string(),
            )]
        } else {
            Vec::new()
        };
        return (start, rows);
    }
    match words.as_slice() {
        [] => {
            let mut rows = word_rows(LOOP_WORDS);
            rows.extend(pools.threads.iter().cloned());
            (start, rows)
        }
        [w] if loop_action(w).is_none() => (
            start,
            word_rows(LOOP_WORDS)
                .into_iter()
                .filter(|(w, _)| w != "settings")
                .collect(),
        ),
        _ => (start, Vec::new()),
    }
}

/// The accounts `/new --account` offers, with their state, for the arguments `args` typed
/// so far: those of the runtime `--runtime` names (its runtime part: `claude-code` of
/// `claude-code:work`), else of the project's runtime as far as the TUI knows it
/// ([`Pools::project_runtimes`]), else of the default runtime ([`Pools::default_runtime`]);
/// with none known, every runtime's, each row's detail naming its runtime.
fn new_accounts(args: &[&str], pools: &Pools) -> Vec<(String, String)> {
    let (mut project, mut runtime): (Option<&str>, Option<&str>) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.split_once('=') {
            Some(("--runtime", v)) => runtime = Some(v),
            Some((f, _)) if f.starts_with("--") => {}
            _ if *a == "--runtime" => runtime = it.next().copied(),
            _ if *a == "--name" || *a == "--account" => {
                it.next();
            }
            _ if a.starts_with("--") => {}
            _ if project.is_none() => project = Some(*a),
            _ => {}
        }
    }
    let runtime = runtime
        .map(|r| crate::account::split_runtime(r).0)
        .or_else(|| {
            project
                .and_then(|p| pools.project_runtimes.get(p))
                .map(String::as_str)
        })
        .or(pools.default_runtime.as_deref());
    match runtime {
        Some(r) => pools.accounts.get(r).cloned().unwrap_or_default(),
        None => pools
            .accounts
            .iter()
            .flat_map(|(rt, names)| {
                names.iter().map(move |(name, state)| {
                    let detail = match state.as_str() {
                        "" => rt.clone(),
                        s => format!("{rt} · {s}"),
                    };
                    (name.clone(), detail)
                })
            })
            .collect(),
    }
}

/// Whether a whole `-` or `_` part of `key` starts with `word` (`webapp` in `orbit-webapp-1`).
fn part_starts_with(key: &str, word: &str) -> bool {
    key.split(['-', '_']).any(|p| p.starts_with(word))
}

/// The `@` mention rows for `line` with the cursor at byte `cursor`, when the word the cursor is
/// in or ends starts with `@` (the `@` at the start of the line or after whitespace): the
/// threads of [`Pools::mentions`] whose name starts with what follows the `@` up to the cursor,
/// then those with a `-`/`_` part of the name that starts with it (`@web` finds
/// `orbit-webapp-1`), then those with an alias that does either, case aside; live threads
/// before stopped ones, each group in the given order. A bare `@` lists them all. Only what is
/// before the cursor is matched, but each row puts in `@` and the thread's exact name in place
/// of the whole word: the `@` and what follows it up to the next whitespace (`ask @we|b`
/// completes to `ask @web`, not `ask @web b`). Empty for a `/` command line (whose popup is
/// [`suggest`]'s, an argument starting with `@` included) and when nothing matches.
pub fn mention(line: &str, cursor: usize, pools: &Pools) -> Suggestions {
    if line.starts_with('/') && !line.starts_with("//") {
        return Suggestions::default();
    }
    let Some(before) = line.get(..cursor) else {
        return Suggestions::default();
    };
    let start = after_last_space(before).unwrap_or(0);
    let Some(word) = before[start..].strip_prefix('@') else {
        return Suggestions::default();
    };
    let word = word.to_lowercase();
    // The rest of the word after the cursor goes too.
    let end = line[cursor..]
        .find(char::is_whitespace)
        .map_or(line.len(), |i| cursor + i);
    let mut rows: Vec<((bool, u8), Suggestion)> = pools
        .mentions
        .iter()
        .filter_map(|m| {
            let name = m.name.to_lowercase();
            let alias = || {
                m.aliases.iter().any(|a| {
                    let a = a.to_lowercase();
                    a.starts_with(&word) || part_starts_with(&a, &word)
                })
            };
            let tier = if name.starts_with(&word) {
                0
            } else if part_starts_with(&name, &word) {
                1
            } else if alias() {
                2
            } else {
                return None;
            };
            let value = format!("@{}", m.name);
            let row = Suggestion {
                label: value.clone(),
                value,
                detail: m.detail.clone(),
                more: true,
            };
            Some(((!m.live, tier), row))
        })
        .collect();
    // Stable: the given order holds within a group.
    rows.sort_by_key(|(rank, _)| *rank);
    Suggestions {
        start,
        end,
        command: false,
        mention: true,
        items: rows.into_iter().map(|(_, row)| row).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_intents_serialize_without_losing_flags_or_targets() {
        let v = |line| serde_json::to_value(parse(line).unwrap()).unwrap();
        assert_eq!(v("/model --effort high")["args"]["effort"], "high");
        assert_eq!(
            v("/model api opus --runtime codex")["args"]["thread"],
            "api"
        );
        assert_eq!(
            v("/model api opus --runtime codex")["args"]["runtime"],
            "codex"
        );
        assert_eq!(v("/account add claude-code work")["kind"], "AccountAdd");
        assert_eq!(
            v("/delete api web docs")["args"],
            serde_json::json!(["api", "web", "docs"])
        );
        assert_eq!(v("/ws new client")["kind"], "WsNew");
        assert_eq!(
            v("/new repo --outside-pin --runtime codex --account work")["args"]["outside_pin"],
            true
        );
        // The loop intents, as the apps read them (`desktop.parse_slash`).
        assert_eq!(
            v(
                "/review api --setup --scope since main --profile low --reviewer \
               claude-code/claude-opus-5-5 --implementer thread --workers claude-opus-5-5:high \
               --commit none"
            ),
            serde_json::json!({"kind": "Review", "args": {
                "thread": "api", "setup": true, "once": false, "scope": "since main",
                "profile": "low",
                "reviewer": "claude-code/claude-opus-5-5", "implementer": "thread",
                "workers": "claude-opus-5-5:high", "commit": "none"}})
        );
        assert_eq!(
            v("/review"),
            serde_json::json!({"kind": "Review", "args": {
                "thread": null, "setup": false, "once": false, "scope": null, "profile": null,
                "reviewer": null, "implementer": null, "workers": null, "commit": null}})
        );
        // `--once`: a single pass, as the apps send it (`loop.request {once: true}`).
        assert_eq!(v("/review api --once")["args"]["once"], true);
        assert_eq!(
            v("/loop api skip"),
            serde_json::json!({"kind": "Loop", "args": {
                "thread": "api", "action": "skip_to_verify", "project": null}})
        );
        assert_eq!(
            v("/loop settings --project web"),
            serde_json::json!({"kind": "Loop", "args": {
                "thread": null, "action": "settings", "project": "web"}})
        );
        assert_eq!(v("/loop")["args"]["action"], "status");
        assert_eq!(
            v("/implement api --setup --plan-check never add it"),
            serde_json::json!({"kind": "Implement", "args": {
                "words": ["api", "add", "it"], "setup": true, "profile": null,
                "reviewer": null, "implementer": null, "workers": null, "commit": null,
                "plan_check": "never"}})
        );
        assert_eq!(
            v("/new api --implement add it")["args"],
            serde_json::json!({"project": "api", "runtime": null, "name": null,
                "account": null, "outside_pin": false, "implement": true, "setup": false,
                "task": "add it"})
        );
    }

    /// `/review`: a thread, then flags anywhere; `--scope`'s two-word values in each spelling;
    /// every value checked by the loop settings' own parsers, the error naming the flag.
    #[test]
    fn review_parses_and_checks_its_values() {
        let review = |line: &str| match parse(line) {
            Ok(Slash::Review {
                thread,
                setup,
                once: _,
                scope,
                profile,
                reviewer,
                implementer,
                workers,
                commit,
            }) => (
                thread,
                setup,
                scope,
                profile,
                reviewer,
                implementer,
                workers,
                commit,
            ),
            other => panic!("{line}: {other:?}"),
        };
        let r = review("/review");
        assert_eq!((r.0, r.1, r.2), (None, false, None));
        let r = review("/review api --setup");
        assert_eq!((r.0.as_deref(), r.1), (Some("api"), true));
        let r = review("/review --setup api");
        assert_eq!((r.0.as_deref(), r.1), (Some("api"), true));
        for line in [
            "/review --scope since main",
            "/review --scope 'since main'",
            "/review --scope=since:main",
            "/review --scope since:main",
            "/review --scope=since=main",
            "/review --scope since=main",
            "/review --scope=since main",
        ] {
            assert_eq!(review(line).2.as_deref(), Some("since main"), "{line}");
        }
        assert_eq!(
            review("/review --scope last 3 api").2.as_deref(),
            Some("last 3")
        );
        assert_eq!(
            review("/review --scope last 3 api").0.as_deref(),
            Some("api")
        );
        assert_eq!(
            review("/review --scope=last:3").2.as_deref(),
            Some("last 3")
        );
        assert_eq!(
            review("/review --scope uncommitted").2.as_deref(),
            Some("uncommitted")
        );
        assert_eq!(
            review("/review --scope=branch").2.as_deref(),
            Some("branch")
        );
        let r = review(
            "/review --profile=low --reviewer codex/gpt-6.1-sol --implementer \
             claude-code:work/claude-opus-5-5:high --workers claude-opus-5-5 --commit match",
        );
        assert_eq!(r.3.as_deref(), Some("low"));
        assert_eq!(r.4.as_deref(), Some("codex/gpt-6.1-sol"));
        assert_eq!(
            r.5.as_deref(),
            Some("claude-code:work/claude-opus-5-5:high")
        );
        assert_eq!(r.6.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(r.7.as_deref(), Some("match"));
        // Usage errors, each with the parser's words.
        let err = |line: &str| parse(line).unwrap_err();
        assert!(err("/review --scope").contains("--scope takes a value"));
        assert!(err("/review --scope since").contains("--scope since takes a ref"));
        assert!(err("/review --scope last --setup").contains("--scope last takes a number"));
        assert!(err("/review --scope everything").starts_with(
            "--scope: \"everything\" is not a scope (branch, uncommitted, since <ref>, last <n>)"
        ));
        assert!(err("/review --scope last 0").contains("give a number of commits, 1 to 1000"));
        assert!(err("/review --scope since -x").contains("is not a ref"));
        assert!(err("/review --profile High").starts_with("--profile: \"High\" is not a profile"));
        assert!(err("/review --reviewer codex").starts_with(
            "--reviewer: \"codex\" is not runtime[:account]/model (codex/gpt-6.1-sol)"
        ));
        assert_eq!(
            err("/review --reviewer acp/x"),
            format!(
                "--reviewer: {}",
                crate::loops::config::ReviewerChoice::parse("acp/x").unwrap_err()
            )
        );
        assert!(err("/review --reviewer codex/gpt-6.1-sol:high").contains("gives an effort"));
        assert!(err("/review --implementer opus").starts_with("--implementer: "));
        assert!(err("/review --workers codex/o5").starts_with("--workers: "));
        assert!(err("/review --commit end")
            .starts_with("--commit: \"end\" is not a review loop's commit (match or none)"));
        assert!(err("/review --profile low --profile high").contains("given twice"));
        assert!(err("/review --setup=yes").contains("--setup takes no value"));
        assert!(err("/review --yes").starts_with("unknown option --yes"));
        assert!(err("/review api web").starts_with("usage: /review [thread]"));
    }

    /// `/loop`: bare, a thread, an action, a thread and an action; `settings` without a thread
    /// and with `--project`.
    #[test]
    fn loop_parses() {
        let l = |line: &str| match parse(line) {
            Ok(Slash::Loop {
                thread,
                action,
                project,
            }) => (thread, action, project),
            other => panic!("{line}: {other:?}"),
        };
        assert_eq!(l("/loop"), (None, LoopAction::Status, None));
        assert_eq!(l("/loop pause"), (None, LoopAction::Pause, None));
        assert_eq!(
            l("/loop api"),
            (Some("api".into()), LoopAction::Status, None)
        );
        assert_eq!(
            l("/loop api resume"),
            (Some("api".into()), LoopAction::Resume, None)
        );
        assert_eq!(
            l("/loop api stop"),
            (Some("api".into()), LoopAction::Stop, None)
        );
        for skip in ["skip", "skip-to-verify", "skip_to_verify"] {
            assert_eq!(l(&format!("/loop api {skip}")).1, LoopAction::SkipToVerify);
        }
        assert_eq!(l("/loop api status").1, LoopAction::Status);
        assert_eq!(l("/loop settings"), (None, LoopAction::Settings, None));
        assert_eq!(
            l("/loop settings --project api"),
            (None, LoopAction::Settings, Some("api".into()))
        );
        assert_eq!(
            l("/loop --project=api settings"),
            (None, LoopAction::Settings, Some("api".into()))
        );
        let err = |line: &str| parse(line).unwrap_err();
        assert!(err("/loop api settings").starts_with("/loop settings takes no thread"));
        assert!(err("/loop api pause --project web").starts_with("--project goes with"));
        assert!(err("/loop api frobnicate").contains("is nothing /loop does"));
        assert!(err("/loop a b c").starts_with(LOOP_STARTS_NONE));
        assert!(err("/loop a b c").contains("usage: /loop"));
        assert!(err("/loop settings --project").contains("--project takes a project"));
        assert!(err("/loop --force").starts_with("unknown option --force"));
    }

    /// `/loop` starts no loop: words that would start one say to use `/implement` or
    /// `/review`.
    #[test]
    fn loop_starts_none() {
        for line in [
            "/loop implement",
            "/loop review",
            "/loop implement add a CSV export",
            "/loop review api --setup",
            "/loop implement stop",
            "/loop start",
        ] {
            let e = parse(line).unwrap_err();
            assert!(
                e.starts_with(LOOP_STARTS_NONE) || e.starts_with("unknown option"),
                "{line}: {e}"
            );
            assert!(
                e.contains("/implement") || e.starts_with("unknown option"),
                "{line}: {e}"
            );
        }
        assert!(parse("/loop api frobnicate")
            .unwrap_err()
            .contains("/implement <task> starts an implementation loop"));
        // A word that is a thread is still its status.
        assert!(matches!(
            parse("/loop api"),
            Ok(Slash::Loop {
                action: LoopAction::Status,
                ..
            })
        ));
    }

    /// `/implement`: flags anywhere, every other word kept in order for [`implement_target`];
    /// `--` makes the rest the task's; each value checked by the loop settings' own parsers.
    #[test]
    fn implement_parses_and_checks_its_values() {
        let imp = |line: &str| match parse(line) {
            Ok(Slash::Implement {
                words,
                setup,
                profile,
                reviewer,
                implementer,
                workers,
                commit,
                plan_check,
            }) => (
                words,
                setup,
                [profile, reviewer, implementer, workers, commit, plan_check],
            ),
            other => panic!("{line}: {other:?}"),
        };
        let none: [Option<String>; 6] = Default::default();
        assert_eq!(imp("/implement"), (vec![], false, none.clone()));
        assert_eq!(
            imp("/implement api add a \"CSV export\""),
            (
                vec!["api".into(), "add".into(), "a".into(), "CSV export".into()],
                false,
                none.clone()
            )
        );
        let (words, setup, values) = imp(
            "/implement api --setup --profile=low --reviewer codex/gpt-6.1-sol --implementer \
             thread --workers claude-opus-5-5:high --commit per-round --plan-check always add it",
        );
        assert_eq!(words, ["api", "add", "it"]);
        assert!(setup);
        assert_eq!(
            values,
            [
                Some("low".to_string()),
                Some("codex/gpt-6.1-sol".into()),
                Some("thread".into()),
                Some("claude-opus-5-5:high".into()),
                Some("per-round".into()),
                Some("always".into())
            ]
        );
        // After `--`, a word that starts with `--` is the task's.
        assert_eq!(
            imp("/implement --setup -- make --verbose work").0,
            ["make", "--verbose", "work"]
        );
        let err = |line: &str| parse(line).unwrap_err();
        assert!(err("/implement --commit match").starts_with("--commit: "));
        assert!(err("/implement --plan-check sometimes").starts_with("--plan-check: "));
        assert!(err("/implement --reviewer codex").starts_with("--reviewer: "));
        assert!(err("/implement --profile Low").starts_with("--profile: "));
        assert!(err("/implement --profile").contains("--profile takes a value"));
        assert!(err("/implement --setup=yes").starts_with("--setup takes no value"));
        assert!(err("/implement --commit end --commit none").contains("given twice"));
        assert!(err("/implement --scope branch").starts_with("an implementation loop has no scope"));
        assert!(err("/implement make --verbose work").contains("goes after --"));
        let long = format!(
            "/implement {}",
            "x".repeat(crate::loops::settings::MAX_TASK_BYTES)
        );
        assert!(err(&long).contains("longer than"));
    }

    /// Where `/implement`'s words go: the dived thread takes every word as the task; elsewhere
    /// a first word naming a live thread is the thread.
    #[test]
    fn implement_target_splits_the_thread_from_the_task() {
        let w = |s: &str| -> Vec<String> {
            s.split(' ')
                .filter(|w| !w.is_empty())
                .map(String::from)
                .collect()
        };
        let live = |name: &str| ["api", "web"].contains(&name);
        assert_eq!(
            implement_target(&w("api add a CSV export"), false, live),
            (Some("api".into()), Some("add a CSV export".into()))
        );
        // Not a live thread: the selected card's, every word the task's.
        assert_eq!(
            implement_target(&w("add a CSV export"), false, live),
            (None, Some("add a CSV export".into()))
        );
        // In a dive, a thread's name is a word of the task.
        assert_eq!(
            implement_target(&w("web pages render faster"), true, live),
            (None, Some("web pages render faster".into()))
        );
        // The thread alone, or nothing: the task is what the conversation settled.
        assert_eq!(
            implement_target(&w("api"), false, live),
            (Some("api".into()), None)
        );
        assert_eq!(implement_target(&[], false, live), (None, None));
        assert_eq!(implement_target(&[], true, live), (None, None));
        // Words are joined by single spaces; blank ones go.
        assert_eq!(
            implement_target(&["  add ".into(), "".into(), "it".into()], false, live),
            (None, Some("add it".into()))
        );
    }

    /// `/new … --implement [--setup] <task>`: the words after the project are the task, only
    /// with `--implement`, which needs one.
    #[test]
    fn new_with_implement_parses() {
        let new = |line: &str| match parse(line) {
            Ok(Slash::New {
                project,
                runtime,
                implement,
                setup,
                task,
                ..
            }) => (project, runtime, implement, setup, task),
            other => panic!("{line}: {other:?}"),
        };
        assert_eq!(
            new("/new api --implement add rate limiting"),
            (
                "api".into(),
                None,
                true,
                false,
                Some("add rate limiting".into())
            )
        );
        assert_eq!(
            new("/new api --runtime codex --implement --setup \"add rate limiting\""),
            (
                "api".into(),
                Some("codex".into()),
                true,
                true,
                Some("add rate limiting".into())
            )
        );
        assert_eq!(
            new("/new --implement api -- add --dry-run"),
            (
                "api".into(),
                None,
                true,
                false,
                Some("add --dry-run".into())
            )
        );
        assert_eq!(new("/new api"), ("api".into(), None, false, false, None));
        let err = |line: &str| parse(line).unwrap_err();
        assert!(err("/new api --implement").starts_with("--implement takes the task"));
        assert!(err("/new api add it").starts_with("usage: /new"));
        assert!(err("/new api --setup").starts_with("usage: /new"));
        assert!(err("/new api --implement=yes x").starts_with("usage: /new"));
    }

    /// `/implement`'s popup: threads and flags first, flag values, nothing while the task is
    /// typed; Tab completes a thread.
    #[test]
    fn implement_completes() {
        let pools = Pools {
            threads: vec![
                ("api".into(), "idle".into()),
                ("web".into(), "running".into()),
            ],
            profiles: vec![("low".into(), "one medium round".into())],
            ..Default::default()
        };
        let names = |line: &str| -> Vec<String> {
            suggest(line, &pools)
                .items
                .into_iter()
                .map(|i| i.value)
                .collect()
        };
        let flags: Vec<String> = IMPLEMENT_FLAGS.iter().map(|f| f.0.to_string()).collect();
        let mut all = vec!["api".to_string(), "web".into()];
        all.extend(flags.iter().cloned());
        assert_eq!(names("/implement "), all);
        // (Prefix first, then those that contain it.)
        assert_eq!(names("/implement a"), ["api", "--plan-check"]);
        // After the thread: typing the task offers nothing, a `-` the flags not given.
        assert!(names("/implement api ").is_empty());
        assert!(names("/implement api add ").is_empty());
        assert_eq!(names("/implement api --p"), ["--profile", "--plan-check"]);
        assert_eq!(
            names("/implement --setup --"),
            flags[1..].to_vec(),
            "flags given are not offered again"
        );
        assert_eq!(names("/implement --commit "), ["end", "per-round", "none"]);
        assert_eq!(
            names("/implement --plan-check "),
            ["contracts", "always", "never"]
        );
        assert_eq!(names("/implement --profile "), ["low"]);
        let s = suggest("/implement --commit=p", &pools);
        assert_eq!(s.start, "/implement --commit=".len());
        assert_eq!(s.items[0].value, "per-round");
        assert!(names("/implement --reviewer ").is_empty());
        // A flag's value given: threads and the other flags again.
        let without: Vec<String> = all.iter().filter(|f| *f != "--commit").cloned().collect();
        assert_eq!(names("/implement --commit end "), without);
        assert!(names("/implement -- --").is_empty());
        let threads = vec!["api".to_string(), "web".into()];
        assert_eq!(
            complete("/impl", &[], &threads, &[]),
            (Some("/implement ".into()), vec![])
        );
        assert_eq!(
            complete("/implement w", &[], &threads, &[]),
            (Some("/implement web ".into()), vec![])
        );
        // Its row in the command popup.
        let rows = suggest("/impl", &pools);
        assert!(rows.command);
        assert_eq!(rows.items[0].value, "/implement");
        assert!(rows.items[0].label.contains("[task…]"));
    }

    /// The popup of `/review` and `/loop`: threads, then the flags; `--scope`'s words, the
    /// profiles of `--profile`, `--commit`'s values, inline after `=` too; flags not given yet;
    /// `/loop`'s actions with what each does, then threads; after a thread, its actions.
    #[test]
    fn loop_commands_complete() {
        let pools = Pools {
            threads: vec![
                ("api".into(), "idle".into()),
                ("web".into(), "running".into()),
            ],
            profiles: vec![
                ("low".into(), "one medium round".into()),
                ("high".into(), "medium, then xhigh".into()),
                ("deep".into(), "yours".into()),
            ],
            ..Default::default()
        };
        let names = |line: &str| -> Vec<String> {
            suggest(line, &pools)
                .items
                .into_iter()
                .map(|i| i.value)
                .collect()
        };
        let flags: Vec<String> = REVIEW_FLAGS.iter().map(|f| f.0.to_string()).collect();
        let mut all = vec!["api".to_string(), "web".into()];
        all.extend(flags.iter().cloned());
        assert_eq!(names("/review "), all);
        assert_eq!(names("/review a"), ["api"]);
        assert_eq!(names("/review api "), flags);
        assert_eq!(names("/review api --s"), ["--setup", "--scope"]);
        assert_eq!(
            names("/review api --setup --"),
            flags[1..].to_vec(),
            "flags given are not offered again"
        );
        assert_eq!(
            names("/review --scope "),
            ["branch", "uncommitted", "since", "last"]
        );
        assert_eq!(names("/review --scope u"), ["uncommitted"]);
        let s = suggest("/review --scope=s", &pools);
        assert_eq!(s.start, "/review --scope=".len());
        assert_eq!(
            s.items.iter().map(|i| i.value.as_str()).collect::<Vec<_>>(),
            ["since", "last"]
        );
        assert!(suggest("/review --scope ", &pools).items[0]
            .detail
            .contains("branch since it left its base"));
        assert!(names("/review --scope since ").is_empty());
        let without =
            |flag: &str| -> Vec<String> { all.iter().filter(|f| *f != flag).cloned().collect() };
        assert_eq!(names("/review --scope since main "), without("--scope"));
        assert_eq!(names("/review --profile "), ["low", "high", "deep"]);
        assert_eq!(names("/review --profile=d"), ["deep"]);
        assert_eq!(names("/review --commit "), ["match", "none"]);
        assert!(names("/review --reviewer ").is_empty());
        assert_eq!(names("/review --profile low "), without("--profile"));
        // `/loop`.
        let mut first: Vec<String> = LOOP_WORDS.iter().map(|w| w.0.to_string()).collect();
        first.extend(["api".to_string(), "web".into()]);
        assert_eq!(names("/loop "), first);
        // (Prefix first, then those that contain it.)
        assert_eq!(
            names("/loop s"),
            ["status", "stop", "skip", "settings", "pause", "resume"]
        );
        assert!(suggest("/loop ", &pools).items[1].detail.contains("hold"));
        assert_eq!(
            names("/loop api "),
            ["status", "pause", "resume", "stop", "skip"]
        );
        assert!(names("/loop api pause ").is_empty());
        assert_eq!(names("/loop settings "), ["--project"]);
        assert!(names("/loop settings --project ").is_empty());
        // Tab completion: a thread for `/review`, an action or a thread for `/loop`.
        let threads = vec!["api".to_string(), "web".into()];
        assert_eq!(
            complete("/review a", &[], &threads, &[]),
            (Some("/review api ".into()), vec![])
        );
        assert_eq!(
            complete("/loop pa", &[], &threads, &[]),
            (Some("/loop pause ".into()), vec![])
        );
        assert_eq!(
            complete("/loop w", &[], &threads, &[]),
            (Some("/loop web ".into()), vec![])
        );
    }

    #[test]
    fn commands_parse() {
        assert_eq!(parse("/summaries"), Ok(Slash::Summaries(None)));
        assert_eq!(parse("/summaries off"), Ok(Slash::Summaries(Some(false))));
        assert_eq!(parse("/summaries on"), Ok(Slash::Summaries(Some(true))));
        assert!(parse("/summaries soon").is_err());
        assert_eq!(
            parse("/orch codex o5"),
            Ok(Slash::Orch {
                runtime: "codex".into(),
                model: Some("o5".into())
            })
        );
        assert_eq!(
            parse("/orchestrator  grok-build "),
            Ok(Slash::Orch {
                runtime: "grok-build".into(),
                model: None
            })
        );
        assert_eq!(
            parse("/new ~/src/api --name api2 --runtime codex"),
            Ok(Slash::New {
                project: "~/src/api".into(),
                runtime: Some("codex".into()),
                name: Some("api2".into()),
                account: None,
                outside_pin: false,
                implement: false,
                setup: false,
                task: None,
            })
        );
        assert_eq!(
            parse("/new 'my project'"),
            Ok(Slash::New {
                project: "my project".into(),
                runtime: None,
                name: None,
                account: None,
                outside_pin: false,
                implement: false,
                setup: false,
                task: None,
            })
        );
        assert_eq!(parse("/park"), Ok(Slash::Park(None)));
        assert_eq!(parse("/open web"), Ok(Slash::Open(Some("web".into()))));
        assert_eq!(parse("/open"), Ok(Slash::Open(None)));
        assert_eq!(parse("/back"), Ok(Slash::Back));
        assert_eq!(parse("/unsend"), Ok(Slash::Unsend));
        assert!(parse("/unsend now").is_err());
        assert_eq!(
            parse("/mode auto"),
            Ok(Slash::Mode {
                thread: None,
                mode: "auto".into()
            })
        );
        assert_eq!(
            parse("/mode web plan"),
            Ok(Slash::Mode {
                thread: Some("web".into()),
                mode: "plan".into()
            })
        );
        assert_eq!(
            parse("/rename notifications-design"),
            Ok(Slash::Rename {
                thread: None,
                name: "notifications-design".into()
            })
        );
        assert_eq!(
            parse("/rename twr-1 notifications-design"),
            Ok(Slash::Rename {
                thread: Some("twr-1".into()),
                name: "notifications-design".into()
            })
        );
        assert_eq!(
            parse("/rename"),
            Err("usage: /rename [thread] <name>".into())
        );
        // `/model`: the thread first, as `twr model`; `--effort` and `--runtime` anywhere, `=`
        // or not.
        let model = |thread: Option<&str>, model: Option<&str>, effort: Option<&str>| {
            Ok(Slash::Model {
                thread: thread.map(str::to_string),
                model: model.map(str::to_string),
                effort: effort.map(str::to_string),
                runtime: None,
            })
        };
        assert_eq!(parse("/model"), model(None, None, None));
        assert_eq!(parse("/model api"), model(Some("api"), None, None));
        assert_eq!(
            parse("/model api claude-fable-5-2"),
            model(Some("api"), Some("claude-fable-5-2"), None)
        );
        assert_eq!(
            parse("/model api claude-fable-5-2 --effort high"),
            model(Some("api"), Some("claude-fable-5-2"), Some("high"))
        );
        assert_eq!(
            parse("/model api --effort high"),
            model(Some("api"), None, Some("high"))
        );
        assert_eq!(
            parse("/model --effort=low api fable"),
            model(Some("api"), Some("fable"), Some("low"))
        );
        assert_eq!(
            parse("/model --effort default"),
            model(None, None, Some("default"))
        );
        // A blank model is passed on: the hub reads it as the runtime's default.
        assert_eq!(parse("/model api ''"), model(Some("api"), Some(""), None));
        let moved = |thread: Option<&str>, m: Option<&str>, effort: Option<&str>, rt: &str| {
            Ok(Slash::Model {
                thread: thread.map(str::to_string),
                model: m.map(str::to_string),
                effort: effort.map(str::to_string),
                runtime: Some(rt.into()),
            })
        };
        assert_eq!(
            parse("/model api --runtime codex"),
            moved(Some("api"), None, None, "codex")
        );
        assert_eq!(
            parse("/model api gpt-6.1-sol --runtime=codex --effort xhigh"),
            moved(Some("api"), Some("gpt-6.1-sol"), Some("xhigh"), "codex")
        );
        assert_eq!(
            parse("/model --runtime 'acp:my agent'"),
            moved(None, None, None, "acp:my agent")
        );
        assert_eq!(parse("/delete api"), Ok(Slash::Delete(vec!["api".into()])));
        assert_eq!(
            parse("/delete api web"),
            Ok(Slash::Delete(vec!["api".into(), "web".into()]))
        );
        let trash = |t: TrashCmd| Ok(Slash::Trash(t));
        assert_eq!(parse("/trash"), trash(TrashCmd::List));
        assert_eq!(parse("/trash ls"), trash(TrashCmd::List));
        assert_eq!(
            parse("/trash empty abcd api"),
            trash(TrashCmd::Empty {
                items: vec!["abcd".into(), "api".into()],
                all: false
            })
        );
        assert_eq!(
            parse("/trash empty --all"),
            trash(TrashCmd::Empty {
                items: Vec::new(),
                all: true
            })
        );
        assert_eq!(
            parse("/trash restore abcd as api-2"),
            trash(TrashCmd::Restore {
                item: "abcd".into(),
                as_name: Some("api-2".into())
            })
        );
        assert_eq!(
            parse("/trash restore abcd"),
            trash(TrashCmd::Restore {
                item: "abcd".into(),
                as_name: None
            })
        );
        for bad in [
            "/trash empty",
            "/trash empty x --all",
            "/trash restore",
            "/trash restore a b",
            "/trash frob",
        ] {
            assert!(
                parse(bad).unwrap_err().starts_with("usage: /trash"),
                "{bad}"
            );
        }
        assert_eq!(parse("/stop api"), Ok(Slash::Stop(Some("api".into()))));
        assert_eq!(parse("/resume web"), Ok(Slash::Resume(Some("web".into()))));
        assert_eq!(parse("/trim web"), Ok(Slash::Trim(Some("web".into()))));
        assert_eq!(parse("/trim"), Ok(Slash::Trim(None)));
        assert_eq!(parse("/land web"), Ok(Slash::Land(Some("web".into()))));
        assert_eq!(parse("/land"), Ok(Slash::Land(None)));
        // The context's compaction is no layout: `/compact` stays the phone layout's.
        assert_eq!(
            parse("/compact-context web"),
            Ok(Slash::CompactContext(Some("web".into())))
        );
        assert_eq!(parse("/compact-context"), Ok(Slash::CompactContext(None)));
        assert_eq!(parse("/compact"), Ok(Slash::Compact(None)));
        assert!(parse("/compact-context a b").is_err());
        assert_eq!(parse("/attach"), Ok(Slash::Attach(None)));
        assert_eq!(parse("/help"), Ok(Slash::Help));
        assert_eq!(parse("/parked"), Ok(Slash::Parked(None)));
        assert_eq!(parse("/parked on"), Ok(Slash::Parked(Some(true))));
        assert_eq!(parse("/parked off"), Ok(Slash::Parked(Some(false))));
        assert_eq!(parse("/sidebar"), Ok(Slash::Sidebar(None)));
        assert_eq!(parse("/spaces"), Ok(Slash::Spaces(None)));
        assert_eq!(parse("/spaces off"), Ok(Slash::Spaces(Some(false))));
        assert_eq!(parse("/settings"), Ok(Slash::Settings));
        assert!(parse("/settings x").is_err());
        assert_eq!(parse("/ws new"), Ok(Slash::WsNew(None)));
        assert_eq!(parse("/ws new api"), Ok(Slash::WsNew(Some("api".into()))));
        assert_eq!(
            parse("/ws new My Project"),
            Ok(Slash::WsNew(Some("My Project".into())))
        );
        assert_eq!(
            parse("/ws new 'My  Project'"),
            Ok(Slash::WsNew(Some("My  Project".into())))
        );
        assert_eq!(parse("/ws api"), Ok(Slash::Ws(Some("api".into()))));
        assert_eq!(parse("/ws menu"), Ok(Slash::WsMenu(None)));
        assert_eq!(parse("/ws menu api"), Ok(Slash::WsMenu(Some("api".into()))));
        assert_eq!(
            parse("/ws rename main"),
            Ok(Slash::WsRename(None, "main".into()))
        );
        assert_eq!(
            parse("/ws rename default main"),
            Ok(Slash::WsRename(Some("default".into()), "main".into()))
        );
        assert_eq!(parse("/ws rm api"), Ok(Slash::WsRm("api".into())));
        assert_eq!(parse("/ws delete api"), Ok(Slash::WsRm("api".into())));
        assert!(parse("/ws rm").is_err());
        assert_eq!(parse("/w"), Ok(Slash::Pane(CompactPane::Threads)));
        assert_eq!(parse("/sidebar on"), Ok(Slash::Sidebar(Some(true))));
        assert_eq!(parse("/sidebar off"), Ok(Slash::Sidebar(Some(false))));
        assert_eq!(parse("/focus"), Ok(Slash::Focus(None)));
        assert_eq!(parse("/focus on"), Ok(Slash::Focus(Some(true))));
        assert_eq!(parse("/focus off"), Ok(Slash::Focus(Some(false))));
        assert_eq!(parse("/mouse"), Ok(Slash::Mouse(None)));
        assert_eq!(parse("/mouse off"), Ok(Slash::Mouse(Some(false))));
        assert_eq!(parse("/mouse on"), Ok(Slash::Mouse(Some(true))));
        assert_eq!(parse("/access"), Ok(Slash::Access(None)));
        assert_eq!(
            parse("/access full"),
            Ok(Slash::Access(Some("full".into())))
        );
        assert_eq!(
            parse("/access limited"),
            Ok(Slash::Access(Some("limited".into())))
        );
        assert!(parse("/access root").is_err());
        assert!(parse("/access full now").is_err());
        assert_eq!(
            complete("/access f", &[], &[], &[]).0.as_deref(),
            Some("/access full ")
        );
        // `/orch` alone picks the runtime; the views, pins and quitting.
        assert_eq!(parse("/orch"), Ok(Slash::OrchPick));
        assert_eq!(parse("/orchestrator"), Ok(Slash::OrchPick));
        assert_eq!(parse("/grid"), Ok(Slash::Grid));
        assert_eq!(parse("/decisions"), Ok(Slash::Decisions));
        assert_eq!(parse("/pin"), Ok(Slash::Pin(None)));
        assert_eq!(parse("/pin web"), Ok(Slash::Pin(Some("web".into()))));
        assert_eq!(parse("/quit"), Ok(Slash::Quit));
        for (bad, says) in [
            ("/frob", "unknown command /frob"),
            ("/orch a b c", "usage: /orch"),
            ("/grid now", "usage: /grid"),
            ("/decisions all", "usage: /decisions"),
            ("/pin a b", "usage: /pin [thread]"),
            ("/quit now", "usage: /quit"),
            ("/new", "usage: /new"),
            ("/new a b", "usage: /new"),
            ("/new a --name", "usage: /new"),
            ("/new a --name x --name y", "usage: /new"),
            ("/new a --box b", "unknown option --box"),
            ("/park a b", "usage: /park"),
            ("/help me", "usage: /help"),
            ("/mouse maybe", "usage: /mouse [on|off]"),
            ("/back now", "usage: /back"),
            ("/mode", "usage: /mode [thread] <mode>"),
            ("/mode a b c", "usage: /mode [thread] <mode>"),
            (
                "/model a b c",
                "usage: /model <thread> [model] [--effort e] [--runtime r]",
            ),
            ("/model a --effort", "usage: /model"),
            ("/model a --runtime", "usage: /model"),
            ("/model a --runtime x --runtime=y", "usage: /model"),
            ("/model a --effort x --effort y", "usage: /model"),
            ("/model a --effort=x --effort y", "usage: /model"),
            ("/model a --fast", "unknown option --fast; usage: /model"),
            ("/model a --fast=1", "unknown option --fast; usage: /model"),
            ("/delete", "usage: /delete <thread>..."),
            ("/open a b", "usage: /open"),
            ("/mouse on off", "usage: /mouse [on|off]"),
            ("/parked all", "usage: /parked [on|off]"),
            ("/sidebar all", "usage: /sidebar [on|off]"),
            ("/focus all", "usage: /focus [on|off]"),
            ("/focus on extra", "usage: /focus [on|off]"),
            ("/new 'a", "unclosed quote"),
        ] {
            let e = parse(bad).unwrap_err();
            assert!(e.contains(says), "{bad}: {e}");
        }
    }

    #[test]
    fn tab_completes_commands_runtimes_and_threads() {
        let rts = vec![
            "claude-code".to_string(),
            "codex".into(),
            "grok-build".into(),
        ];
        let threads = vec!["api".to_string(), "api-v2".into(), "web".into()];
        let c = |s: &str| complete(s, &rts, &threads, &[]);
        assert_eq!(
            c("/pa"),
            (Some("/park".into()), vec!["/park".into(), "/parked".into()])
        );
        assert_eq!(c("/parke"), (Some("/parked ".into()), vec![]));
        assert_eq!(c("/he"), (Some("/help ".into()), vec![]));
        // Several: the common prefix, and the candidates.
        assert_eq!(
            c("/orc"),
            (
                Some("/orch".into()),
                vec!["/orch".to_string(), "/orchestrator".into()]
            )
        );
        assert_eq!(c("/mode w"), (Some("/mode web ".into()), vec![]));
        assert_eq!(c("/model w"), (Some("/model web ".into()), vec![]));
        assert_eq!(c("/mode").1, ["/mode", "/model"]);
        // Only the thread completes: a model or an effort is the runtime's own, and a
        // runtime may be any agent command or preset.
        assert_eq!(c("/model web c"), (None, vec![]));
        assert_eq!(c("/model web --runtime c"), (None, vec![]));
        assert_eq!(c("/del"), (Some("/delete ".into()), vec![]));
        assert_eq!(c("/delete w"), (Some("/delete web ".into()), vec![]));
        // Every thread of `/delete` completes.
        assert_eq!(
            c("/delete web w"),
            (Some("/delete web web ".into()), vec![])
        );
        assert_eq!(c("/mouse o").1, ["on", "off"]);
        assert_eq!(c("/parked of"), (Some("/parked off ".into()), vec![]));
        assert_eq!(c("/orch c").0, None);
        assert_eq!(c("/orch c").1, ["claude-code", "codex"]);
        assert_eq!(c("/orch cl"), (Some("/orch claude-code ".into()), vec![]));
        assert_eq!(
            c("/orchestrator g"),
            (Some("/orchestrator grok-build ".into()), vec![])
        );
        assert_eq!(c("/stop w"), (Some("/stop web ".into()), vec![]));
        assert_eq!(c("/park a").0, Some("/park api".into()));
        // A model, a project, an unknown command: nothing.
        assert_eq!(c("/orch codex o"), (None, vec![]));
        assert_eq!(c("/new a"), (None, vec![]));
        assert_eq!(c("/zz"), (None, vec![]));
    }

    #[test]
    fn tab_completion_splits_after_multibyte_whitespace() {
        let rts = vec!["codex".to_string()];
        let threads = vec!["api".to_string(), "web".into()];
        let c = |s: &str| complete(s, &rts, &threads, &[]);
        // U+2003 (3 bytes) and U+00A0 (2 bytes) end the command word like a space does.
        assert_eq!(
            c("/park\u{2003}a"),
            (Some("/park\u{2003}api ".into()), vec![])
        );
        assert_eq!(c("/stop\u{a0}w"), (Some("/stop\u{a0}web ".into()), vec![]));
        assert_eq!(
            c("/orch\u{2003}"),
            (Some("/orch\u{2003}codex ".into()), vec![])
        );
        assert_eq!(c("\u{2003}"), (None, vec![]));
        assert_eq!(c("/pa\u{a0}\u{2003}x"), (None, vec![]));
    }

    /// The popup: commands that start with the word first, then those that contain it, with
    /// their usage and description; then the values of the argument under way.
    #[test]
    fn suggestions_rank_prefix_matches_first() {
        let pools = Pools {
            runtimes: vec![
                ("claude-code".into(), "installed".into()),
                ("codex".into(), "not installed".into()),
            ],
            threads: vec![
                ("api".into(), "running".into()),
                ("web-api".into(), "idle".into()),
                ("docs".into(), "done".into()),
            ],
            dive: false,
            mentions: Vec::new(),
            workspaces: vec![
                ("default".into(), "current".into()),
                ("work".into(), "".into()),
            ],
            ..Default::default()
        };
        let names = |line: &str, pools: &Pools| -> Vec<String> {
            suggest(line, pools)
                .items
                .into_iter()
                .map(|i| i.value)
                .collect()
        };
        // Everything for a bare `/`, in the help's order.
        let all = suggest("/", &pools);
        assert!(all.command && all.start == 0);
        assert_eq!(all.items.len(), COMMANDS.len());
        assert_eq!(all.items[0].label, "/open [thread]");
        assert!(all.items[0].detail.contains("talk to a worker directly"));
        // Prefix first, then substring; an alias matches its command.
        assert_eq!(
            names("/o", &pools),
            [
                "/open",
                "/orch",
                "/mode",
                "/model",
                "/account",
                "/phone",
                "/accounts",
                "/loop",
                "/compact-context",
                "/stop",
                "/compact",
                "/focus",
                "/decisions",
                "/mouse",
                "/ws"
            ]
        );
        assert_eq!(names("/orchestr", &pools), ["/orch"]);
        assert_eq!(names("/se", &pools), ["/settings", "/unsend", "/mouse"]);
        assert_eq!(
            names("/P", &pools),
            [
                "/phone",
                "/park",
                "/pin",
                "/parked",
                "/open",
                "/implement",
                "/loop",
                "/compact-context",
                "/stop",
                "/spaces",
                "/compact",
                "/ws",
                "/help"
            ]
        );
        // Taking arguments or not.
        let help = &suggest("/he", &pools).items[0];
        assert_eq!((help.value.as_str(), help.more), ("/help", false));
        assert!(suggest("/pa", &pools).items[0].more);
        // Arguments: threads, runtimes, modes, on/off.
        let s = suggest("/open api", &pools);
        assert_eq!((s.start, s.command), (6, false));
        assert_eq!(names("/open api", &pools), ["api", "web-api"]);
        assert_eq!(names("/stop d", &pools), ["docs"]);
        assert_eq!(suggest("/orch c", &pools).items[1].detail, "not installed");
        assert_eq!(names("/mode ", &pools), ["api", "web-api", "docs"]);
        assert_eq!(
            names("/mode web-api a", &pools),
            [
                "acceptEdits",
                "auto",
                "manual",
                "default",
                "plan",
                "read-only",
                "dontAsk",
                "bypassPermissions"
            ]
        );
        let dive = Pools {
            dive: true,
            ..pools.clone()
        };
        assert_eq!(names("/mode au", &dive), ["auto", "default"]);
        assert_eq!(names("/mode do", &dive), ["dontAsk", "docs"]);
        assert_eq!(names("/mouse ", &pools), ["on", "off"]);
        assert_eq!(names("/model ", &dive), ["api", "web-api", "docs"]);
        assert!(names("/model api ", &pools).is_empty());
        assert_eq!(names("/delete ", &pools), ["api", "web-api", "docs"]);
        assert_eq!(names("/delete api ", &pools), ["api", "web-api", "docs"]);
        // Nothing: not a command, a message line, no arguments, an unknown command.
        for line in [
            "hello",
            "//tmp",
            "/help ",
            "/new ~/src",
            "/zz x",
            "/open a b",
        ] {
            assert!(suggest(line, &pools).items.is_empty(), "{line}");
        }
    }

    /// Threads for the mention tests, in this order: `orbit-webapp-1` (live), `webhooks`
    /// (stopped), `web` (live, alias `site`), `api_web` (live), `docs` (stopped, alias
    /// `web-docs`).
    fn mention_pools() -> Pools {
        let m = |name: &str, aliases: &[&str], live: bool| Mentionable {
            name: name.into(),
            aliases: aliases.iter().map(|a| a.to_string()).collect(),
            detail: if live {
                "running · fake"
            } else {
                "done · fake"
            }
            .into(),
            live,
        };
        Pools {
            mentions: vec![
                m("orbit-webapp-1", &[], true),
                m("webhooks", &[], false),
                m("web", &["site"], true),
                m("api_web", &[], true),
                m("docs", &["web-docs"], false),
            ],
            ..Pools::default()
        }
    }

    /// The values of the mention rows for `line` with the cursor at its end.
    fn mentions(line: &str, pools: &Pools) -> Vec<String> {
        mention(line, line.len(), pools)
            .items
            .into_iter()
            .map(|i| i.value)
            .collect()
    }

    /// Live before stopped; within each, a name that starts with the word, then a name with a
    /// `-`/`_` part that does, then an alias; case aside. A bare `@` lists every thread.
    #[test]
    fn mentions_rank_prefix_then_name_part_then_alias() {
        let pools = mention_pools();
        assert_eq!(
            mentions("@web", &pools),
            ["@web", "@orbit-webapp-1", "@api_web", "@webhooks", "@docs"]
        );
        assert_eq!(mentions("@WeB", &pools), mentions("@web", &pools));
        assert_eq!(
            mentions("@", &pools),
            ["@orbit-webapp-1", "@web", "@api_web", "@webhooks", "@docs"]
        );
        assert_eq!(mentions("@orb", &pools), ["@orbit-webapp-1"]);
        assert_eq!(mentions("@orbit-w", &pools), ["@orbit-webapp-1"]);
        assert_eq!(mentions("@1", &pools), ["@orbit-webapp-1"]);
        // An alias finds the thread, and its exact name goes in.
        assert_eq!(mentions("@SI", &pools), ["@web"]);
        assert_eq!(mentions("@doc", &pools), ["@docs"]);
        // A part only matches from its start, a name only as a prefix.
        assert!(mentions("@ebapp", &pools).is_empty());
        assert!(mentions("@zz", &pools).is_empty());
        // The row: the name with its `@`, the detail, a space after it.
        let s = mention("hi @api", 7, &pools);
        assert!(s.mention && !s.command);
        assert_eq!((s.start, s.end), (3, 7));
        let row = &s.items[0];
        assert_eq!(
            (row.label.as_str(), row.detail.as_str(), row.more),
            ("@api_web", "running · fake", true)
        );
    }

    /// The `@` must start a word: at the start of the line or after any whitespace, multibyte
    /// included. A `/` command line has no mentions; a `//` line is a message and has them.
    #[test]
    fn a_mention_starts_a_word() {
        let pools = mention_pools();
        let s = mention("ask\u{2003}@we", "ask\u{2003}@we".len(), &pools);
        assert_eq!((s.start, s.end), (6, 9));
        assert_eq!(s.items[0].value, "@web");
        assert_eq!(mentions("x\u{a0}@", &pools).len(), 5);
        assert_eq!(mentions("@we", &pools)[0], "@web");
        for line in ["mail@we", "ask @we ", "hello", "", "/open @we", "/stop @"] {
            assert!(mentions(line, &pools).is_empty(), "{line:?}");
        }
        assert_eq!(mentions("//tmp is full, @si", &pools), ["@web"]);
    }

    /// The word is the one the cursor is in or ends, wherever it is in the line: matched on
    /// what is before the cursor, replaced through its end.
    #[test]
    fn a_mention_is_the_word_before_the_cursor() {
        let pools = mention_pools();
        let line = "tell @we and @do now";
        let at = |word: &str| line.find(word).unwrap() + word.len();
        let s = mention(line, at("@we"), &pools);
        assert_eq!((s.start, s.end), (5, 8));
        assert_eq!(s.items[0].value, "@web");
        let s = mention(line, at("@do"), &pools);
        assert_eq!((s.start, s.end), (13, 16));
        let names: Vec<&str> = s.items.iter().map(|i| i.value.as_str()).collect();
        assert_eq!(names, ["@docs"]);
        // Inside a word, the part before the cursor (`@w` of `@we`) is matched, and the
        // whole word is replaced, up to any whitespace (multibyte included).
        let s = mention(line, 7, &pools);
        assert_eq!(s.items.len(), 5);
        assert_eq!((s.start, s.end), (5, 8));
        let s = mention("ask @we\u{e9}b\u{2003}x", 7, &pools);
        assert_eq!((s.start, s.end), (4, "ask @we\u{e9}b".len()));
        assert_eq!(s.items[0].value, "@web");
        let s = mention("@weXYZ", 1, &pools);
        assert_eq!((s.start, s.end, s.items.len()), (0, 6, 5));
        // Not after a mention's word, nor on a char boundary that is not one.
        assert!(mention(line, line.len(), &pools).items.is_empty());
        assert!(mention(line, at("and"), &pools).items.is_empty());
        assert!(mention("@é", 2, &pools).items.is_empty());
    }

    /// Every form of `/read`, and its errors, which say the forms.
    #[test]
    fn read_parses_every_form() {
        let read = |cmd: ReadCmd, on: Option<&str>| {
            Ok(Slash::Read {
                cmd,
                on: on.map(str::to_string),
            })
        };
        let last = |n: u32, orch: bool| ReadCmd::Last { n, orch };
        assert_eq!(parse("/read"), read(last(1, false), None));
        assert_eq!(parse("/read 3"), read(last(3, false), None));
        assert_eq!(parse("/read 50 --orch"), read(last(50, true), None));
        assert_eq!(parse("/read --orch"), read(last(1, true), None));
        assert_eq!(
            parse("/read 2 --on laptop --orch"),
            read(last(2, true), Some("laptop"))
        );
        assert_eq!(
            parse("/read --on='my phone' 4"),
            read(last(4, false), Some("my phone"))
        );
        assert_eq!(parse("/read on"), read(ReadCmd::On, None));
        assert_eq!(
            parse("/read off --on mini"),
            read(ReadCmd::Off, Some("mini"))
        );
        assert_eq!(parse("/read stop"), read(ReadCmd::Stop, None));
        assert_eq!(parse("/read pause"), read(ReadCmd::Pause, None));
        assert_eq!(parse("/read resume"), read(ReadCmd::Resume, None));
        assert_eq!(
            parse("/read skip --on laptop"),
            read(ReadCmd::Skip, Some("laptop"))
        );
        assert_eq!(parse("/read status"), read(ReadCmd::Status, None));
        assert_eq!(parse("/read this"), read(ReadCmd::This, None));
        assert_eq!(
            parse("/read voice 'Daniel (Enhanced)'"),
            read(ReadCmd::Voice("Daniel (Enhanced)".into()), None)
        );
        assert_eq!(
            parse("/read voice en GB"),
            read(ReadCmd::Voice("en GB".into()), None)
        );
        assert_eq!(parse("/read rate 220"), read(ReadCmd::Rate(220), None));
        assert_eq!(parse("/read rate 80"), read(ReadCmd::Rate(80), None));
        // Errors.
        let err = |line: &str| parse(line).unwrap_err();
        for line in ["/read 0", "/read 51", "/read 3x"] {
            assert_eq!(
                err(line),
                "/read N reads the last 1 to 50 messages",
                "{line}"
            );
        }
        for line in ["/read rate 79", "/read rate 501", "/read rate fast"] {
            assert_eq!(
                err(line),
                "/read rate takes 80 to 500 words per minute",
                "{line}"
            );
        }
        assert!(err("/read rate").starts_with("usage: /read rate <wpm>"));
        assert!(err("/read voice").starts_with("usage: /read voice <name>"));
        assert!(err("/read on --orch").contains("/read N --orch"));
        assert!(err("/read status --on laptop").contains("every speaker"));
        let usage = err("/read loud");
        assert!(
            usage.starts_with("usage: /read [on|off|N|this|status | stop|pause|resume|skip]"),
            "{usage}"
        );
        assert!(usage.contains("--on <speaker>") && usage.contains("rate <wpm>"));
        assert!(err("/read 2 3").starts_with("usage: /read"));
        assert_eq!(
            err("/read --on"),
            "--on takes a speaker: its name or device"
        );
        assert_eq!(
            err("/read 2 --on ''"),
            "--on takes a speaker: its name or device"
        );
        assert!(err("/read --on a --on b").starts_with("usage: /read"));
        assert!(err("/read --loud").starts_with("unknown option --loud"));
    }

    /// `/read`'s first word completes and has popup rows, each saying what it does.
    #[test]
    fn read_words_complete_and_suggest() {
        assert_eq!(
            complete("/read st", &[], &[], &[]),
            (None, vec!["stop".to_string(), "status".into()])
        );
        assert_eq!(
            complete("/read pa", &[], &[], &[]),
            (Some("/read pause ".into()), Vec::new())
        );
        assert_eq!(complete("/read 3 ", &[], &[], &[]), (None, Vec::new()));
        let s = suggest("/read ", &Pools::default());
        let words: Vec<&str> = s.items.iter().map(|i| i.value.as_str()).collect();
        assert_eq!(words, READ_WORDS.iter().map(|w| w.0).collect::<Vec<_>>());
        let s = suggest("/read th", &Pools::default());
        assert_eq!(s.items[0].value, "this");
        assert!(s.items[0].detail.contains("selected"));
        assert!(takes_args("/read"));
    }

    #[test]
    fn words_split_on_whitespace_and_quotes() {
        assert_eq!(words(r#"a "b c" 'd' e"#).unwrap(), ["a", "b c", "d", "e"]);
        assert_eq!(words("x ''").unwrap(), ["x", ""]);
    }

    /// `/account [thread] [name] [--outside-pin]`, `/account add <runtime> <name>`,
    /// `/accounts`, and `/new --account`.
    #[test]
    fn account_commands_parse() {
        let account = |thread: Option<&str>, account: Option<&str>, outside_pin| {
            Ok(Slash::Account {
                thread: thread.map(str::to_string),
                account: account.map(str::to_string),
                outside_pin,
            })
        };
        assert_eq!(parse("/account"), account(None, None, false));
        assert_eq!(parse("/account api"), account(Some("api"), None, false));
        assert_eq!(
            parse("/account api work"),
            account(Some("api"), Some("work"), false)
        );
        assert_eq!(
            parse("/account --outside-pin api work"),
            account(Some("api"), Some("work"), true)
        );
        // In a dive one word may be the account: the app decides.
        assert_eq!(
            parse("/account work --outside-pin"),
            account(Some("work"), None, true)
        );
        assert!(parse("/account --outside-pin").is_err());
        assert!(parse("/account a b c").is_err());
        assert_eq!(
            parse("/account --force api"),
            Err(
                "unknown option --force; usage: /account [thread] [name] [--outside-pin] | add \
                 <runtime> <name>"
                    .into()
            )
        );
        assert_eq!(
            parse("/account add claude work"),
            Ok(Slash::AccountAdd {
                runtime: "claude".into(),
                name: "work".into()
            })
        );
        // `add` alone or with one word is a thread's name.
        assert_eq!(parse("/account add"), account(Some("add"), None, false));
        assert_eq!(
            parse("/account add work"),
            account(Some("add"), Some("work"), false)
        );
        assert_eq!(parse("/accounts"), Ok(Slash::Accounts));
        assert!(parse("/accounts claude").is_err());
        assert_eq!(
            parse("/new api --account work --outside-pin"),
            Ok(Slash::New {
                project: "api".into(),
                runtime: None,
                name: None,
                account: Some("work".into()),
                outside_pin: true,
                implement: false,
                setup: false,
                task: None,
            })
        );
        assert_eq!(
            parse("/new api --runtime claude-code:work"),
            Ok(Slash::New {
                project: "api".into(),
                runtime: Some("claude-code:work".into()),
                name: None,
                account: None,
                outside_pin: false,
                implement: false,
                setup: false,
                task: None,
            })
        );
        assert_eq!(
            parse("/new api --runtime claude-code:work --outside-pin"),
            Ok(Slash::New {
                project: "api".into(),
                runtime: Some("claude-code:work".into()),
                name: None,
                account: None,
                outside_pin: true,
                implement: false,
                setup: false,
                task: None,
            })
        );
        assert!(parse("/new api --outside-pin").is_err());
        assert!(parse("/new api --runtime claude-code --outside-pin").is_err());
        assert!(parse("/new api --account").is_err());
        // `--option=value` as `--option value`.
        assert_eq!(
            parse("/new api --account=work --runtime=claude-code --name=api2 --outside-pin"),
            Ok(Slash::New {
                project: "api".into(),
                runtime: Some("claude-code".into()),
                name: Some("api2".into()),
                account: Some("work".into()),
                outside_pin: true,
                implement: false,
                setup: false,
                task: None,
            })
        );
        assert!(parse("/new api --account=work --account x").is_err());
        assert!(parse("/new api --outside-pin=yes --account work").is_err());
        assert!(parse("/new api --box=b").is_err());
    }

    /// `/new <project> --account ` (and `--account=`) completes the accounts of the runtime
    /// the line names (`--runtime`, its runtime part), else of the project's runtime as the
    /// TUI knows it, else of the default runtime; with none known, every runtime's.
    #[test]
    fn new_completes_the_account_of_its_runtime() {
        let accounts = [
            (
                "claude-code".to_string(),
                vec![
                    ("personal".to_string(), "native, logged in".to_string()),
                    ("work".to_string(), "logged in".to_string()),
                ],
            ),
            (
                "codex".to_string(),
                vec![("default".to_string(), "native".to_string())],
            ),
        ];
        let mut pools = Pools {
            accounts: accounts.into_iter().collect(),
            project_runtimes: [("gen".to_string(), "codex".to_string())]
                .into_iter()
                .collect(),
            default_runtime: Some("claude-code".into()),
            ..Default::default()
        };
        let rows = |line: &str, pools: &Pools| -> Vec<(String, String)> {
            suggest(line, pools)
                .items
                .into_iter()
                .map(|i| (i.value, i.detail))
                .collect()
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        let claude = [
            pair("personal", "native, logged in"),
            pair("work", "logged in"),
        ];
        // The default runtime.
        assert_eq!(rows("/new api --account ", &pools), claude);
        assert_eq!(
            rows("/new api --account w", &pools),
            [pair("work", "logged in")]
        );
        // The project's runtime.
        assert_eq!(
            rows("/new gen --account ", &pools),
            [pair("default", "native")]
        );
        // `--runtime`, before or after, with or without `=`, its account part aside.
        assert_eq!(
            rows("/new api --runtime codex --account ", &pools),
            [pair("default", "native")]
        );
        assert_eq!(
            rows(
                "/new gen --runtime=claude-code:work --name x --account ",
                &pools
            ),
            claude
        );
        // `--account=`: the rows replace what follows `=`.
        let s = suggest("/new gen --runtime claude-code --account=wo", &pools);
        assert_eq!(
            (s.start, s.items.len(), s.items[0].value.as_str()),
            ("/new gen --runtime claude-code --account=".len(), 1, "work")
        );
        let s = suggest("/new api --account=", &pools);
        assert_eq!(s.items.len(), 2);
        // Nothing else completes there.
        assert!(rows("/new api ", &pools).is_empty());
        assert!(rows("/new api --name ", &pools).is_empty());
        // A runtime with no accounts listed: none.
        assert!(rows("/new api --runtime gemini --account ", &pools).is_empty());
        // No runtime known: every runtime's, named.
        pools.default_runtime = None;
        assert_eq!(
            rows("/new api --account ", &pools),
            [
                pair("personal", "claude-code · native, logged in"),
                pair("work", "claude-code · logged in"),
                pair("default", "codex · native"),
            ]
        );
    }

    /// `/account` completes threads, then the accounts of the thread named (else of the
    /// thread dived into or selected), with their state; in a dive its first word is an
    /// account too. `/account add` completes the runtimes.
    #[test]
    fn account_arguments_complete_to_accounts() {
        let accounts = [
            (
                "claude-code".to_string(),
                vec![
                    ("personal".to_string(), "native, logged in".to_string()),
                    ("work".to_string(), "logged in".to_string()),
                ],
            ),
            (
                "codex".to_string(),
                vec![("default".to_string(), "native".to_string())],
            ),
        ];
        let mut pools = Pools {
            threads: vec![
                ("api".into(), "idle · claude-code:work · mode auto".into()),
                ("gen".into(), "idle · codex · mode auto".into()),
            ],
            accounts: accounts.into_iter().collect(),
            thread_runtimes: [
                ("api".to_string(), "claude-code".to_string()),
                ("gen".to_string(), "codex".to_string()),
            ]
            .into_iter()
            .collect(),
            account_runtime: Some("codex".into()),
            ..Default::default()
        };
        let rows = |line: &str, pools: &Pools| -> Vec<(String, String)> {
            suggest(line, pools)
                .items
                .into_iter()
                .map(|i| (i.value, i.detail))
                .collect()
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            rows("/account ", &pools),
            [
                pair("api", "idle · claude-code:work · mode auto"),
                pair("gen", "idle · codex · mode auto")
            ]
        );
        assert_eq!(
            rows("/account api ", &pools),
            [
                pair("personal", "native, logged in"),
                pair("work", "logged in")
            ]
        );
        assert_eq!(rows("/account api w", &pools), [pair("work", "logged in")]);
        // No thread named: the selected one's runtime.
        assert_eq!(rows("/account nope ", &pools), [pair("default", "native")]);
        pools.dive = true;
        pools.account_runtime = Some("claude-code".into());
        let first: Vec<String> = rows("/account ", &pools).into_iter().map(|r| r.0).collect();
        assert_eq!(first, ["personal", "work", "api", "gen"]);
        assert_eq!(
            rows("/account add ", &pools),
            [pair("claude-code", "runtime"), pair("codex", "runtime")]
        );
        assert!(rows("/account add codex ", &pools).is_empty());
    }
}

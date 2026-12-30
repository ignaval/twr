//! The event model: envelope, typed payloads and (de)serialization.
//!
//! Every event serializes as one JSON object:
//!
//! ```json
//! {"v":1,"id":"01H...","seq":3,"ts":"2026-09-29T12:00:00.000Z","thread":"t1","turn":2,
//!  "source":"adapter:fake","kind":"agent.text","data":{...},"raw":null}
//! ```
//!
//! `kind` + `data` come from [`EventBody`]. Kinds this build does not know deserialize into
//! [`EventBody::Unknown`] so newer logs stay readable. Payload structs keep unknown keys (for
//! example `<field>_ref` siblings and the `_capped` marker added by
//! [`crate::blob::cap_payload`]) in their `extra` map.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, SubsecRound, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

/// Current envelope schema version (`v`).
pub const SCHEMA_VERSION: u32 = 1;

/// Reserved thread id for hub-scope events (runner.*, pre-target route decisions, hub questions).
/// It never appears in thread lists.
pub const HUB_THREAD: &str = "hub";

/// `ext.twr` key of a confirm card: the hub's own question on [`HUB_THREAD`] that lists what
/// the orchestrator proposed from the user's message (answers and mode changes the hub could
/// not match to a short command), for the user to confirm or cancel. Its value holds the
/// actions (`twr-hub` `hub::proposal`). Only the user answers a confirm card.
pub const PROPOSAL_KEY: &str = "proposal";

/// `attention.resolved` `ext.twr` key of an answer the user gave by a spoken confirmation
/// (`twr-hub` `hub::voice`, `docs/voice.md`): `{heard, phrase, confirm_phrase, readback,
/// verb}`, what the hub proposed and what the device heard. The answer is the user's
/// (`by: user`, the device's source) as a tap on the option would be.
pub const VOICE_KEY: &str = "voice";

/// `ext.twr` key of a delete card: the hub's own question on [`HUB_THREAD`] asking the user to
/// confirm deleting one or more threads (`thread.delete`): for each, its runtime, its worktree
/// (even with uncommitted, hidden or ignored files), its `twr/<name>` branch and the thread
/// itself go. Its value is `{threads: [{thread, name}], losses: [{thread, pending, loss}],
/// asked_by, replaces?, brief?}`: the threads by id and name, in order, what the card says each
/// one loses (as recorded), who asked, the card it replaces, and the card in short
/// ([`DeleteBrief`]) (`twr-hub` `hub::delete`). Like a
/// confirm card ([`is_confirm_card`]), only the user answers it.
pub const DELETE_KEY: &str = "delete";

/// Whether an `attention.raised` on `thread` with `ext` is a card only the user answers: a
/// confirm card ([`PROPOSAL_KEY`]), a delete card ([`DELETE_KEY`]) or a land card
/// ([`crate::land::LAND_KEY`]).
pub fn is_confirm_card(thread: &str, ext: &Option<JsonMap>) -> bool {
    let twr = ext.as_ref().and_then(|e| e.get("twr"));
    thread == HUB_THREAD
        && [PROPOSAL_KEY, DELETE_KEY, crate::land::LAND_KEY]
            .iter()
            .any(|k| twr.and_then(|t| t.get(*k)).is_some_and(|v| !v.is_null()))
}

/// `attention.raised` `ext.twr` key of a hung-turn card (`twr-hub` `hub::stall`): a stalled item
/// the hub raises when a turn has been silent while something waits to start the next one,
/// `{turn, waiting}`, with the options [`HUNG_INTERRUPT`] and [`HUNG_WAIT`].
pub const HUNG_KEY: &str = "hung";
/// A hung-turn card's option that interrupts the turn so that what waits runs.
pub const HUNG_INTERRUPT: &str = "interrupt";
/// A hung-turn card's option that leaves the turn running.
pub const HUNG_WAIT: &str = "wait";

/// Whether an `attention.raised` with `ext` is a hung-turn card ([`HUNG_KEY`]).
pub fn is_hung_card(ext: &Option<JsonMap>) -> bool {
    ext.as_ref()
        .and_then(|e| e.get("twr"))
        .and_then(|t| t.get(HUNG_KEY))
        .is_some_and(|v| !v.is_null())
}

/// `attention.resolved` `ext.twr` key of a plain stalled item the hub closed (`by: timeout`)
/// because a hung-turn card took its place, in the same batch: the card's attn_id. Its
/// thread's activity did not resume.
pub const SUPERSEDED_BY_KEY: &str = "superseded_by";

/// The item that took the place of the one an `attention.resolved` with `ext` closed
/// ([`SUPERSEDED_BY_KEY`]), if another did.
pub fn superseded_by(ext: &Option<JsonMap>) -> Option<&str> {
    ext.as_ref()
        .and_then(|e| e.get("twr"))
        .and_then(|t| t.get(SUPERSEDED_BY_KEY))
        .and_then(Value::as_str)
}

/// `attention.resolved` `ext.twr` key of a stalled item the hub closed (`by: timeout`) because
/// its thread went on working: its runtime said, did or finished something (`true`). A stall
/// closed for anything else (the thread stopped, crashed, was interrupted or parked, its turn
/// failed, the hub's startup found its work gone, a hung-turn card took its place, or someone's
/// event that is no work of the thread's) has none: a client keeps showing that one.
pub const WENT_ON_KEY: &str = "went_on";

/// Whether the `attention.resolved` with `ext` closed a stall because its thread went on
/// working ([`WENT_ON_KEY`]).
pub fn went_on(ext: &Option<JsonMap>) -> bool {
    ext.as_ref()
        .and_then(|e| e.get("twr"))
        .and_then(|t| t.get(WENT_ON_KEY))
        .and_then(Value::as_bool)
        == Some(true)
}

/// `attention.raised` `ext.twr` key of an item the hub raised because its own machine has no
/// internet connection (`twr-hub` `hub::net`): `{since}`, when the connection was lost (RFC
/// 3339). Its reason is `stalled`. The hub raises one on [`HUB_THREAD`] for the outage (its
/// checks of the model APIs fail), and a thread on the hub's own box that is silent for the
/// stall threshold meanwhile gets its stall with it instead of a plain one: its runtime cannot
/// reach its model API. Both close when the connection is back, [`BACK_ONLINE_KEY`].
pub const OFFLINE_KEY: &str = "offline";

/// `attention.resolved` `ext.twr` key of an item marked [`OFFLINE_KEY`] the hub closed (`by:
/// timeout`) because the connection came back: when (RFC 3339).
pub const BACK_ONLINE_KEY: &str = "back_online";

/// When the connection was lost, for an `attention.raised` by `source` with `ext` that is one
/// of the hub's items about it ([`OFFLINE_KEY`]).
pub fn offline_since(source: &Source, ext: &Option<JsonMap>) -> Option<DateTime<Utc>> {
    if *source != Source::Hub {
        return None;
    }
    let since = ext
        .as_ref()?
        .get("twr")?
        .get(OFFLINE_KEY)?
        .get("since")?
        .as_str()?;
    DateTime::parse_from_rfc3339(since)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

/// `conversation.update` `ext.twr` key of a routine update the hub mirrors into the
/// orchestrator's conversation (`twr-hub` `hub::updates`): one that tells of work going on, not
/// of something to decide. Its value says which: [`ROUTINE_INTERIM`], [`ROUTINE_BACKGROUND_DONE`]
/// or [`ROUTINE_AUTO_WAKE`]. A client may fold a thread's routine updates into one line (and a
/// summary of them, `summary.thread`); the hub drops all but the newest of a thread's from the
/// background facts it gives the orchestrator. `null`: no routine update, whatever its words
/// say (a failed turn's report, though tasks ran on after it). Updates written before it have
/// none.
pub const ROUTINE_KEY: &str = "routine";
/// [`ROUTINE_KEY`]: an interim report (its turn yielded with background tasks still running).
pub const ROUTINE_INTERIM: &str = "interim";
/// [`ROUTINE_KEY`]: "X background work finished."
pub const ROUTINE_BACKGROUND_DONE: &str = "background_done";
/// [`ROUTINE_KEY`]: the hub woke the worker after its background work, or chose not to.
pub const ROUTINE_AUTO_WAKE: &str = "auto_wake";

/// The kind of routine update a `conversation.update` with `ext` is ([`ROUTINE_KEY`]), if it
/// is one.
pub fn routine_of(ext: &Option<JsonMap>) -> Option<&str> {
    ext.as_ref()
        .and_then(|e| e.get("twr"))
        .and_then(|t| t.get(ROUTINE_KEY))
        .and_then(Value::as_str)
}

/// `conversation.update` `ext.twr` key (`true`) of an update that only tells of work going on
/// or of a request dealt with: a loop set up or started, a watch set, a request answered. The
/// apps fold consecutive ones, and every routine one ([`ROUTINE_KEY`]), into one line, so the
/// conversation keeps what was said, what waits for the user and what finished. Unlike a
/// routine update it still reaches the orchestrator's background facts.
pub const ACTIVITY_KEY: &str = "activity";

/// Whether a `conversation.update` with `ext` is activity ([`ACTIVITY_KEY`] or
/// [`ROUTINE_KEY`]).
pub fn is_activity(ext: &Option<JsonMap>) -> bool {
    routine_of(ext).is_some()
        || ext
            .as_ref()
            .and_then(|e| e.get("twr"))
            .and_then(|t| t.get(ACTIVITY_KEY))
            == Some(&Value::Bool(true))
}

/// `ext.twr.`[`DELETE_KEY`] key of a delete card's short form ([`DeleteBrief`]).
pub const DELETE_BRIEF_KEY: &str = "brief";

/// A delete card in short, for a client to show before (or instead of) its whole summary:
/// its question, a line for each thread with what it loses that nothing else keeps, and what
/// goes for good. The hub adds it to the card (`ext.twr.delete.brief`); the summary still says
/// all of it. A card without one (raised before, or with its `ext` cut) has only the summary.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DeleteBrief {
    /// The question (`Delete 5 threads?`, `Delete thread api (project web)?`).
    pub title: String,
    /// Why this card replaces another one, when it does (what changed since).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Each thread, in the card's order.
    pub threads: Vec<DeleteBriefThread>,
    /// What goes for good and how long the trash keeps the rest (`Deletes 1.9 GB of build
    /// output outright; the rest (160 MB) goes to the trash for 7 days.`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<String>,
}

/// One thread of a [`DeleteBrief`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DeleteBriefThread {
    /// Its name.
    pub name: String,
    /// Its project, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// What deleting it loses, in short (`2 unpushed commits, 3 uncommitted files`), or that
    /// it loses nothing unique.
    pub risk: String,
    /// It cannot be deleted as things are (the summary says why).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
    /// It loses nothing that is not kept elsewhere or in the trash (a client may list such
    /// threads together).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub clean: bool,
}

/// The short form of delete card `ext` raised on `thread`, if it is one that has it.
pub fn delete_brief(thread: &str, ext: &Option<JsonMap>) -> Option<DeleteBrief> {
    if thread != HUB_THREAD {
        return None;
    }
    let brief = ext
        .as_ref()?
        .get("twr")?
        .get(DELETE_KEY)?
        .get(DELETE_BRIEF_KEY)?;
    serde_json::from_value(brief.clone())
        .ok()
        .filter(|b: &DeleteBrief| !b.title.is_empty())
}

/// Whether an `attention.raised` on `thread` with `ext` is a delete card ([`DELETE_KEY`]).
pub fn is_delete_card(thread: &str, ext: &Option<JsonMap>) -> bool {
    thread == HUB_THREAD
        && ext
            .as_ref()
            .and_then(|e| e.get("twr"))
            .and_then(|t| t.get(DELETE_KEY))
            .is_some_and(|v| !v.is_null())
}

/// JSON object map used for `ext` and `extra`.
pub type JsonMap = Map<String, Value>;

/// Generates a new ULID string.
pub fn new_id() -> String {
    // Monotonic within the process: ids made in the same millisecond still sort in creation
    // order (threads created back to back list, and tie-break, deterministically).
    static GEN: std::sync::Mutex<ulid::Generator> = std::sync::Mutex::new(ulid::Generator::new());
    let mut g = GEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match g.generate() {
        Ok(id) => id.to_string(),
        Err(_) => ulid::Ulid::generate().to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Envelope
// ---------------------------------------------------------------------------------------------

/// One entry in a thread's append-only log.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// Schema version, currently [`SCHEMA_VERSION`].
    pub v: u32,
    /// ULID, globally unique.
    pub id: String,
    /// Per-thread monotonic sequence number.
    pub seq: u64,
    /// Wall-clock timestamp (serialized as RFC3339 UTC with millisecond precision).
    pub ts: DateTime<Utc>,
    /// Thread id ([`HUB_THREAD`] for hub-scope events).
    pub thread: String,
    /// 1-based turn number, set on events belonging to a turn.
    pub turn: Option<u64>,
    /// Who produced the event.
    pub source: Source,
    /// `kind` + `data`.
    pub body: EventBody,
    /// Optional pointer (`sha256:<hex>`) to the stored raw runtime message.
    pub raw: Option<String>,
}

impl Event {
    /// Builds an event with a fresh id and the current time (truncated to milliseconds so it
    /// round-trips exactly through JSON).
    pub fn new(
        thread: impl Into<String>,
        seq: u64,
        turn: Option<u64>,
        source: Source,
        body: EventBody,
    ) -> Self {
        Event {
            v: SCHEMA_VERSION,
            id: new_id(),
            seq,
            ts: Utc::now().trunc_subsecs(3),
            thread: thread.into(),
            turn,
            source,
            body,
            raw: None,
        }
    }

    /// The event kind string, e.g. `agent.text`.
    pub fn kind(&self) -> &str {
        self.body.kind()
    }

    /// Whether this event belongs on the hub control stream.
    pub fn is_control(&self) -> bool {
        self.body.is_control()
    }
}

/// Owned wire shape of an [`Event`], for deserialization.
#[derive(Deserialize)]
struct WireEvent {
    v: u32,
    id: String,
    seq: u64,
    #[serde(with = "rfc3339_millis")]
    ts: DateTime<Utc>,
    thread: String,
    #[serde(default)]
    turn: Option<u64>,
    source: Source,
    kind: String,
    #[serde(default)]
    data: Value,
    #[serde(default)]
    raw: Option<String>,
}

/// [`WireEvent`] with its `data` left as JSON text, parsed by `kind` straight into its type
/// ([`EventBody::from_kind_json`]): only from serde_json's own text deserializer
/// ([`crate::proto::ServerMessage::from_line`]), which alone has the text to lend.
#[derive(Deserialize)]
pub(crate) struct WireEventText<'a> {
    v: u32,
    id: String,
    seq: u64,
    #[serde(with = "rfc3339_millis")]
    ts: DateTime<Utc>,
    thread: String,
    #[serde(default)]
    turn: Option<u64>,
    source: Source,
    kind: String,
    #[serde(default, borrow)]
    data: Option<&'a serde_json::value::RawValue>,
    #[serde(default)]
    raw: Option<String>,
}

impl WireEventText<'_> {
    /// The event.
    pub(crate) fn into_event(self) -> Result<Event, serde_json::Error> {
        Ok(Event {
            body: EventBody::from_kind_json(&self.kind, self.data.map(|d| d.get()))?,
            v: self.v,
            id: self.id,
            seq: self.seq,
            ts: self.ts,
            thread: self.thread,
            turn: self.turn,
            source: self.source,
            raw: self.raw,
        })
    }
}

/// Borrowed wire shape used for serialization (keeps payload field order).
#[derive(Serialize)]
struct WireEventRef<'a> {
    v: u32,
    id: &'a str,
    seq: u64,
    #[serde(with = "rfc3339_millis")]
    ts: &'a DateTime<Utc>,
    thread: &'a str,
    turn: Option<u64>,
    source: &'a Source,
    kind: &'a str,
    data: DataOf<'a>,
    raw: &'a Option<String>,
}

impl Serialize for Event {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        WireEventRef {
            v: self.v,
            id: &self.id,
            seq: self.seq,
            ts: &self.ts,
            thread: &self.thread,
            turn: self.turn,
            source: &self.source,
            kind: self.body.kind(),
            data: DataOf(&self.body),
            raw: &self.raw,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Event {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let w = WireEvent::deserialize(deserializer)?;
        let body = EventBody::from_kind_data(&w.kind, w.data).map_err(serde::de::Error::custom)?;
        Ok(Event {
            v: w.v,
            id: w.id,
            seq: w.seq,
            ts: w.ts,
            thread: w.thread,
            turn: w.turn,
            source: w.source,
            body,
            raw: w.raw,
        })
    }
}

/// RFC3339 UTC with milliseconds and a `Z` suffix; accepts any RFC3339 offset on input.
mod rfc3339_millis {
    use chrono::{DateTime, SecondsFormat, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(ts: &&DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&ts.to_rfc3339_opts(SecondsFormat::Millis, true))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        let s = String::deserialize(d)?;
        DateTime::parse_from_rfc3339(&s)
            .map(|t| t.with_timezone(&Utc))
            .map_err(serde::de::Error::custom)
    }
}

// ---------------------------------------------------------------------------------------------
// Source
// ---------------------------------------------------------------------------------------------

/// Producer of an event. Serializes as `adapter:<name>`, `hub`, `user:<client>`,
/// `orchestrator` or `decision:<provider>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    /// A runtime adapter, e.g. `adapter:claude-code`.
    Adapter(String),
    /// The hub itself.
    Hub,
    /// A user client, e.g. `user:tui`.
    User(String),
    /// The orchestrator thread.
    Orchestrator,
    /// A decision provider, e.g. `decision:code`.
    Decision(String),
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Source::Adapter(n) => write!(f, "adapter:{n}"),
            Source::Hub => f.write_str("hub"),
            Source::User(c) => write!(f, "user:{c}"),
            Source::Orchestrator => f.write_str("orchestrator"),
            Source::Decision(p) => write!(f, "decision:{p}"),
        }
    }
}

/// Error parsing a [`Source`] string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid event source: {0:?}")]
pub struct ParseSourceError(pub String);

impl FromStr for Source {
    type Err = ParseSourceError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseSourceError(s.to_string());
        match s {
            "hub" => return Ok(Source::Hub),
            "orchestrator" => return Ok(Source::Orchestrator),
            _ => {}
        }
        let (prefix, rest) = s.split_once(':').ok_or_else(err)?;
        if rest.is_empty() {
            return Err(err());
        }
        match prefix {
            "adapter" => Ok(Source::Adapter(rest.to_string())),
            "user" => Ok(Source::User(rest.to_string())),
            "decision" => Ok(Source::Decision(rest.to_string())),
            _ => Err(err()),
        }
    }
}

impl Serialize for Source {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

// ---------------------------------------------------------------------------------------------
// Enums used in payloads
// ---------------------------------------------------------------------------------------------

/// Who started a turn (`turn.started.from`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnFrom {
    /// The user, directly or via routing.
    #[default]
    User,
    /// The orchestrator thread.
    Orchestrator,
    /// The runtime resumed itself, for example after a background task completed.
    Runtime,
}

/// How a turn ended (`turn.ended.result`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnResult {
    /// The runtime finished the turn normally.
    #[default]
    Completed,
    /// The runtime reported an error.
    Error,
    /// The turn was interrupted (stop, park, user interrupt).
    Interrupted,
}

/// Why an item needs attention, in priority order (`attention.raised.reason`).
///
/// The derived `Ord` follows declaration order, which is the attention priority:
/// permission, question, error, review, stalled.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum AttentionReason {
    /// The agent wants permission to use a tool.
    #[default]
    Permission,
    /// The agent asked the user a question.
    Question,
    /// The turn failed or the process crashed.
    Error,
    /// A finished turn needs review (graded gave_up / needs_verification).
    Review,
    /// No progress for longer than the stall threshold.
    Stalled,
}

impl AttentionReason {
    /// Priority rank, 0 = most urgent.
    pub fn priority(self) -> u8 {
        self as u8
    }

    /// Whether this reason blocks the agent until the user answers.
    pub fn is_blocking(self) -> bool {
        matches!(
            self,
            AttentionReason::Permission | AttentionReason::Question
        )
    }
}

/// Who resolved an attention item (`attention.resolved.by`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolvedBy {
    /// A user client.
    #[default]
    User,
    /// The orchestrator (guarded by the relay rule).
    Orchestrator,
    /// A transient error was retried automatically.
    AutoRetry,
    /// The item timed out.
    Timeout,
    /// The thread stopped or its process died.
    ThreadStopped,
}

/// Decision site (`decision.made.site`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionSite {
    /// Routing a user message to a thread.
    #[default]
    Route,
    /// Grading a finished turn.
    Grade,
    /// Classifying a block as user-blocked or transient.
    BlockKind,
}

/// Decision provider (`decision.made.provider`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionProvider {
    /// Deterministic code rules.
    #[default]
    Code,
    /// The orchestrator thread.
    Orchestrator,
    /// The user answered.
    User,
}

impl DecisionProvider {
    /// Wire name (`code`, `orchestrator`, ...), also the `decision:<provider>` source name.
    pub fn as_str(self) -> &'static str {
        match self {
            DecisionProvider::Code => "code",
            DecisionProvider::Orchestrator => "orchestrator",
            DecisionProvider::User => "user",
        }
    }
}

/// Turn grade (`report.ready.grade`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    /// The turn achieved its goal.
    #[default]
    Success,
    /// Partially done.
    Partial,
    /// The agent gave up.
    GaveUp,
    /// Done but needs the user to verify.
    NeedsVerification,
}

impl Grade {
    /// Grades that raise a `review` attention.
    pub fn needs_review(self) -> bool {
        matches!(self, Grade::GaveUp | Grade::NeedsVerification)
    }
}

// ---------------------------------------------------------------------------------------------
// Payloads
// ---------------------------------------------------------------------------------------------

/// `thread.created`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadCreated {
    /// Human-facing unique name.
    pub name: String,
    /// Project name, if bound to one.
    pub project: Option<String>,
    /// Repository path.
    pub repo: Option<String>,
    /// Worktree path the agent runs in.
    pub worktree: Option<String>,
    /// Box the thread runs on (`local` by default).
    #[serde(rename = "box")]
    pub box_name: String,
    /// Adapter/runtime name, e.g. `claude-code`.
    pub runtime: String,
    /// Runtime permission mode.
    pub mode: String,
    /// Extra names the thread answers to.
    pub aliases: Vec<String>,
    /// Runtime-specific extras (`ext.<runtime>`, `ext.twr.role`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `thread.started` / `thread.parked` / `thread.resumed` / `thread.stopped`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionPayload {
    /// Runtime session id, when known.
    pub session_id: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `task.updated`: session-scoped work, independent of the foreground turn.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskUpdated {
    /// Stable identifier within this runtime process.
    pub task_id: String,
    /// True while work remains; false on completion, failure or cancellation.
    pub running: bool,
    /// Short human-readable description.
    pub description: String,
    /// A liveness observation, rather than forward progress (does not reset stalls).
    pub heartbeat: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown fields.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `thread.crashed`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadCrashed {
    /// Process exit code (None if killed by a signal or unknown).
    pub exit_code: Option<i32>,
    /// Last bytes of stderr.
    pub stderr_tail: String,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// Who changed a thread's runtime settings (`thread.mode_changed.by`,
/// `thread.model_changed.by`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangedBy {
    /// A user client (`thread.set_mode` / `thread.set_model`, `twr mode` / `twr model`).
    #[default]
    User,
    /// The orchestrator: a mode change relaying what the user explicitly asked for (the hub
    /// checks the user's message, as for answers), or a model / effort change it applied.
    Orchestrator,
}

/// `thread.mode_changed`: the thread's permission mode is now `mode`. A runtime started from
/// here on starts in it; a live one is restarted on its session once it is idle (the hub,
/// `thread.set_mode`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadModeChanged {
    /// The new permission mode, in its canonical spelling.
    pub mode: String,
    /// The mode before.
    pub previous: String,
    /// Who changed it.
    pub by: ChangedBy,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `thread.model_changed`: the thread's model and reasoning effort are now `model` and
/// `effort` (`None`: the runtime's default). A runtime started from here on starts with them;
/// a live one is restarted on its session once it is idle (the hub, `thread.set_model`).
/// Both values are always given, changed or not, next to the ones before.
///
/// With `runtime`, the thread also moved to another runtime (harness): a session cannot move
/// between runtimes, so the thread has no session until its new runtime starts one, and the
/// first turn of that session carries a handoff of what the previous one did (the hub,
/// [`crate::reduce::ThreadView::handoff_pending`]). `ext.twr` holds what the new runtime
/// needs (`acp_command`, `acp_attach`, `acp_preset`, as on `thread.created`) and the previous
/// session's id (`previous_session`).
///
/// A move to another account (`account_changed`) sets `account` and `previous_account`
/// (`None`: the native account), and also `runtime` and `previous_runtime` (equal when only
/// the account changes): a session does not move between accounts either, so the same
/// handoff follows.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadModelChanged {
    /// The new model (the runtime's id or alias, as given); `None`: the runtime's default.
    pub model: Option<String>,
    /// The new reasoning effort, in its canonical spelling for the runtime; `None`: the
    /// runtime's default.
    pub effort: Option<String>,
    /// The model before.
    pub previous_model: Option<String>,
    /// The reasoning effort before.
    pub previous_effort: Option<String>,
    /// The new runtime, when the thread moved to another one (`None`: the runtime did not
    /// change).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    /// The runtime before, with `runtime`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_runtime: Option<String>,
    /// The thread moved to another account (`account`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub account_changed: bool,
    /// The new account, with `account_changed` (`None`: the native account).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The account before, with `account_changed` (`None`: the native account).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_account: Option<String>,
    /// Who changed them.
    pub by: ChangedBy,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `thread.renamed`: a worker thread's new name (`thread.rename`, `twr rename`, the
/// orchestrator's `rename_thread`). Its worktree path and branch stay as they were made (they
/// keep the name the thread had then), and so do its aliases; its earlier names stay reserved
/// for it ([`crate::reduce::ThreadView::former_names`]).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadRenamed {
    /// The new name.
    pub name: String,
    /// The name before.
    pub previous: String,
    /// Who renamed it.
    pub by: ChangedBy,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `ext.twr.reason` of the `thread.stopped` that closes a runtime the hub restarts for a
/// permission mode change (`thread.mode_changed`): not a stop the user asked for, so the
/// thread does not count as stopped ([`crate::reduce::ThreadView::stopped`]); the runtime
/// starts again on the same session.
pub const MODE_RESTART_REASON: &str = "mode_change";

/// `ext.twr.reason` of the `thread.stopped` that closes a runtime the hub restarts for a
/// model or reasoning effort change only (`thread.model_changed`; a restart that applies a new
/// permission mode too says [`MODE_RESTART_REASON`]). Like that one, the thread does not count
/// as stopped and the runtime starts again on the same session.
pub const MODEL_RESTART_REASON: &str = "model_change";

/// `ext.twr.reason` of the `thread.stopped` that closes a runtime the hub replaces with
/// another runtime (`thread.model_changed` with a `runtime`). The thread does not count as
/// stopped; its next turn starts a new session of the new runtime, with a handoff.
pub const RUNTIME_RESTART_REASON: &str = "runtime_change";

/// `ext.twr.reason` of the `thread.stopped` that closes a runtime the hub replaces with the
/// same or another runtime on another account (`thread.model_changed` with
/// `account_changed`). Like [`RUNTIME_RESTART_REASON`], the thread does not count as stopped;
/// its next turn starts a new session on the new account, with a handoff.
pub const ACCOUNT_RESTART_REASON: &str = "account_change";

/// `ext.twr.reason` of the `thread.stopped` that closes an idle runtime the hub stops to trim
/// its thread's worktree (`thread.trim`): its build output goes while no runtime works in it.
/// The thread does not count as stopped; its next prompt resumes the session.
pub const TRIM_RESTART_REASON: &str = "trim";

/// `ext.twr.reason` of the `thread.stopped` that closes an idle runtime on an SSH box the hub
/// switches to the build it launched there (the box's daemon ran another build of the same
/// runner protocol): every runtime of the box is stopped, the daemon replaced, and the thread
/// does not count as stopped; its next prompt resumes the session on the new daemon.
pub const BOX_UPGRADE_REASON: &str = "box_upgrade";
/// Idle resumable runtime retired to free a machine-wide runner slot.
pub const BOX_CAPACITY_REASON: &str = "box_capacity";

/// `ext.twr.reason` of the `thread.stopped` that closes a remote box's runtime its runner
/// stopped because the runner itself was stopping (`twr runner stop`, `twr box restart`, a
/// service or the machine shutting down: [`crate::runner::EXIT_RUNNER_STOPPED`]). The runtime
/// ended cleanly with its runner; no one stopped the thread. Like the hub's own shutdown
/// ([`crate::reduce::HUB_SHUTDOWN_REASON`]) the thread counts as stopped, not by anyone
/// ([`crate::reduce::ThreadView::stopped_by_hub`]): its loop goes on, and the next message
/// resumes its session once the box is back. A client that does not know the reason reads it
/// as a plain stop.
pub const BOX_STOPPED_REASON: &str = "box_stopped";

/// How a runtime's exit reads in what the hub and its clients say of a crash
/// (`thread.crashed` `exit_code` and the last line of its `stderr_tail`): `exit code 3` for a
/// non-zero code; `exit code 0` said as such (the runtime ended on its own, without an
/// error, where twr did not expect it to); `killed by a signal` when there is no code and
/// nothing of twr's explains the end; nothing when the last line is twr's own explanation (a
/// runner or the hub that recorded the end without a code: `twr: ...`, `twr runner: ...`).
pub fn exit_words(exit_code: Option<i32>, stderr_tail: &str) -> Option<String> {
    match exit_code {
        Some(c) => Some(format!("exit code {c}")),
        None if last_line(stderr_tail).is_some_and(|l| l.starts_with("twr")) => None,
        None => Some("killed by a signal".into()),
    }
}

/// What a thread's crash item says (`attention.raised` `summary` with `thread.crashed`): its
/// name and how its runtime ended ([`exit_words`]), then the last line of the runtime's stderr
/// when there is one. An exit code 0 is no crash of the process: the runtime exited on its own.
pub fn crash_summary(name: &str, exit_code: Option<i32>, stderr_tail: &str) -> String {
    let what = match exit_code {
        Some(0) => ": its agent exited on its own (exit code 0)".to_string(),
        _ => match exit_words(exit_code, stderr_tail) {
            Some(w) => format!(" crashed ({w})"),
            None => " crashed".to_string(),
        },
    };
    match last_line(stderr_tail) {
        Some(l) => format!("{name}{what}: {l}"),
        None => format!("{name}{what}"),
    }
}

/// The last line of `s` that is not blank, trimmed.
fn last_line(s: &str) -> Option<&str> {
    s.lines().rev().map(str::trim).find(|l| !l.is_empty())
}

/// `task.updated` `task_id` prefix of a job (`twr job run`, the hub's `job.start`): a command
/// the hub runs for a thread, recorded as one of its background tasks by the hub
/// (`Source::Hub`). Unlike a runtime's own tasks, it outlives the runtime that was up when it
/// started (a restart, a stop, a park, an attach): only its own end removes it
/// ([`crate::reduce::BackgroundTask::job`]).
pub const JOB_TASK_PREFIX: &str = "job:";

/// Whether an event from `source` with `body` is a job's task record (`task.updated` of a
/// [`JOB_TASK_PREFIX`] task, which only the hub writes): what the job does, not the runtime.
pub fn is_job_task(source: &Source, body: &EventBody) -> bool {
    matches!(body, EventBody::TaskUpdated(p) if *source == Source::Hub && p.task_id.starts_with(JOB_TASK_PREFIX))
}

/// `task.updated` `task_id` prefix of a review loop's review run (`loop:<loop id>`, recorded by
/// the hub, `twr-hub` `hub::loops`): the reviewer the hub runs for a thread in its loop. Like a
/// job ([`JOB_TASK_PREFIX`]) it is the hub's, outlives the thread's runtime and is ended only by
/// its own end; unlike one it is no work of the thread's agent (no slot, no wake, no lost-job
/// prompt), and its update says what it runs in `ext.twr.loop_review = {loop, round, runtime,
/// model, effort, log}` (its process group, once started, in `ext.twr.job.pgid` and
/// `start_time`, as a job's).
pub const LOOP_TASK_PREFIX: &str = "loop:";

/// Whether an event from `source` with `body` is a review run's task record ([`LOOP_TASK_PREFIX`],
/// which only the hub writes).
pub fn is_loop_task(source: &Source, body: &EventBody) -> bool {
    matches!(body, EventBody::TaskUpdated(p) if *source == Source::Hub && p.task_id.starts_with(LOOP_TASK_PREFIX))
}

/// Whether an event is the task record of work the hub runs for a thread: a job
/// ([`is_job_task`]) or a review run ([`is_loop_task`]). Neither is the runtime's: it outlives
/// it, and no end of the runtime clears it.
pub fn is_hub_task(source: &Source, body: &EventBody) -> bool {
    is_job_task(source, body) || is_loop_task(source, body)
}

/// `ext.twr` key (`true`) on a `thread.started` / `thread.resumed` of a runtime the thread
/// moved away from (`thread.model_changed` with a `runtime`) before that start was recorded:
/// the start is the previous runtime's, never the new runtime's session
/// ([`crate::reduce::ThreadView::handoff_pending`]), and the hub replaces that runtime.
pub const RUNTIME_MOVED_KEY: &str = "runtime_moved";

/// `ext.twr` key of a `thread.model_changed` that moves the thread back to a runtime it left
/// earlier: the session of that runtime it left then (a string), which its next start resumes
/// instead of starting a new one ([`crate::reduce::ThreadView::resume_session`]).
pub const RESUME_SESSION_KEY: &str = "resume_session";

/// `ext.twr` key of the `turn.started` that carries a pending resume
/// ([`RESUME_SESSION_KEY`]): the session it resumes (a string). Its failure before the
/// runtime started a session drops the resume
/// ([`crate::reduce::ThreadView::resume_failed_turn`]).
pub const RESUMES_KEY: &str = "resumes";

/// `ext.twr` key of the `turn.started` that would have carried a pending resume
/// ([`RESUME_SESSION_KEY`]) but drops it: the session no longer holds when the turn starts
/// (its account was removed since, or is in another directory or reached by another path:
/// `hub::switch`), so the turn starts a new session with the full handoff instead. The
/// session it drops (a string); the fold clears the resume and keeps the move pending
/// ([`crate::reduce::ThreadView::resume_session`]).
pub const RESUME_DROPPED_KEY: &str = "resume_dropped";

/// `ext.twr` key next to [`RESUME_DROPPED_KEY`]: why the resume was dropped (a string, for
/// the transcript).
pub const RESUME_DROPPED_WHY_KEY: &str = "resume_dropped_why";

/// `ext.twr` key of a `conversation.update` on a worker thread that turns the hub's offers to
/// compact its context once its prompt cache expired off (`"off"`) or back on (`"on"`)
/// ([`crate::reduce::ThreadView::idle_compaction_off`]).
pub const IDLE_COMPACTION_KEY: &str = "idle_compaction";

/// `ext.twr` key of a thread's account (a string; absent: the native account). On
/// `thread.created` and on a `thread.model_changed` that moves the thread to an account, the
/// account it runs on from then on; on a `thread.started`, the account that process runs
/// (stamped by the hub, next to `runtime`): a start of another account than the one the
/// thread moved to is not the new session ([`crate::reduce::ThreadView::handoff_pending`]).
pub const ACCOUNT_KEY: &str = "account";

/// `ext.twr` key of a named account's config directory (a string), next to
/// [`ACCOUNT_KEY`] on `thread.created` and on an account move: the directory the session
/// began in; on a `thread.started` / `thread.resumed` the hub stamps, the one that process
/// runs in.
pub const ACCOUNT_DIR_KEY: &str = "account_dir";
/// `ext.twr` key: the path a named account's runtimes get as its directory
/// (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, ...), as configured when the thread got the account;
/// [`ACCOUNT_DIR_KEY`] is the same directory with links followed. A runtime may key what it
/// keeps elsewhere on that path (Claude Code's macOS Keychain entry hashes it), so the thread
/// keeps using it while it still leads to that directory.
pub const ACCOUNT_ENV_DIR_KEY: &str = "account_env_dir";
/// `ext.twr` key on a `thread.started` / `thread.resumed` the hub stamps for the native
/// account (a string): the runtime's own directory that process ran in, as the hub's selector
/// variable has it (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, ...; unset: the runtime's default in
/// `$HOME`), links followed where it exists. Only stamped: the process's environment is not
/// changed. A move back resumes a native session only in that directory; a start without it
/// (from before the key, or on another box) is taken to be in it.
pub const SESSION_STORE_KEY: &str = "session_store";
/// `ext.twr` key on a `thread.started` / `thread.resumed` the hub stamps for the native
/// account on its own box, with [`SESSION_STORE_KEY`]: the runtime's selector variable
/// (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, ...) as that process got it, `null` when it was not set
/// (or empty). A relative value is made absolute under the directory the process started in;
/// links are not followed: a runtime may key its login on the variable's spelling (Claude
/// Code's macOS Keychain entry: none when unset, a hash of the path when set), so two paths to
/// one directory, or the default directory spelled out, are two logins. A move back resumes a
/// native session only with the variable as it was; a start without the key (from before it)
/// is taken to have had it so.
pub const NATIVE_SELECTOR_KEY: &str = "native_selector";
/// `ext.twr` key on a `thread.started` / `thread.resumed` the hub stamps (a number): the login
/// generation of the account that process ran on
/// ([`crate::account::AccountsView::login_generation`]), absent when 0. A move back resumes a
/// session only under the generation it ran in: a login recorded since may be another
/// organization's.
pub const ACCOUNT_LOGIN_KEY: &str = "account_login";
/// `ext.twr` key on a `thread.started` / `thread.resumed` the hub stamps on its own box (a
/// string): the login note of the directory that process's login lives in when it started
/// ([`crate::account::login_note`]: the named account's directory, or the native account's
/// session store), absent when there was none. `twr account login` and `add` write a new note
/// after each login they run, in any workspace (the accounts root is shared): a move back
/// resumes a session only while the note is the one it started under (absent: none since).
pub const LOGIN_NOTE_KEY: &str = "login_note";

/// `ext.twr` key of a thread's own account pin on `thread.created` (a string, the pin's
/// items comma-separated, [`crate::account::Pin`]): what the thread was asked to run on.
pub const ACCOUNT_PIN_KEY: &str = "account_pin";

/// `ext.twr` key of the configured project whose account pins and exclusions apply to a
/// thread made for a repository path (a string, on `thread.created`): the project of that
/// repository (the same git repository, however the path names it: an alias, a subdirectory,
/// another worktree of it). Absent when the thread was made for the configured project by
/// name (`configured_project`: that project's pins apply) or for a repository no configured
/// project has. [`crate::reduce::ThreadView::pins_project`].
pub const ACCOUNT_PROJECT_KEY: &str = "account_project";

/// `ext.twr` key of why a thread got its account (a string: `explicit`, `project`,
/// `default`, `config` for the orchestrator's configured account, or `override` when the user
/// moved it outside its pin). Absent for the native account nothing else chose.
pub const ACCOUNT_REASON_KEY: &str = "account_reason";

/// `ext.twr` key of an `acp` thread's agent: its argv (a JSON array of strings). On
/// `thread.created` and on a `thread.model_changed` that moves the thread to an agent, the
/// agent the thread runs from then on; on a `thread.started` / `thread.resumed`, the agent
/// that process runs (stamped by the hub or the runner that started it; missing from runners
/// before agent stamps). Two agents of one adapter (`acp`) differ only here: a start of
/// another agent than the one the thread moved to is not the new runtime's session
/// ([`crate::reduce::ThreadView::handoff_pending`]).
pub const ACP_COMMAND_KEY: &str = "acp_command";

/// `ext.twr.acp_command` ([`ACP_COMMAND_KEY`]) of `ext`, when it is an array.
pub fn acp_command(ext: Option<&JsonMap>) -> Option<&serde_json::Value> {
    ext?.get("twr")?
        .get(ACP_COMMAND_KEY)
        .filter(|v| v.is_array())
}

/// `ext.twr` key of a turn the runtime started on its own: on its `turn.started{from: runtime}`
/// and its `turn.ended`, the adapter's id for it (a string, unique within the runtime process).
/// The hub numbers such a turn, or drops its start while a turn of its own is open; an end
/// with this key closes only the open turn whose start carried the same id (`Adapter`).
pub const RUNTIME_TURN_KEY: &str = "runtime_turn";

/// `ext.twr.runtime_turn` ([`RUNTIME_TURN_KEY`]) of `ext`.
pub fn runtime_turn(ext: Option<&JsonMap>) -> Option<&str> {
    ext?.get("twr")?.get(RUNTIME_TURN_KEY)?.as_str()
}

/// `ext.twr` key of a tool call: the step the agent's own plan has in progress from this call
/// on, when the call changes it (a string; empty: none is). Claude Code's `TodoWrite` and
/// `TaskUpdate` calls carry it; a thread's activity line leads with it
/// ([`crate::activity`]).
pub const STEP_KEY: &str = "step";

/// `ext.twr` key of a tool call: what the agent said the call is for (a string, an imperative
/// such as `Run the TUI tests`: Claude Code's Bash `description`). A thread's activity line
/// says it ([`crate::activity::tool_phrase`]).
pub const PURPOSE_KEY: &str = "purpose";

/// `ext.twr` key of a runtime's `task.updated`: the tool call (its `call_id`) the task runs in
/// the foreground of, while that call waits for it (a string). Claude Code says so of a Bash
/// command or subagent it did not start in the background (`task_started` with
/// `is_backgrounded: false` and its `tool_use_id`). Every update of the task carries it until
/// the task is moved to the background ([`DETACHED_KEY`]), so the latest update says it.
pub const FOREGROUND_CALL_KEY: &str = "foreground_call";

/// `ext.twr` key (`true`) of a runtime's `task.updated`: the task was started in the foreground
/// of a tool call and moved to the background while it ran (Claude Code: its Bash timeout ran
/// out, or the user put it there), so the call returned and the task runs on unwaited. Every
/// later update of the task carries it.
pub const DETACHED_KEY: &str = "detached";

/// `ext.twr` key of a tool call: the task (its id) the call blocks on until it ends (a
/// string). Claude Code's `TaskOutput` call does unless it says `block: false`: a task moved to
/// the background ([`DETACHED_KEY`]) is waited for again while such a call is open.
pub const WAITS_FOR_KEY: &str = "waits_for";

/// Whether task update `p` says its task was moved to the background ([`DETACHED_KEY`]).
pub fn is_detached(p: &TaskUpdated) -> bool {
    p.ext
        .as_ref()
        .and_then(|e| e.get("twr"))
        .and_then(|t| t.get(DETACHED_KEY))
        .and_then(Value::as_bool)
        == Some(true)
}

/// Whether task update `p`'s `ext` says no more than where its task runs
/// ([`FOREGROUND_CALL_KEY`], [`DETACHED_KEY`]), and that the same as `foreground_call` and
/// `detached` (what its thread's view holds of it): an update the hub may leave unrecorded
/// as one without `ext` (`hub::coalesce`).
pub fn task_ext_unchanged(p: &TaskUpdated, foreground_call: Option<&str>, detached: bool) -> bool {
    // (No `ext` says it runs in neither place: news when the view holds it in one.)
    let Some(ext) = &p.ext else {
        return foreground_call.is_none() && !detached;
    };
    let Some(twr) = ext.get("twr").and_then(Value::as_object) else {
        return false;
    };
    ext.len() == 1
        && !twr.is_empty()
        && twr
            .keys()
            .all(|k| k == FOREGROUND_CALL_KEY || k == DETACHED_KEY)
        && twr_str(p.ext.as_ref(), FOREGROUND_CALL_KEY).filter(|c| !c.is_empty()) == foreground_call
        && is_detached(p) == detached
}

/// `ext.twr.<key>` of `ext`, when it is a string.
pub fn twr_str<'a>(ext: Option<&'a JsonMap>, key: &str) -> Option<&'a str> {
    ext?.get("twr")?.get(key)?.as_str()
}

/// `ext.twr` key (`true`) on an adapter's `attention.raised` for a request of the runtime's
/// session rather than of its turn (a Codex child agent's): the hub records it outside any
/// turn, so the end of the turn that was open does not close it.
pub const SESSION_SCOPE_KEY: &str = "session";

/// Sets `ext.twr.<key>` to `value` in `ext`, keeping what else `ext.twr` holds.
pub fn set_twr_ext(ext: &mut Option<JsonMap>, key: &str, value: Value) {
    let twr = ext
        .get_or_insert_with(JsonMap::new)
        .entry("twr")
        .or_insert_with(|| Value::Object(Map::new()));
    if !twr.is_object() {
        *twr = Value::Object(Map::new());
    }
    if let Value::Object(t) = twr {
        t.insert(key.to_string(), value);
    }
}

/// Whether `thread.stopped` `p` closed a runtime the hub restarts in new settings
/// ([`MODE_RESTART_REASON`], [`MODEL_RESTART_REASON`], [`RUNTIME_RESTART_REASON`],
/// [`ACCOUNT_RESTART_REASON`], [`TRIM_RESTART_REASON`] or [`BOX_UPGRADE_REASON`]).
pub fn is_settings_restart(p: &SessionPayload) -> bool {
    matches!(
        p.ext
            .as_ref()
            .and_then(|e| e.get("twr"))
            .and_then(|t| t.get("reason"))
            .and_then(Value::as_str),
        Some(
            MODE_RESTART_REASON
                | MODEL_RESTART_REASON
                | RUNTIME_RESTART_REASON
                | ACCOUNT_RESTART_REASON
                | TRIM_RESTART_REASON
                | BOX_UPGRADE_REASON
                | BOX_CAPACITY_REASON
        )
    )
}

/// `thread.deleted`: the user confirmed deleting the thread (a delete card, `thread.delete`).
/// Its runtime was stopped, and its hub-managed worktree (uncommitted changes and all, with its
/// administrative record) and its `twr/<name>` branch moved to the trash of its box
/// ([`ThreadDeleted::trash`]; purged after `[trash] keep_days`, `twr trash restore` puts it
/// back) before this was recorded; from here on the thread is gone from every listing
/// ([`crate::reduce::Registry`] drops it, and every later event of it until a
/// `thread.restored`) and its name is free again. Its earlier events stay in the log.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadDeleted {
    /// The thread's name.
    pub name: String,
    /// The worktree that was moved to the trash, if the hub managed one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    /// The worktree's directory, when part of it is still there: it could not all be moved
    /// (copied to the trash on another file system, then files it may not delete stayed). It
    /// is no worktree any more and twr never deletes it blindly: the user looks at what is
    /// left and removes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_left: Option<String>,
    /// Build output the deletion could not delete, nor put back where it was (its place was
    /// taken meanwhile): kept in the trash item apart, and put back where it was by a restore
    /// ([`crate::git::TrashManifest::build_output_aside`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub build_output_aside: Vec<String>,
    /// The trash item that keeps the worktree, its record and the branch (`None`: nothing to
    /// keep, the thread had no worktree of its own).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trash: Option<String>,
    /// That item's directory on the thread's box.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trash_dir: Option<String>,
    /// Bytes on disk that item holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trash_bytes: Option<u64>,
    /// What the delete card said it loses, in short (`3 uncommitted files, 2 unpushed
    /// commits`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub losses: Option<String>,
    /// The branch that was moved to the trash, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Uncommitted files the worktree had when it was removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dirty_files: Option<u64>,
    /// Commits that were only on the branch (on no other branch, tag or remote) when it was
    /// deleted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_only_commits: Option<u64>,
    /// Commits only the worktree's own `HEAD` or `HEAD` reflog reached (made on a detached
    /// `HEAD`: on no branch, tag or remote) when it was removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_only_commits: Option<u64>,
    /// Queued prompts dropped with the thread.
    pub dropped_prompts: u64,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `thread.restored`: the user brought a deleted thread back from the trash (`trash.restore`):
/// its box made its branch and a worktree again from the trash item first, copying (the item
/// stays in the trash, listed as restored, until it is purged). The thread is back in every
/// listing as it was when deleted (parked, with its session), under [`ThreadRestored::name`]
/// and with its worktree at [`ThreadRestored::worktree`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadRestored {
    /// The trash item it came back from (restored once: the hub lists it as restored, and
    /// refuses to restore it again).
    pub item: String,
    /// Its name now.
    pub name: String,
    /// Its name when it was deleted, when that is not [`ThreadRestored::name`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_name: Option<String>,
    /// Its worktree now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    /// Its branch now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Its branch existed before the thread (as `thread.created` said).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub existing_branch: bool,
    /// The names it had before its renames that it keeps
    /// ([`crate::reduce::ThreadView::former_names`]): those no other thread had taken (or was
    /// taking) when it was restored, checked and reserved with its name. The others stay with
    /// the threads that took them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub former_names: Vec<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `thread.attached` / `thread.detached`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientPayload {
    /// Client that attached/detached.
    pub client: String,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `turn.started`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnStarted {
    /// Prompt sent to the runtime.
    pub prompt: String,
    /// Who started the turn.
    pub from: TurnFrom,
    /// Id of the `decision.made` event that routed this turn, if any.
    pub routed_by: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// Token/cost usage of a turn.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// Input tokens.
    pub input: u64,
    /// Output tokens.
    pub output: u64,
    /// Cost in USD, if the runtime reports it.
    pub cost: Option<f64>,
}

impl Usage {
    /// `self` and `other` together: tokens add up; the cost is known only when both are.
    pub fn add(&self, other: &Usage) -> Usage {
        Usage {
            input: self.input + other.input,
            output: self.output + other.output,
            cost: self.cost.zip(other.cost).map(|(a, b)| a + b),
        }
    }
}

/// `turn.ended`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnEnded {
    /// How the turn ended.
    pub result: TurnResult,
    /// Runtime session id.
    pub session_id: Option<String>,
    /// Token/cost usage.
    pub usage: Option<Usage>,
    /// Wall-clock duration.
    pub duration_ms: Option<u64>,
    /// How full the session's context was when the turn ended, when the runtime says
    /// ([`ContextSize`]). Logs from before it have none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<ContextSize>,
    /// When the main agent's latest model call of the turn was made and how long the prompt
    /// cache it used lives ([`PromptCache`]): only a turn whose context is that call's says.
    /// Claude Code only; logs from before it have none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_cache: Option<PromptCache>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// A session's prompt cache as a turn's end saw it (Claude Code only): the runtime caches the
/// prompt of each model call for a while, and the next call within that time reads the
/// context from the cache instead of paying for all of it again. The cache expires
/// `ttl_s` after `called_at` ([`crate::reduce::ThreadView::cache_expires_at`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptCache {
    /// When the main agent's latest model call of the turn was made, as the adapter saw it
    /// (its clock when the call's first frame came).
    pub called_at: DateTime<Utc>,
    /// The prompt cache's lifetime in seconds, as that call reported it, else as an earlier
    /// call of the same process did (Claude Code's `usage.cache_creation`: 3600 for
    /// `ephemeral_1h_input_tokens`, 300 for `ephemeral_5m_input_tokens`). `None`: no call of
    /// the process said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_s: Option<u64>,
}

/// How full a session's context is: the tokens of its last model call (what the next call
/// starts from) and the model's context window, when known. One call's, never a sum over the
/// calls of a turn (that is what the turn spent, [`Usage`]). Claude Code: the main agent's
/// latest call's `usage` input, cache writes and cache reads (output not included), and its
/// model's `modelUsage[].contextWindow`; Codex: `thread/tokenUsage/updated` `last.totalTokens`
/// (input and output) and `modelContextWindow`; Grok Build: the prompt result's
/// `_meta.totalTokens` (the last call's input and output, not `_meta.usage`, the turn's sum) and
/// the model catalog's `totalContextTokens`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextSize {
    /// Tokens in the context.
    pub tokens: u64,
    /// The model's context window in tokens, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
}

impl ContextSize {
    /// The share of the window in use, in whole percent (rounded), when the window is known.
    pub fn percent(&self) -> Option<u64> {
        let w = self.window.filter(|w| *w > 0)?;
        Some((self.tokens.saturating_mul(100) + w / 2) / w)
    }
}

/// `ext.twr` key of a `turn.started` the user asked for with `thread.compact` (`true`): the
/// runtime compacts its context in that turn instead of answering a prompt (its `prompt` is
/// `/compact`, sent as given, with nothing prepended).
pub const COMPACT_TURN_KEY: &str = "compact";

/// Whether turn start `p` is a compaction the user asked for ([`COMPACT_TURN_KEY`]).
pub fn is_compact_turn(p: &TurnStarted) -> bool {
    p.ext
        .as_ref()
        .and_then(|e| e.get("twr"))
        .and_then(|t| t.get(COMPACT_TURN_KEY))
        .and_then(Value::as_bool)
        == Some(true)
}

/// `ext.twr` key of a `turn.started` whose prompt came from the queue (`thread.send`, `say`):
/// the queued message's ref, the `ref` those calls returned (an integer, the hub's queue row
/// id, never reused). It links the message to its turn: `message.withdraw` takes a message
/// back by it, and clients find the turn their message started with it.
pub const MESSAGE_REF_KEY: &str = "ref";

/// `ext.twr.ref` ([`MESSAGE_REF_KEY`]) of turn start `p`.
pub fn message_ref(p: &TurnStarted) -> Option<i64> {
    p.ext.as_ref()?.get("twr")?.get(MESSAGE_REF_KEY)?.as_i64()
}

/// `prompt.withdrawn` (the message's thread, no turn): the user took back a message that was
/// still queued (`message.withdraw`). The hub removed it from the queue in the same
/// transaction, so it never starts a turn.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptWithdrawn {
    /// The message's ref ([`MESSAGE_REF_KEY`]).
    #[serde(rename = "ref")]
    pub msg_ref: i64,
    /// The message as it was queued.
    pub prompt: String,
    /// Extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `turn.withdrawn` (the message's thread, in the turn it started): the user took back the
/// message of this turn while it ran and had not acted yet (`message.withdraw`). The turn has
/// no authority from then on (the orchestrator's relay guard refuses its relays, mode changes
/// and every other change it asks for), the hub asked the runtime to interrupt it, and it ends
/// `interrupted` whatever the runtime reports.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnWithdrawn {
    /// The message's ref ([`MESSAGE_REF_KEY`]).
    #[serde(rename = "ref")]
    pub msg_ref: i64,
    /// The turn (also the event's `turn`).
    pub turn: u64,
    /// Extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `turn.interrupted` (the thread, in the turn it interrupts): the user asked to send the next
/// queued message now (`message.send_now`), so the hub asked the runtime to interrupt the turn
/// that runs. The turn keeps what it did and its authority, as any turn the user interrupts;
/// it ends `interrupted` whatever the runtime reports (no grade, report, review or retry), and
/// the queued message `ref` is the next prompt the thread runs.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnInterrupted {
    /// The queued message sent now ([`MESSAGE_REF_KEY`]).
    #[serde(rename = "ref")]
    pub msg_ref: i64,
    /// The turn (also the event's `turn`).
    pub turn: u64,
    /// Extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// A hub-authored update shown in the orchestrator conversation without a model turn.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversationUpdate {
    /// The user message acknowledged by a direct command, when any.
    pub user_message: Option<String>,
    /// Plain text authored from hub facts.
    pub text: String,
    /// The worker this update concerns, when any.
    pub about_thread: Option<String>,
    /// Originating attention item, report or routing event.
    pub ext: Option<JsonMap>,
    /// Unknown keys.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `agent.text`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentText {
    /// Text (a chunk when `delta`, the full message when `final`).
    pub text: String,
    /// Streaming chunk.
    pub delta: bool,
    /// Complete final message.
    #[serde(rename = "final")]
    pub is_final: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `agent.tool_call`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentToolCall {
    /// Runtime tool-call id.
    pub call_id: String,
    /// Tool name.
    pub tool: String,
    /// Short human-readable summary of the input.
    pub input_summary: String,
    /// Blob pointer to the full input.
    pub input_ref: Option<String>,
    /// Whether the call can change state outside the agent (writes, shell, network).
    pub risky: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `agent.tool_result`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentToolResult {
    /// Runtime tool-call id this result belongs to.
    pub call_id: String,
    /// Whether the tool succeeded.
    pub ok: bool,
    /// Short human-readable summary of the output.
    pub output_summary: String,
    /// Blob pointer to the full output.
    pub output_ref: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `agent.thinking` (only emitted when the thread enables thinking)
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentThinking {
    /// Thinking text.
    pub text: String,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `attention.raised`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AttentionRaised {
    /// Unique attention id. An adapter emits its own id; the hub records it as
    /// `<thread>:<adapter id>` (see [`crate::adapter::hub_attn_id`]).
    pub attn_id: String,
    /// Why it needs attention.
    pub reason: AttentionReason,
    /// One-line summary for the card.
    pub summary: String,
    /// Answer options (e.g. `allow`, `deny`), possibly empty.
    pub options: Vec<String>,
    /// Tool call this is about, for permissions.
    pub call_id: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `attention.annotated` (orchestrator note, updates the card in place)
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AttentionAnnotated {
    /// Attention id being annotated.
    pub attn_id: String,
    /// The note.
    pub note: String,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// An answer to an attention item (also what adapters receive via `respond`).
///
/// Like the payload structs it tolerates missing fields and keeps unknown keys, because it is
/// nested in `attention.resolved` data and [`crate::blob::cap_payload`] may move
/// `answer.message` to a blob (adding `answer.message_ref` and `answer._capped`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Answer {
    /// `allow`, `deny`, or one of the item's options.
    pub decision: String,
    /// Optional free-text message passed to the agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

impl Answer {
    /// An answer with only a decision.
    pub fn new(decision: impl Into<String>) -> Self {
        Answer {
            decision: decision.into(),
            ..Default::default()
        }
    }

    /// Shorthand for `allow`.
    pub fn allow() -> Self {
        Self::new("allow")
    }

    /// Shorthand for `deny`.
    pub fn deny() -> Self {
        Self::new("deny")
    }

    /// Whether the decision is `allow`.
    pub fn is_allow(&self) -> bool {
        self.decision == "allow"
    }
}

/// `attention.resolved`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AttentionResolved {
    /// Attention id being resolved.
    pub attn_id: String,
    /// Who resolved it.
    pub by: ResolvedBy,
    /// The answer given, if any (none for timeouts / stopped threads).
    pub answer: Option<Answer>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `decision.made`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DecisionMade {
    /// Decision site.
    pub site: DecisionSite,
    /// Provider that decided.
    pub provider: DecisionProvider,
    /// Options considered.
    pub options: Vec<String>,
    /// Option chosen.
    pub chosen: String,
    /// Confidence in [0, 1].
    pub confidence: f64,
    /// Time the provider took.
    pub latency_ms: u64,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `report.ready`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportReady {
    /// 2-3 sentence summary.
    pub summary: String,
    /// Grade of the turn.
    pub grade: Grade,
    /// Turn number the report covers.
    pub turn: Option<u64>,
    /// Runtime session id.
    pub session_id: Option<String>,
    /// Who wrote it (`orchestrator` or `hub`).
    pub written_by: String,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `git.snapshot`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GitSnapshot {
    /// Current branch (None when detached).
    pub branch: Option<String>,
    /// Number of dirty (modified, staged or untracked) files.
    pub dirty_files: u64,
    /// Commits ahead of upstream.
    pub ahead: u64,
    /// Commits behind upstream.
    pub behind: u64,
    /// Merge readiness: the branch it is compared with (`[projects.<name>] base`, else what
    /// the worktree was made from), when there is one and it could be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Commits `HEAD` has that [`GitSnapshot::base`] has not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ahead: Option<u64>,
    /// Commits [`GitSnapshot::base`] has that `HEAD` has not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_behind: Option<u64>,
    /// The files a merge of `HEAD` and [`GitSnapshot::base`] would conflict in (at most
    /// [`CONFLICT_FILES_MAX`]; empty: it merges cleanly); `None`: not known (a git without `--attr-source`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflicts: Option<Vec<String>>,
    /// How many files conflict, when more than [`GitSnapshot::conflicts`] names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict_count: Option<u64>,
    /// Whether a merge of `HEAD` and [`GitSnapshot::base`] would conflict, even where git names
    /// no file (some directory renames); `None`: not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflicted: Option<bool>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// Most conflicting files a [`GitSnapshot`] names.
pub const CONFLICT_FILES_MAX: usize = 20;

/// `runner.connected` / `runner.disconnected`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerPayload {
    /// Box name.
    #[serde(rename = "box")]
    pub box_name: String,
    /// Runner version.
    pub version: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `project.read`: one call of the orchestrator's project tools (`project.files`,
/// `project.read`, `project.search`), served or refused, appended by the hub on the
/// orchestrator's thread so the user sees every read.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectRead {
    /// `files`, `read` or `search`.
    pub tool: String,
    /// The project as asked.
    pub project: String,
    /// The path read or listed (the top: empty).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// What `search` looked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// The worker thread whose branch was read; `None`: the repository's `HEAD`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_of: Option<String>,
    /// The commit read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Bytes of repository content returned.
    pub bytes: u64,
    /// Why the call was refused; `None`: served.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    /// Extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

impl ProjectRead {
    /// One line saying what was read, as the TUI and transcripts show it: `read
    /// api:README.md at 1a2b3c4d5e6f (4.2 KB)`, `searched api for "x" ...`, `listed api:src
    /// ...`, or what was refused and why.
    pub fn line(&self) -> String {
        let at = |p: &str| {
            if p.is_empty() {
                format!("{}'s top", self.project)
            } else {
                format!("{}:{p}", self.project)
            }
        };
        let path = self.path.as_deref().unwrap_or("");
        let what = match self.tool.as_str() {
            "files" => format!("list {}", at(path)),
            "search" => {
                let mut s = format!(
                    "search {} for {:?}",
                    self.project,
                    self.query.as_deref().unwrap_or("")
                );
                if !path.is_empty() {
                    s.push_str(&format!(" under {path}"));
                }
                s
            }
            _ => format!("read {}", at(path)),
        };
        let mut s = match &self.refused {
            Some(why) => format!("refused to {what}: {why}"),
            None => {
                let done = match self.tool.as_str() {
                    "files" => what.replacen("list", "listed", 1),
                    "search" => what.replacen("search", "searched", 1),
                    _ => what,
                };
                format!("{done} ({})", crate::git::human_bytes(self.bytes))
            }
        };
        if let Some(t) = &self.branch_of {
            s.push_str(&format!(", on {t}'s branch"));
        }
        if let (Some(c), None) = (&self.commit, &self.refused) {
            s.push_str(&format!(", at {}", c.chars().take(12).collect::<String>()));
        }
        s
    }
}

/// `memory.changed`: a note of the orchestrator's memory saved or forgotten (`hub::memory`),
/// appended by the hub on the orchestrator's thread so the user sees every change. It names
/// the note, never its text: a forgotten note's text is gone from the hub.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryChanged {
    /// `saved` (new), `updated` or `forgotten`.
    pub op: String,
    /// The note's name.
    pub name: String,
    /// The note's version after the change (`None` once forgotten).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// Who changed it: `orchestrator` or `user`.
    pub by: String,
    /// For the orchestrator, the kind of turn it was in: `user` (a turn the user's message
    /// started), `notice`, `handoff`, `runtime` (one its runtime started), `none` (between
    /// turns).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// Extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

impl MemoryChanged {
    /// One line saying what changed, as the TUI and transcripts show it: `saved memory
    /// user-prefers-short-replies`, `forgot memory x (by you)`.
    pub fn line(&self) -> String {
        let verb = match self.op.as_str() {
            "updated" => "updated memory",
            "forgotten" => "forgot memory",
            _ => "saved memory",
        };
        let mut s = format!("{verb} {}", self.name);
        if self.by == "user" {
            s.push_str(" (by you)");
        } else if let Some(o) = self.origin.as_deref().filter(|o| *o != "user") {
            s.push_str(&format!(" (in a {} turn)", o));
        }
        s
    }
}

/// `config.changed`: a key of twr's `config.toml` set through the hub (`config.set`, the
/// orchestrator's `set_config` tool, or a confirm card holding that change), appended by the hub
/// on the orchestrator's thread so the user sees every change.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigChanged {
    /// The key, as `config.set` writes it: `tui.suggest`, `projects."my.api".codex_auto`.
    pub key: String,
    /// The new value (a JSON scalar).
    pub value: Value,
    /// What the file had (`None`: unset).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
    /// Who changed it: `orchestrator` or `user` (directly, or by confirming a card).
    pub by: String,
    /// When the change takes effect, in words: `now`, `the next time a TUI starts`, ...
    pub effect: String,
    /// Extras (`ext.twr.proposal`: the confirm card that applied it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

impl ConfigChanged {
    /// One line saying what changed, as the TUI and transcripts show it: `set tui.suggest =
    /// false (was true); takes effect the next time a TUI starts`, `... (by you)`.
    pub fn line(&self) -> String {
        let text = |v: &Value| match v {
            Value::String(s) => format!("{s:?}"),
            other => other.to_string(),
        };
        let was = self.before.as_ref().map_or("unset".to_string(), text);
        let by = if self.by == "user" { " (by you)" } else { "" };
        let effect = if self.effect == "now" {
            "takes effect now".to_string()
        } else {
            format!("takes effect {}", self.effect)
        };
        format!(
            "set {} = {} (was {was}){by}; {effect}",
            self.key,
            text(&self.value)
        )
    }
}

/// The orchestrator's memory tools (twr's MCP server), by their own names.
pub const MEMORY_TOOLS: &[&str] = &["memory_list", "memory_read", "memory_save", "memory_forget"];

/// Whether `name` names one of twr's memory tools as a runtime calls it: `mcp__twr__<tool>`
/// (Claude Code, Codex), `twr__<tool>` (Grok Build's MCP call, `ext.<dialect>.mcp_tool`),
/// `twr/<tool>`, `twr.<tool>`, `twr:<tool>` or the bare name (an ACP agent's title); only its
/// first word counts (a title may go on with the input).
pub fn is_memory_tool(name: &str) -> bool {
    let first = name.split_whitespace().next().unwrap_or("");
    let bare = ["mcp__twr__", "twr__", "twr/", "twr.", "twr:"]
        .iter()
        .find_map(|p| first.strip_prefix(p))
        .unwrap_or(first);
    MEMORY_TOOLS.contains(&bare)
}

/// Whether `p` calls one of twr's memory tools: its tool, or what an ACP agent's call names
/// in `ext.<dialect>`: the MCP tool it runs (`mcp_tool`), its tool or its title.
pub fn memory_tool_call(p: &AgentToolCall) -> bool {
    is_memory_tool(&p.tool)
        || p.ext.as_ref().is_some_and(|ext| {
            ext.values()
                .flat_map(|v| ["mcp_tool", "tool", "title"].map(|k| v.get(k)))
                .flatten()
                .filter_map(Value::as_str)
                .any(is_memory_tool)
        })
}

/// `ext.twr` key the hub sets (`true`) on the orchestrator's memory tool calls and their
/// results, whose arguments and output it does not record (`hub::memory`): such a call is no
/// action on the user's message (it can still be taken back).
pub const MEMORY_CALL_KEY: &str = "memory_call";

/// Whether `ext` marks a memory tool call or result ([`MEMORY_CALL_KEY`]).
pub fn is_memory_call(ext: &Option<JsonMap>) -> bool {
    ext.as_ref()
        .and_then(|e| e.get("twr"))
        .and_then(|t| t.get(MEMORY_CALL_KEY))
        .and_then(Value::as_bool)
        == Some(true)
}

/// `context.updated`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextUpdated {
    /// Hash of the new standing context.
    pub hash: String,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `context.compacting` (adapter, in the turn it happens in, or none): the runtime began
/// compacting its context (Claude Code's `system/status` `compacting`, Codex's
/// `contextCompaction` item starting, Grok Build's `auto_compact_started`). It can take minutes
/// with nothing else said: until its `context.compacted` the hub holds the thread's stall and
/// hung-turn checks (`twr-hub` `hub::stall`, for at most [`COMPACTING_HOLD_SECS`]), and its
/// activity line says so. On the control stream.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextCompacting {
    /// `auto` or `manual` (the user's `thread.compact`), when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// The longest a compaction holds its thread's stall and hung-turn checks
/// ([`ContextCompacting`]): past it, the thread's silence counts again as any other.
pub const COMPACTING_HOLD_SECS: u64 = 30 * 60;

/// `context.compacted` (adapter, like [`ContextCompacting`]): the runtime compacted its
/// context, from `pre_tokens` to `post_tokens`, or failed to (`error`). On the control stream,
/// so cards and the orchestrator's conversation show it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextCompacted {
    /// `auto` (the runtime's own threshold), `manual` (asked for: the user's `/compact`), or
    /// what else the runtime says.
    pub trigger: String,
    /// Tokens in the context before, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_tokens: Option<u64>,
    /// Tokens in the context after (an estimate for Codex), when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_tokens: Option<u64>,
    /// How long it took, when the runtime says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Why it failed (the context is as it was); `None`: it was compacted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

impl ContextCompacted {
    /// One line for transcripts: `context compacted (auto) · 34.9k tokens → 12.7k`, or
    /// `context compaction failed (auto): too_few_groups`.
    pub fn line(&self) -> String {
        let trigger = match self.trigger.trim() {
            "" => String::new(),
            t => format!(" ({t})"),
        };
        if let Some(e) = &self.error {
            return format!("context compaction failed{trigger}: {e}");
        }
        let tok = |n: u64| crate::usage::tokens_text_fine(n);
        let sizes = match (self.pre_tokens, self.post_tokens) {
            (Some(a), Some(b)) => format!(" · {} tokens → {}", tok(a), tok(b)),
            (Some(a), None) => format!(" · from {} tokens", tok(a)),
            (None, Some(b)) => format!(" · now {} tokens", tok(b)),
            (None, None) => String::new(),
        };
        format!("context compacted{trigger}{sizes}")
    }
}

/// `runtime.limits`: a runtime's report of its plan's usage windows (Claude's
/// `rate_limit_event` and `get_usage`, Codex's `account/rateLimits/*`, Grok Build's
/// `_x.ai/billing`), sent by its adapter. The hub folds it into `account.usage` and does not
/// record it ([`crate::usage`]).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RuntimeLimits {
    /// The windows the report covers (a passive report may cover only some).
    pub windows: Vec<crate::usage::UsageWindow>,
    /// `event` (the runtime's own report) or `read` (twr asked).
    pub source: String,
    /// The plan, when the runtime says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `account.usage` (hub thread): the latest known usage windows of one account of a runtime
/// ([`crate::usage`]), recorded when they change or are [`crate::usage::REFRESH_AFTER`] old.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountUsage {
    /// Runtime name.
    pub runtime: String,
    /// Account name; absent for the runtime's own login.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Every window known now, shortest first.
    pub windows: Vec<crate::usage::UsageWindow>,
    /// How the latest report came: `event` or `read`.
    pub source: String,
    /// The plan, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// The thread whose runtime reported it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// When the runtime reported it (a runner's capture time; the event's `ts` keeps the log
    /// in order and may be later). Absent: the event's `ts`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<DateTime<Utc>>,
    /// The named account's directory the reporting session ran in (links followed): the
    /// windows are that directory's login's. Absent for the native account, for a record that
    /// clears the entry (no windows: the account's directory changed), and in records older
    /// than this field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `account.added` (hub thread): twr recorded an account of a runtime (`twr account add`), or
/// a name for the runtime's native account (`native`). Config declarations are never recorded;
/// an account in both is the config's ([`crate::account::AccountsView`]). A later one of the
/// same name replaces it, and one after its `account.removed` adds it again.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountAdded {
    /// Runtime name.
    pub runtime: String,
    /// Account name ([`crate::account::check_name`]).
    pub account: String,
    /// Its config directory; absent for the native account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// What it shares with the native account.
    pub share: crate::account::Share,
    /// This names the native account (no directory of its own).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub native: bool,
    /// Who added it.
    pub by: ChangedBy,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `account.removed` (hub thread): twr's record of an account is gone (`twr account
/// remove`); with `native`, the native account itself is removed (threads on it cannot start
/// until they move, or an `account.added` with `native` brings it back), whatever it is named
/// when this is replayed: it removed the native login, not a name. A config account stays,
/// from config alone (config's native declaration too).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountRemoved {
    /// Runtime name.
    pub runtime: String,
    /// Account name.
    pub account: String,
    /// The account is the native one (under the name it had); for `record_only`, the record
    /// removed is the native account's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub native: bool,
    /// Only twr's record went: config.toml declared the account when it was removed (as the
    /// native account or a named one, whatever kind the record is), so the account itself
    /// stayed. Folded the same whatever config says later: a native record removed so never
    /// removes the native account ([`crate::account::AccountsView`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub record_only: bool,
    /// Who removed it.
    pub by: ChangedBy,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `account.status` (hub thread): a status check of an account (the native one under its
/// name then) found `login`, recorded when it differs from the last one, or when it follows a
/// login twr ran (`after_login`). No email, organization or plan is kept.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountStatus {
    /// Runtime name.
    pub runtime: String,
    /// Account name.
    pub account: String,
    /// It is the native account's (under its name then). Without it, the name says: the
    /// native account's when the native account has that name then and no live named account
    /// has it too ([`crate::account::AccountsView`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub native: bool,
    /// What the check found.
    pub login: crate::account::Login,
    /// How it is signed in, when the runtime says (`claude.ai`, `api-key`, ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// Why, when the state is not plain (a check that failed, say).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The check ran after a login twr ran ended successfully (`twr account login`, `twr
    /// account add`), whatever it found (also `unknown`): recorded even when the state is
    /// unchanged, it raises the account's login generation
    /// ([`crate::account::AccountsView::login_generation`]). Written only when true.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub after_login: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `worktree.disk` (hub, on the thread): what its worktree takes on disk, as its box last
/// measured it ([`crate::git::WorktreeDisk`]). Recorded when it changed noticeably.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WorktreeDiskMeasured {
    /// Bytes in all.
    pub bytes: u64,
    /// Of those, bytes in build output (by name: `[threads] park_disposable`).
    pub build_bytes: u64,
    /// The walk stopped early: the sizes are lower bounds.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `worktree.trimmed` (on the thread, by whoever asked: `twr trim`, a disk card's Trim): its
/// worktree's build output was deleted ([`crate::git::TrimOutcome`]).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WorktreeTrimmed {
    /// The entries deleted (`target/`).
    pub deleted: Vec<String>,
    /// Bytes they took.
    pub freed: u64,
    /// What did not go as it should.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `thread.landed` (on the thread, by whoever confirmed the land card): its branch was merged
/// into its base in its repository (`thread.land`, [`crate::land`]). Nothing was pushed, and
/// the thread's own branch and worktree did not change.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadLanded {
    /// The thread's branch (`twr/api`).
    pub branch: String,
    /// The local branch it landed on (`main`).
    pub base: String,
    /// The base's new commit: the branch's own when the base was fast-forwarded, else the
    /// merge commit.
    pub commit: String,
    /// The base's commit before.
    pub previous: String,
    /// The commits the base gained from the branch (the merge commit itself not counted).
    pub commit_count: u64,
    /// Files it changed on the base.
    pub files: u64,
    /// Who confirmed it: always `user`.
    pub by: String,
    /// The land card.
    pub attn_id: String,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `trash.purged` (on the hub's own thread, source `hub`): trash item `item` of deleted thread
/// `thread` is gone from its box. The hub purged it (`[trash] keep_days`, `trash.empty`), or
/// found it gone when its box listed the trash after its purge time (`gone`: a purge before
/// purges were recorded, or the item removed by hand). A thread whose item of its latest
/// deletion is purged can no longer be restored: the hub archives its agent events
/// (`hub::prune`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrashPurged {
    /// The trash item.
    pub item: String,
    /// The deleted thread it kept.
    pub thread: String,
    /// The item was found gone rather than purged by the hub.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

// ---------------------------------------------------------------------------------------------
// Loops (`crate::loops`, docs/design/loops.md)
// ---------------------------------------------------------------------------------------------

/// `ext.twr` key of a loop's setup card: an `attention.raised` (reason `review`, source
/// `hub`) on the loop's thread, with the options [`LOOP_SETUP_START`], then
/// [`LOOP_SETUP_RUN_WITHOUT`] when the card holds a task ([`LoopSetup::task`]), then
/// [`LOOP_SETUP_CANCEL`]. Its value is a [`LoopSetup`]. Only the user answers it: not the
/// orchestrator, and not a thread's agent even where `attention.respond` is one of its methods.
pub const LOOP_SETUP_KEY: &str = "loop_setup";

/// A setup card's option that starts the loop on the settings it shows and saves them.
pub const LOOP_SETUP_START: &str = "start and save these settings";

/// A setup card's option, on a card that holds a task ([`LoopSetup::task`]): send the task to
/// the thread as an ordinary prompt of the user's, saving nothing and starting no loop.
pub const LOOP_SETUP_RUN_WITHOUT: &str = "run without a loop";

/// A setup card's option that starts nothing and saves nothing (a task it held is dropped).
pub const LOOP_SETUP_CANCEL: &str = "cancel";

/// [`ROUTINE_KEY`]: a loop's round or phase change, mirrored into the orchestrator's
/// conversation as a routine update (folded into the thread's row, no orchestrator turn). A
/// failed round or a stuck loop is not routine.
pub const ROUTINE_LOOP: &str = "loop";

/// Whether an `attention.raised` with `ext` is a loop's setup card ([`LOOP_SETUP_KEY`]).
pub fn is_loop_setup_card(ext: &Option<JsonMap>) -> bool {
    ext.as_ref()
        .and_then(|e| e.get("twr"))
        .and_then(|t| t.get(LOOP_SETUP_KEY))
        .is_some_and(|v| !v.is_null())
}

/// `ext.twr` key of a stuck loop's item: an `attention.raised` (reason `error`, source `hub`,
/// options [`LOOP_STUCK_RESUME`] and [`LOOP_STUCK_STOP`]) on the loop's thread, raised when a
/// step failed twice (a review run, a refused block) or a loop turn failed. Its value is
/// `{loop, why}`. Only the user answers it (not the orchestrator, not a thread's agent):
/// `resume` asks for the step again, `stop` ends the loop, and a dismissal closes it and leaves
/// the loop paused. The hub closes it when the loop resumes, stops or ends.
pub const LOOP_STUCK_KEY: &str = "loop_stuck";

/// A stuck item's option that resumes the loop ([`LOOP_STUCK_KEY`]).
pub const LOOP_STUCK_RESUME: &str = "resume";

/// A stuck item's option that stops the loop ([`LOOP_STUCK_KEY`]).
pub const LOOP_STUCK_STOP: &str = "stop";

/// Whether an `attention.raised` with `ext` is a stuck loop's item ([`LOOP_STUCK_KEY`]).
pub fn is_loop_stuck_item(ext: &Option<JsonMap>) -> bool {
    ext.as_ref()
        .and_then(|e| e.get("twr"))
        .and_then(|t| t.get(LOOP_STUCK_KEY))
        .is_some_and(|v| !v.is_null())
}

/// How every prompt a loop sends its thread starts: `[twr loop <loop id> <step>]`, the step
/// being `scope`, `triage <round>`, `sweep` or `report` (a correction prompt names the step it
/// corrects and ends `correction`). The hub knows a loop's turn by it.
pub const LOOP_PROMPT_START: &str = "[twr loop ";

/// `turn.started` `ext.twr` key of a turn a loop's prompt started: `{id, kind, step}`, with
/// `once: true` for a single pass and `correction: true` for a step's correction prompt.
/// `step` is the prompt's marker line's (`scope`, `triage m3`, `sweep`, `report`).
pub const LOOP_TURN_KEY: &str = "loop";

/// `report.ready` `ext.twr` key of a turn a loop took as its step's answer (`twr-hub`
/// `hub::loops`): `{id, step}`, and on the loop's last report (`step: "report"`) also
/// `outcome`, `report_path` and `open_risks` ([`LoopEnded::open_risks`]). A report of a step other than `report` tells of the loop going
/// on: no watch fires on it and the orchestrator gets no notice of it; the loop's last report
/// is the thread's report of the loop.
pub const LOOP_REPORT_KEY: &str = "loop";

/// Why a setup card is raised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupWhy {
    /// No settings are saved yet: the first loop.
    #[default]
    FirstRun,
    /// The request asked for it (`--setup`, `setup: true`).
    Asked,
    /// A saved setting no longer holds (a runtime not installed or logged in, a model no
    /// longer reported, a profile removed).
    NoLongerHolds,
    /// The thread runs on another runtime than the saved implementer.
    OtherRuntime,
    /// The request carries settings the user didn't type (the orchestrator's) that differ from
    /// the saved ones.
    Overrides,
}

/// The value of a setup card's `ext.twr.loop_setup` ([`LOOP_SETUP_KEY`]): what the card shows.
/// `change…` is not an option of the item: a client edits a draft and sends
/// `loop.setup.update`, and the hub raises the card again with the new values and a new
/// revision, so an answer applies to the settings it was given on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopSetup {
    /// The kind of loop it starts.
    pub kind: crate::loops::LoopKind,
    /// No settings were saved before.
    pub first_run: bool,
    /// Why the card is raised.
    pub why: SetupWhy,
    /// The settings it shows (and saves on `start and save these settings`), replacements
    /// applied ([`crate::loops::settings::propose`]).
    pub settings: crate::loops::settings::LoopSettings,
    /// Their profile, resolved, for the card's profile row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<crate::loops::config::Profile>,
    /// Where the answer saves them.
    pub save_for: crate::loops::settings::SaveFor,
    /// The thread's project, which `save_for: project` saves for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// A review loop's scope.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<crate::loops::settings::Scope>,
    /// What the scope covers, in words (`7 commits, 23 files`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_summary: Option<String>,
    /// A review loop's repositories and the bases its diffs start from, as the hub found them
    /// when it raised this revision: what `loop.started` records when the card is answered.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bases: Vec<LoopBase>,
    /// Per repository slug, the digest of the changes already there when this revision was
    /// raised ([`LoopStarted::baseline_digests`]).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub baseline_digests: BTreeMap<String, String>,
    /// An implementation loop's task, held until the card is answered: the card shows it and
    /// has the option [`LOOP_SETUP_RUN_WITHOUT`]. `None`: the task is what the conversation
    /// already settled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The request's overrides, as typed.
    #[serde(skip_serializing_if = "crate::loops::settings::Overrides::is_empty")]
    pub overrides: crate::loops::settings::Overrides,
    /// Who asked for the loop.
    pub requested_by: crate::loops::ControlBy,
    /// The loop it starts is a single pass ([`LoopStarted::once`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    /// The card's warnings (replacements, same family).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// What still has to change before the loop can start.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// A new thread's first prompt, held until the card is answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_prompt: Option<String>,
    /// The implementer's runtime runs no subagents of its own, so the workers setting does not
    /// apply to this loop (`loops::settings::workers_apply`): the card leaves out its Workers
    /// row. (False on a card raised before the hub said so: the row is shown.)
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_workers: bool,
}

/// `loop.settings_saved` (control stream, on [`HUB_THREAD`], source `hub`): the user saved loop
/// settings, for every project (`project` none) or for one.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopSettingsSaved {
    /// Its id: what a `loop.started` on these settings names as `settings_id`.
    pub id: String,
    /// The project they are for; `None`: the workspace's.
    pub project: Option<String>,
    /// The settings.
    pub settings: crate::loops::settings::LoopSettings,
    /// Who saved them (only ever the user).
    pub by: crate::loops::settings::SavedBy,
    /// From a setup card or the editor.
    pub from: crate::loops::settings::SavedFrom,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.settings_reset` (control stream, on [`HUB_THREAD`], source `hub`): the user forgot the
/// saved settings of `project`, or, without one, every saved set.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopSettingsReset {
    /// The project; `None`: all of them.
    pub project: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// A repository a loop reviews: its slug in the loop folder, its path and the base its diffs
/// start from.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopBase {
    /// Unique within the loop (`diff-<slug>-<round>.patch`).
    pub slug: String,
    /// The repository (the thread's worktree).
    pub repo: String,
    /// The commit its diffs start from.
    pub base: String,
}

/// `loop.started` (on the loop's thread, source `hub`): a loop began, on settings by value.
/// Written only from an answered setup card or from saved settings that still held. It is
/// what the state machine starts from ([`crate::loops::LoopState::start`]).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopStarted {
    /// The loop's id (its folder is `<data>/loops/<id>/`).
    pub id: String,
    /// Review or implementation.
    pub kind: crate::loops::LoopKind,
    /// The profile, resolved.
    pub profile: crate::loops::config::Profile,
    /// `[loops] max_rounds_per_tier` when it started.
    pub max_rounds_per_tier: u32,
    /// The settings, models by value (overrides applied).
    pub settings: crate::loops::settings::LoopSettings,
    /// Whether they came from an answered setup card or from saved settings.
    pub settings_from: crate::loops::settings::SettingsSource,
    /// The card's attention id, or the `loop.settings_saved` id.
    pub settings_id: String,
    /// Whose saved settings (`api's settings`); `None` with a setup card.
    pub settings_of: Option<crate::loops::settings::SettingsOf>,
    /// The request's overrides, as typed.
    #[serde(skip_serializing_if = "crate::loops::settings::Overrides::is_empty")]
    pub overrides: crate::loops::settings::Overrides,
    /// A review loop's scope.
    pub scope: Option<crate::loops::settings::Scope>,
    /// The repositories and their bases.
    pub bases: Vec<LoopBase>,
    /// Per repository slug, the digest of the changes already there when the loop started
    /// (out of scope of an implementation loop).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub baseline_digests: BTreeMap<String, String>,
    /// An implementation loop's task, as the request gave it; `None`: what the conversation
    /// already settled.
    pub task: Option<String>,
    /// A review loop under the commit setting `match` commits its fixes: the hub found the
    /// thread had been committing its work when the loop started
    /// ([`crate::loops::config::ReviewCommit::commits_fixes`]). Recorded so a fold decides as
    /// the start did. (Absent in milestone 1's logs: no commit.)
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub commit_fixes: bool,
    /// Who asked for the loop: the user (left out) or the orchestrator (milestone 3). The
    /// settings are the user's either way: saved by the user, or chosen on the setup card.
    #[serde(skip_serializing_if = "crate::loops::ControlBy::is_user")]
    pub requested_by: crate::loops::ControlBy,
    /// A single pass of a review loop: one review run at the profile's strongest ladder tier,
    /// one triage turn if it found anything, then the report (no second round, no sweep, no
    /// verification). Absent in older logs: a full loop.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    /// The loop folder.
    pub folder: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.phase` (on the loop's thread, source `hub`): the loop is now in `phase`. It also
/// records what the thread's reply to a phase's turn brought: `goal` (the scope turn's GOAL
/// paragraph, on the phase after it), `sweep` (the sweep's results per rule, on the phase after
/// it) or `problems` (a reply the hub refused, on the phase the loop stays in: a correction
/// prompt follows, or, the second time, the loop is stuck).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopPhaseChanged {
    /// The loop.
    pub id: String,
    /// The phase.
    pub phase: crate::loops::Phase,
    /// The GOAL paragraph.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
    /// The sweep's results.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sweep: Option<Vec<crate::loops::contract::SweepItem>>,
    /// Why the hub refused the reply.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.review_started` (on the loop's thread, source `hub`): a review run of round `round`
/// started (again, with `retry`, after a failed run).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopReviewStarted {
    /// The loop.
    pub id: String,
    /// The round (`m3`, `v1`).
    pub round: String,
    /// Its tier's tag (`m`, `x`; `v` in the verification).
    pub tier: String,
    /// The reviewer's effort.
    pub effort: String,
    /// The diffs it reviews, by path in the loop folder.
    pub diffs: Vec<String>,
    /// The digest of its prompt.
    pub prompt_digest: Option<String>,
    /// The run retries a failed one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub retry: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.findings` (on the loop's thread, source `hub`): the answer of round `round`'s review
/// run, its findings numbered (`m3.1`), or a failed run (`failed`, `reason`): a non-zero exit,
/// a timeout, no answer file, or an answer that does not match the schema.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopFindings {
    /// The loop.
    pub id: String,
    /// The round.
    pub round: String,
    /// The findings; empty: the reviewer found nothing.
    pub findings: Vec<crate::loops::contract::Finding>,
    /// The answer file.
    pub answer_path: Option<String>,
    /// What the run spent.
    pub usage: Option<Usage>,
    /// The run failed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// Why it failed.
    pub reason: Option<String>,
    /// An answer with no findings, and the hub found the worktree's diff, built again when
    /// the answer came, the same as the one the round reviewed: nothing changed while it ran.
    /// (Absent: not checked, or it changed.) What lets the machine skip a verification round
    /// that could only repeat this one (`twr_core::loops::LoopState`, "verify").
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unchanged: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.triage` (on the loop's thread, source `hub`): the thread's triage of round `round`,
/// validated, or (`problems`) the block the hub refused.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopTriage {
    /// The loop.
    pub id: String,
    /// The round.
    pub round: String,
    /// One item per finding.
    pub items: Vec<crate::loops::contract::TriageItem>,
    /// The gates the turn ran.
    pub gates: Option<crate::loops::contract::Gates>,
    /// Why the hub refused the block.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.ledger` (on the loop's thread, source `hub`): entries appended to the loop's ledger.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopLedger {
    /// The loop.
    pub id: String,
    /// The new entries.
    pub entries: Vec<crate::loops::contract::LedgerEntry>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.transition` (on the loop's thread, source `hub`): the ladder ended, after round
/// `round`, for `reason`; with `verify_skipped`, the loop goes straight to its report.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopTransition {
    /// The loop.
    pub id: String,
    /// Why.
    pub reason: crate::loops::TransitionReason,
    /// The ladder's last round.
    pub round: String,
    /// The verification is skipped: its first round could only repeat round `round` (the
    /// last tier's, converged on no findings with nothing changed since, at the
    /// verification's effort, and no sweep to run). The loop ends `clean`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub verify_skipped: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.control` (on the loop's thread, source `hub`): pause, resume, stop or skip to verify.
/// A `pause` by the hub, with `why`, is a step that failed (a loop turn that errored or
/// crashed): the loop is stuck until a resume asks for that step again.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopControl {
    /// The loop.
    pub id: String,
    /// What was done.
    pub action: crate::loops::ControlAction,
    /// Who did it.
    pub by: crate::loops::ControlBy,
    /// Why (a hub's pause).
    pub why: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.plan` (on the loop's thread, source `hub`): an implementation loop's thread wrote its
/// plan (`revision` 1) or the plan check's triage revised it (`revision` 2); the hub wrote it
/// to `path` (`plan.md`; the first is kept as `plan-1.md` when the plan check revises it).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopPlanned {
    /// The loop.
    pub id: String,
    /// 1: the plan turn's; 2: the plan check's revision.
    pub revision: u32,
    /// The plan touches money paths, schemas or migrations, or cross-repo contracts.
    pub contract_risk: bool,
    /// Why, as the plan's `twr-plan` block says.
    pub reason: String,
    /// The file the hub wrote it to.
    pub path: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.implemented` (on the loop's thread, source `hub`): an implementation loop's implement
/// turn ended with its `twr-implement` block. Anything but `done` with gates that passed is
/// refused (a correction prompt follows, or, the second time, the loop is stuck).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopImplemented {
    /// The loop.
    pub id: String,
    /// How far it got.
    pub status: crate::loops::contract::ImplementStatus,
    /// The gates it ran.
    pub gates: crate::loops::contract::Gates,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.commit` (on the loop's thread, source `hub`): the hub's check of the commit a loop's
/// report turn (or its correction) was asked for: what it committed, and, when the check
/// failed, what is wrong (`problems`: a `twr-commit` block missing or invalid, work left
/// uncommitted beyond the baseline, a `HEAD` that did not move). A first failure gets one
/// correction prompt; a second one ends the loop with its outcome all the same, its
/// `loop.ended.commit_problem` saying what is left.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopCommitChecked {
    /// The loop.
    pub id: String,
    /// The commits the hub found, one per repository that passed and whose `HEAD` moved (a
    /// repository with a problem is never listed here).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<crate::loops::contract::Commit>,
    /// Why the check failed; empty: it passed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// What the check noted that is no problem: the thread's `twr-commit` block missing or
    /// invalid (the check follows git, not the block).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.ended` (on the loop's thread, source `hub`): the loop is over.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopEnded {
    /// The loop.
    pub id: String,
    /// How it ended.
    pub outcome: crate::loops::Outcome,
    /// `report.md`, when one was written.
    pub report_path: Option<String>,
    /// What the loop committed (an implementation loop's, a review loop's fixes under
    /// `match`), as the hub's check found it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<crate::loops::contract::Commit>,
    /// A commit was asked for and its check failed twice: what is left (the report and the
    /// end notification say `not committed`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_problem: Option<String>,
    /// The real defects the loop leaves unfixed: findings the thread confirmed and did not fix
    /// (out of scope, pre-existing, deferred) and sites its sweep left, as short titles with
    /// where (`login() accepts unknown users (auth.py:12)`), at most
    /// [`crate::loops::contract::MAX_OPEN_RISKS`]. A finding dismissed as no defect is not one.
    /// (Written empty too: a long list moved to a blob leaves an empty one, which reading it
    /// back needs, [`crate::blob::hydrate`].)
    pub open_risks: Vec<String>,
    /// Why it failed (`failed`).
    pub reason: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.rules` (on the loop's thread, source `hub`): with `sweep = "runs"`, the rules the
/// thread named in its sweep's rules turn (`twr-rules`), validated. Rule `k` (1-based, in this
/// order) is audited by run `s<k>`. Empty: nothing to audit, the sweep ends there. (A refused
/// block is a `loop.phase` with `problems`, as for every other step.)
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopRules {
    /// The loop.
    pub id: String,
    /// The rules, in order.
    pub rules: Vec<crate::loops::contract::AuditRule>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.box` (on the loop's thread, source `hub`): the thread's remote box `box` went away
/// while the loop needs it for a run of the hub's (a review or audit run, a commit's check),
/// and the loop waits for it (`away`); or it is back (`away: false`). Shown as `waiting on
/// box <name>` on the loop line; it changes nothing the loop decides (a run the box's going
/// away ended is a failed run, `loop.findings` / `loop.audit`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopBoxAway {
    /// The loop.
    pub id: String,
    /// The box.
    #[serde(rename = "box")]
    pub box_name: String,
    /// It is away (else: back).
    pub away: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.audit_started` (on the loop's thread, source `hub`): the audit run of rule `rule`
/// (`s<rule>`) started (again, with `retry`, after a failed run).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopAuditStarted {
    /// The loop.
    pub id: String,
    /// The rule, 1-based.
    pub rule: u32,
    /// Its name.
    pub name: String,
    /// The reviewer's effort.
    pub effort: String,
    /// The digest of its prompt.
    pub prompt_digest: Option<String>,
    /// The run retries a failed one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub retry: bool,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

/// `loop.audit` (on the loop's thread, source `hub`): the answer of rule `rule`'s audit run,
/// its findings numbered `s<rule>.<n>`, or a failed run (`failed`, `reason`). A first failure
/// is retried; a second leaves the rule not run (the thread hears so).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopAudit {
    /// The loop.
    pub id: String,
    /// The rule, 1-based.
    pub rule: u32,
    /// Its name.
    pub name: String,
    /// The findings; empty: the run found no place that breaks the rule.
    pub findings: Vec<crate::loops::contract::Finding>,
    /// The answer file.
    pub answer_path: Option<String>,
    /// What the run spent (the thread's, as a review run's).
    pub usage: Option<Usage>,
    /// The run failed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// Why it failed.
    pub reason: Option<String>,
    /// Runtime-specific extras.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<JsonMap>,
    /// Unknown keys, including `<field>_ref` blob pointers.
    #[serde(flatten, default, skip_serializing_if = "JsonMap::is_empty")]
    pub extra: JsonMap,
}

// ---------------------------------------------------------------------------------------------
// EventBody
// ---------------------------------------------------------------------------------------------

macro_rules! event_body {
    ($( $(#[$meta:meta])* $variant:ident($payload:ty) => $kind:literal, )*) => {
        /// `kind` + typed `data` of an event.
        #[derive(Debug, Clone, PartialEq)]
        pub enum EventBody {
            $( $(#[$meta])* $variant($payload), )*
            /// A kind this build does not know; kept verbatim for forward compatibility.
            Unknown {
                /// The kind string.
                kind: String,
                /// The raw `data` value.
                data: Value,
            },
        }

        /// Serializes a body's payload in place (no intermediate `Value`, so field order is
        /// the struct's declaration order).
        struct DataOf<'a>(&'a EventBody);

        impl Serialize for DataOf<'_> {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                match self.0 {
                    $( EventBody::$variant(p) => p.serialize(s), )*
                    EventBody::Unknown { data, .. } => data.serialize(s),
                }
            }
        }

        /// Every kind string this build knows.
        pub const KNOWN_KINDS: &[&str] = &[$($kind),*];

        impl EventBody {
            /// The kind string, e.g. `thread.created`.
            pub fn kind(&self) -> &str {
                match self {
                    $( EventBody::$variant(_) => $kind, )*
                    EventBody::Unknown { kind, .. } => kind,
                }
            }

            /// Serializes the payload as the `data` value.
            pub fn data(&self) -> Result<Value, serde_json::Error> {
                match self {
                    $( EventBody::$variant(p) => serde_json::to_value(p), )*
                    EventBody::Unknown { data, .. } => Ok(data.clone()),
                }
            }

            /// Builds a body from `kind` + `data`. Unknown kinds become [`EventBody::Unknown`];
            /// a known kind with malformed data is an error.
            pub fn from_kind_data(kind: &str, data: Value) -> Result<Self, serde_json::Error> {
                match kind {
                    $( $kind => Ok(EventBody::$variant(from_data(data)?)), )*
                    _ => Ok(EventBody::Unknown { kind: kind.to_string(), data }),
                }
            }

            /// [`EventBody::from_kind_data`] from `data`'s JSON text (`None`: `null`), parsed
            /// straight into the kind's payload, without a [`Value`] in between: what reading
            /// the log and the hub's streams spends most of its time on. JSON that does not
            /// parse that way (a key given twice, which a [`Value`] takes the last of) goes the
            /// way of [`EventBody::from_kind_data`]: what that one accepts, this one builds the
            /// same. It also takes a number out of `f64`'s range in a field the payload ignores,
            /// which a [`Value`] refuses (serde_json never writes one).
            pub fn from_kind_json(kind: &str, data: Option<&str>) -> Result<Self, serde_json::Error> {
                let Some(json) = data else {
                    return Self::from_kind_data(kind, Value::Null);
                };
                let direct = match kind {
                    $( $kind => serde_json::from_str(json).map(EventBody::$variant), )*
                    _ => return Self::from_kind_data(kind, serde_json::from_str(json)?),
                };
                direct.or_else(|_| Self::from_kind_data(kind, serde_json::from_str(json)?))
            }

            /// Whether the payload may hold a field moved to the blob store
            /// ([`crate::blob::has_capped`] of [`EventBody::data`]). `false` is certain:
            /// serialized, it has no `_capped` anywhere (twr's JSON never escapes the
            /// underscore or the letters); `true` asks for the full check.
            pub fn maybe_capped(&self) -> bool {
                serde_json::to_string(&DataOf(self))
                    .map_or(true, |s| s.contains(crate::blob::CAPPED_KEY))
            }
        }
    };
}

fn from_data<T: DeserializeOwned + Default>(data: Value) -> Result<T, serde_json::Error> {
    if data.is_null() {
        Ok(T::default())
    } else {
        serde_json::from_value(data)
    }
}

event_body! {
    /// `thread.created`
    ThreadCreated(ThreadCreated) => "thread.created",
    /// `thread.started`
    ThreadStarted(SessionPayload) => "thread.started",
    /// `thread.parked`
    ThreadParked(SessionPayload) => "thread.parked",
    /// `thread.resumed`
    ThreadResumed(SessionPayload) => "thread.resumed",
    /// `thread.stopped`
    ThreadStopped(SessionPayload) => "thread.stopped",
    /// `thread.crashed`
    ThreadCrashed(ThreadCrashed) => "thread.crashed",
    /// `thread.attached`
    ThreadAttached(ClientPayload) => "thread.attached",
    /// `thread.detached`
    ThreadDetached(ClientPayload) => "thread.detached",
    /// `thread.mode_changed`
    ThreadModeChanged(ThreadModeChanged) => "thread.mode_changed",
    /// `thread.model_changed`
    ThreadModelChanged(ThreadModelChanged) => "thread.model_changed",
    /// `thread.renamed`
    ThreadRenamed(ThreadRenamed) => "thread.renamed",
    /// `thread.deleted`
    ThreadDeleted(ThreadDeleted) => "thread.deleted",
    /// `thread.restored`
    ThreadRestored(ThreadRestored) => "thread.restored",
    /// `turn.started`
    TurnStarted(TurnStarted) => "turn.started",
    /// `turn.ended`
    TurnEnded(TurnEnded) => "turn.ended",
    /// `turn.withdrawn`
    TurnWithdrawn(TurnWithdrawn) => "turn.withdrawn",
    /// `turn.interrupted`
    TurnInterrupted(TurnInterrupted) => "turn.interrupted",
    /// `prompt.withdrawn`
    PromptWithdrawn(PromptWithdrawn) => "prompt.withdrawn",
    /// Session-scoped background task lifecycle and liveness.
    TaskUpdated(TaskUpdated) => "task.updated",
    /// `conversation.update`
    ConversationUpdate(ConversationUpdate) => "conversation.update",
    /// `agent.text`
    AgentText(AgentText) => "agent.text",
    /// `agent.tool_call`
    AgentToolCall(AgentToolCall) => "agent.tool_call",
    /// `agent.tool_result`
    AgentToolResult(AgentToolResult) => "agent.tool_result",
    /// `agent.thinking`
    AgentThinking(AgentThinking) => "agent.thinking",
    /// `attention.raised`
    AttentionRaised(AttentionRaised) => "attention.raised",
    /// `attention.annotated`
    AttentionAnnotated(AttentionAnnotated) => "attention.annotated",
    /// `attention.resolved`
    AttentionResolved(AttentionResolved) => "attention.resolved",
    /// `decision.made`
    DecisionMade(DecisionMade) => "decision.made",
    /// `report.ready`
    ReportReady(ReportReady) => "report.ready",
    /// `git.snapshot`
    GitSnapshot(GitSnapshot) => "git.snapshot",
    /// `runner.connected`
    RunnerConnected(RunnerPayload) => "runner.connected",
    /// `runner.disconnected`
    RunnerDisconnected(RunnerPayload) => "runner.disconnected",
    /// `context.updated`
    ContextUpdated(ContextUpdated) => "context.updated",
    /// `context.compacting`
    ContextCompacting(ContextCompacting) => "context.compacting",
    /// `context.compacted`
    ContextCompacted(ContextCompacted) => "context.compacted",
    /// `runtime.limits`
    RuntimeLimits(RuntimeLimits) => "runtime.limits",
    /// `account.usage`
    AccountUsage(AccountUsage) => "account.usage",
    /// `account.added`
    AccountAdded(AccountAdded) => "account.added",
    /// `account.removed`
    AccountRemoved(AccountRemoved) => "account.removed",
    /// `account.status`
    AccountStatus(AccountStatus) => "account.status",
    /// `project.read`
    ProjectRead(ProjectRead) => "project.read",
    /// `memory.changed`
    MemoryChanged(MemoryChanged) => "memory.changed",
    /// `config.changed`
    ConfigChanged(ConfigChanged) => "config.changed",
    /// `worktree.disk`
    WorktreeDisk(WorktreeDiskMeasured) => "worktree.disk",
    /// `worktree.trimmed`
    WorktreeTrimmed(WorktreeTrimmed) => "worktree.trimmed",
    /// `thread.landed`
    ThreadLanded(ThreadLanded) => "thread.landed",
    /// `trash.purged`
    TrashPurged(TrashPurged) => "trash.purged",
    /// `request.opened`
    RequestOpened(crate::request::RequestOpened) => "request.opened",
    /// `request.linked`
    RequestLinked(crate::request::RequestLinked) => "request.linked",
    /// `request.closed`
    RequestClosed(crate::request::RequestClosed) => "request.closed",
    /// `loop.settings_saved`
    LoopSettingsSaved(Box<LoopSettingsSaved>) => "loop.settings_saved",
    /// `loop.settings_reset`
    LoopSettingsReset(LoopSettingsReset) => "loop.settings_reset",
    /// `loop.started`
    LoopStarted(Box<LoopStarted>) => "loop.started",
    /// `loop.phase`
    LoopPhase(LoopPhaseChanged) => "loop.phase",
    /// `loop.review_started`
    LoopReviewStarted(LoopReviewStarted) => "loop.review_started",
    /// `loop.findings`
    LoopFindings(LoopFindings) => "loop.findings",
    /// `loop.triage`
    LoopTriage(LoopTriage) => "loop.triage",
    /// `loop.ledger`
    LoopLedger(LoopLedger) => "loop.ledger",
    /// `loop.transition`
    LoopTransition(LoopTransition) => "loop.transition",
    /// `loop.control`
    LoopControl(LoopControl) => "loop.control",
    /// `loop.ended`
    LoopEnded(LoopEnded) => "loop.ended",
    /// `loop.plan`
    LoopPlan(LoopPlanned) => "loop.plan",
    /// `loop.implemented`
    LoopImplemented(LoopImplemented) => "loop.implemented",
    /// `loop.commit`
    LoopCommit(LoopCommitChecked) => "loop.commit",
    /// `loop.rules`
    LoopRules(LoopRules) => "loop.rules",
    /// `loop.audit_started`
    LoopAuditStarted(LoopAuditStarted) => "loop.audit_started",
    /// `loop.audit`
    LoopAudit(LoopAudit) => "loop.audit",
    /// `loop.box`
    LoopBox(LoopBoxAway) => "loop.box",
}

impl EventBody {
    /// Whether events of this body's kind belong on the hub control stream.
    pub fn is_control(&self) -> bool {
        is_control_kind(self.kind())
    }

    /// Whether this is a per-thread `agent.*` event (never on the control stream).
    pub fn is_agent(&self) -> bool {
        self.kind().starts_with("agent.")
    }
}

/// Control-stream filter.
///
/// The control stream's set: `thread.*`, `turn.started`, `turn.ended`, `turn.withdrawn` and
/// `prompt.withdrawn` (a message the user took back), `turn.interrupted` (the user sent the next
/// queued message now), `task.updated`, `attention.*`,
/// `report.*`, `decision.*`, and the small hub-relevant kinds `git.snapshot`, `runner.*`,
/// `context.updated`, `context.compacting` and `context.compacted` (a runtime compacting its
/// context: a few per session at most, and cards show it), `conversation.update`, `account.*`
/// (the hub's `account.usage`, `account.added`, `account.removed`, `account.status`),
/// `project.read` (an orchestrator read, shown to the user), `memory.changed` (a note of the
/// orchestrator's memory saved or forgotten, shown too), `config.changed` (a key of the config
/// file set through the hub, shown too), `worktree.*`, `trash.*` (the hub's
/// `trash.purged`), `request.*` (what the user asked for, tracked to its ending:
/// [`crate::request`]) and `loop.*` (a loop's steps and the saved loop settings: clients fold only
/// the control stream). `agent.*` never goes on the control stream.
pub fn is_control_kind(kind: &str) -> bool {
    kind.starts_with("thread.")
        || kind == "turn.started"
        || kind == "turn.ended"
        || kind == "turn.withdrawn"
        || kind == "turn.interrupted"
        || kind == "prompt.withdrawn"
        || kind == "task.updated"
        || kind.starts_with("attention.")
        || kind.starts_with("report.")
        || kind.starts_with("decision.")
        || kind == "git.snapshot"
        || kind.starts_with("runner.")
        || kind == "context.updated"
        || kind == "context.compacting"
        || kind == "context.compacted"
        || kind == "conversation.update"
        || kind.starts_with("account.")
        || kind == "project.read"
        || kind == "memory.changed"
        || kind == "config.changed"
        || kind.starts_with("worktree.")
        || kind.starts_with("trash.")
        || kind.starts_with("request.")
        || kind.starts_with("loop.")
}

impl Serialize for EventBody {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut st = serializer.serialize_struct("EventBody", 2)?;
        st.serialize_field("kind", self.kind())?;
        st.serialize_field("data", &DataOf(self))?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for EventBody {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct KindData {
            kind: String,
            #[serde(default)]
            data: Value,
        }
        let kd = KindData::deserialize(deserializer)?;
        EventBody::from_kind_data(&kd.kind, kd.data).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    /// A crash item says how the runtime ended in words: an exit code as one (0 as the
    /// runtime exiting on its own), a signal only when nothing of twr's explains the end.
    #[test]
    fn crash_words() {
        use super::{crash_summary, exit_words};
        assert_eq!(exit_words(Some(3), ""), Some("exit code 3".into()));
        assert_eq!(exit_words(Some(0), ""), Some("exit code 0".into()));
        assert_eq!(
            exit_words(None, "boom\n"),
            Some("killed by a signal".into())
        );
        assert_eq!(exit_words(None, "x\ntwr runner: gone\n\n"), None);
        assert_eq!(
            crash_summary("api", Some(0), ""),
            "api: its agent exited on its own (exit code 0)"
        );
        assert_eq!(
            crash_summary("api", Some(2), "a\n panic: x \n"),
            "api crashed (exit code 2): panic: x"
        );
        assert_eq!(
            crash_summary("api", None, "twr: the runner of box gpu lost it"),
            "api crashed: twr: the runner of box gpu lost it"
        );
        assert_eq!(
            crash_summary("api", None, ""),
            "api crashed (killed by a signal)"
        );
    }

    #[test]
    fn ids_are_monotonic_within_the_process() {
        let ids: Vec<String> = (0..2000).map(|_| new_id()).collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
        assert!(ids.iter().all(|i| i.len() == 26));
    }

    use super::*;
    use serde_json::json;

    fn ext(runtime: &str) -> Option<JsonMap> {
        let mut m = JsonMap::new();
        m.insert(runtime.into(), json!({"k": 1}));
        Some(m)
    }

    /// One body of every known kind, with non-default values.
    fn all_bodies() -> Vec<EventBody> {
        let session = SessionPayload {
            session_id: Some("s1".into()),
            ext: ext("fake"),
            ..Default::default()
        };
        let runner = RunnerPayload {
            box_name: "gpu".into(),
            version: Some("0.1.0".into()),
            ..Default::default()
        };
        vec![
            EventBody::ThreadCreated(ThreadCreated {
                name: "api".into(),
                project: Some("proj".into()),
                repo: Some("/r".into()),
                worktree: Some("/w".into()),
                box_name: "local".into(),
                runtime: "fake".into(),
                mode: "manual".into(),
                aliases: vec!["a".into()],
                ext: ext("twr"),
                ..Default::default()
            }),
            EventBody::ThreadStarted(session.clone()),
            EventBody::ThreadParked(session.clone()),
            EventBody::ThreadResumed(session.clone()),
            EventBody::ThreadStopped(session),
            EventBody::ThreadCrashed(ThreadCrashed {
                exit_code: Some(1),
                stderr_tail: "boom".into(),
                ..Default::default()
            }),
            EventBody::ThreadAttached(ClientPayload {
                client: "cli".into(),
                ..Default::default()
            }),
            EventBody::ThreadDetached(ClientPayload {
                client: "cli".into(),
                ..Default::default()
            }),
            EventBody::ThreadModeChanged(ThreadModeChanged {
                mode: "auto".into(),
                previous: "manual".into(),
                by: ChangedBy::Orchestrator,
                ..Default::default()
            }),
            EventBody::ThreadModelChanged(ThreadModelChanged {
                model: Some("claude-fable-5-2".into()),
                effort: Some("high".into()),
                previous_model: None,
                previous_effort: Some("low".into()),
                runtime: Some("codex".into()),
                previous_runtime: Some("claude-code".into()),
                by: ChangedBy::Orchestrator,
                ..Default::default()
            }),
            EventBody::ThreadRenamed(ThreadRenamed {
                name: "notifications-design".into(),
                previous: "twr-1".into(),
                by: ChangedBy::Orchestrator,
                ..Default::default()
            }),
            EventBody::ThreadDeleted(ThreadDeleted {
                name: "api".into(),
                worktree: Some("/w".into()),
                branch: Some("twr/api".into()),
                dirty_files: Some(2),
                branch_only_commits: Some(1),
                head_only_commits: Some(1),
                dropped_prompts: 1,
                trash: Some("01J00000000000000000000000".into()),
                trash_bytes: Some(4096),
                losses: Some("2 uncommitted files".into()),
                ..Default::default()
            }),
            EventBody::ThreadRestored(ThreadRestored {
                item: "01J00000000000000000000000".into(),
                name: "api-2".into(),
                previous_name: Some("api".into()),
                worktree: Some("/w2".into()),
                branch: Some("twr/api-2".into()),
                ..Default::default()
            }),
            EventBody::TurnStarted(TurnStarted {
                prompt: "do it".into(),
                from: TurnFrom::Orchestrator,
                routed_by: Some("01DEC".into()),
                ..Default::default()
            }),
            EventBody::TurnEnded(TurnEnded {
                result: TurnResult::Interrupted,
                session_id: Some("s1".into()),
                usage: Some(Usage {
                    input: 10,
                    output: 20,
                    cost: Some(0.25),
                }),
                duration_ms: Some(1500),
                prompt_cache: Some(PromptCache {
                    called_at: "2026-10-27T12:00:00Z".parse().unwrap(),
                    ttl_s: Some(3600),
                }),
                ..Default::default()
            }),
            EventBody::TurnWithdrawn(TurnWithdrawn {
                msg_ref: 7,
                turn: 2,
                ..Default::default()
            }),
            EventBody::TurnInterrupted(TurnInterrupted {
                msg_ref: 9,
                turn: 3,
                ..Default::default()
            }),
            EventBody::PromptWithdrawn(PromptWithdrawn {
                msg_ref: 8,
                prompt: "never mind".into(),
                ..Default::default()
            }),
            EventBody::TaskUpdated(TaskUpdated {
                task_id: "review".into(),
                running: true,
                description: "Reviewing the change".into(),
                heartbeat: true,
                ext: ext("fake"),
                ..Default::default()
            }),
            EventBody::ConversationUpdate(ConversationUpdate {
                user_message: Some("allow api".into()),
                text: "Applied.".into(),
                about_thread: Some("api".into()),
                ..Default::default()
            }),
            EventBody::AgentText(AgentText {
                text: "hi".into(),
                delta: true,
                is_final: false,
                ..Default::default()
            }),
            EventBody::AgentToolCall(AgentToolCall {
                call_id: "c1".into(),
                tool: "Bash".into(),
                input_summary: "ls".into(),
                input_ref: Some("sha256:00".into()),
                risky: true,
                ..Default::default()
            }),
            EventBody::AgentToolResult(AgentToolResult {
                call_id: "c1".into(),
                ok: false,
                output_summary: "nope".into(),
                output_ref: None,
                ..Default::default()
            }),
            EventBody::AgentThinking(AgentThinking {
                text: "hmm".into(),
                ..Default::default()
            }),
            EventBody::AttentionRaised(AttentionRaised {
                attn_id: "a1".into(),
                reason: AttentionReason::Stalled,
                summary: "stuck".into(),
                options: vec!["x".into(), "y".into()],
                call_id: Some("c1".into()),
                ..Default::default()
            }),
            EventBody::AttentionAnnotated(AttentionAnnotated {
                attn_id: "a1".into(),
                note: "fine".into(),
                ..Default::default()
            }),
            EventBody::AttentionResolved(AttentionResolved {
                attn_id: "a1".into(),
                by: ResolvedBy::ThreadStopped,
                answer: Some(Answer {
                    decision: "deny".into(),
                    message: Some("no".into()),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            EventBody::DecisionMade(DecisionMade {
                site: DecisionSite::BlockKind,
                provider: DecisionProvider::Code,
                options: vec!["transient".into(), "user_blocked".into()],
                chosen: "transient".into(),
                confidence: 1.0,
                latency_ms: 42,
                ..Default::default()
            }),
            EventBody::ReportReady(ReportReady {
                summary: "Done.".into(),
                grade: Grade::NeedsVerification,
                turn: Some(2),
                session_id: Some("s1".into()),
                written_by: "hub".into(),
                ..Default::default()
            }),
            EventBody::GitSnapshot(GitSnapshot {
                branch: Some("twr/api".into()),
                dirty_files: 3,
                ahead: 1,
                behind: 2,
                ..Default::default()
            }),
            EventBody::RunnerConnected(runner.clone()),
            EventBody::RunnerDisconnected(runner),
            EventBody::ContextUpdated(ContextUpdated {
                hash: "sha256:ab".into(),
                ..Default::default()
            }),
            EventBody::ContextCompacting(ContextCompacting {
                trigger: Some("auto".into()),
                ..Default::default()
            }),
            EventBody::ContextCompacted(ContextCompacted {
                trigger: "manual".into(),
                pre_tokens: Some(34_878),
                post_tokens: Some(12_726),
                duration_ms: Some(9_901),
                ..Default::default()
            }),
            EventBody::RuntimeLimits(RuntimeLimits {
                windows: vec![crate::usage::UsageWindow {
                    window: "five_hour".into(),
                    used_pct: 22.5,
                    resets_at: Some(Utc::now().trunc_subsecs(0)),
                    minutes: None,
                    observed_at: None,
                }],
                source: "event".into(),
                ..Default::default()
            }),
            EventBody::AccountUsage(AccountUsage {
                runtime: "codex".into(),
                windows: vec![crate::usage::UsageWindow {
                    window: "seven_day".into(),
                    used_pct: 42.0,
                    resets_at: None,
                    minutes: Some(10080),
                    observed_at: None,
                }],
                source: "read".into(),
                plan: Some("pro".into()),
                ..Default::default()
            }),
            EventBody::AccountAdded(AccountAdded {
                runtime: "claude-code".into(),
                account: "work".into(),
                dir: Some("/home/me/.claude-work".into()),
                share: crate::account::Share::None,
                ..Default::default()
            }),
            EventBody::AccountRemoved(AccountRemoved {
                runtime: "claude-code".into(),
                account: "me".into(),
                native: true,
                ..Default::default()
            }),
            EventBody::AccountStatus(AccountStatus {
                runtime: "codex".into(),
                account: "team".into(),
                login: crate::account::Login::LoggedIn,
                method: Some("chatgpt".into()),
                ..Default::default()
            }),
            EventBody::ProjectRead(ProjectRead {
                tool: "read".into(),
                project: "api".into(),
                path: Some("README.md".into()),
                commit: Some("a1b2c3d".into()),
                bytes: 42,
                ..Default::default()
            }),
            EventBody::MemoryChanged(MemoryChanged {
                op: "saved".into(),
                name: "short-replies".into(),
                rev: Some("0123456789ab".into()),
                by: "orchestrator".into(),
                origin: Some("user".into()),
                ..Default::default()
            }),
            EventBody::ConfigChanged(ConfigChanged {
                key: "tui.suggest".into(),
                value: json!(false),
                before: Some(json!(true)),
                by: "orchestrator".into(),
                effect: "the next time a TUI starts".into(),
                ..Default::default()
            }),
            EventBody::WorktreeDisk(WorktreeDiskMeasured {
                bytes: 7 << 30,
                build_bytes: 6 << 30,
                ..Default::default()
            }),
            EventBody::WorktreeTrimmed(WorktreeTrimmed {
                deleted: vec!["target/".into()],
                freed: 6 << 30,
                ..Default::default()
            }),
            EventBody::ThreadLanded(ThreadLanded {
                branch: "twr/api".into(),
                base: "main".into(),
                commit: "a".repeat(40),
                previous: "b".repeat(40),
                commit_count: 3,
                files: 5,
                by: "user".into(),
                attn_id: "01J".into(),
                ..Default::default()
            }),
            EventBody::TrashPurged(TrashPurged {
                item: "01JTRASHITEM".into(),
                thread: "t1".into(),
                gone: true,
                ..Default::default()
            }),
            EventBody::RequestOpened(crate::request::RequestOpened {
                id: "r1".into(),
                title: "Add rate limits".into(),
                ..Default::default()
            }),
            EventBody::RequestLinked(crate::request::RequestLinked {
                id: "r1".into(),
                thread: "t1".into(),
                ..Default::default()
            }),
            EventBody::RequestClosed(crate::request::RequestClosed {
                id: "r1".into(),
                outcome: crate::request::RequestState::OpenPoints,
                summary: "Rate limits are in.".into(),
                changed: vec!["100 requests a minute per key".into()],
                checked: vec!["the test suite passes".into()],
                open: vec!["api: 1 commit, not on main yet".into()],
                facts: vec![crate::request::RequestFact {
                    thread: "t1".into(),
                    name: "api".into(),
                    state: crate::request::WorkState::Committed,
                    detail: "1 commit, not on main yet".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            EventBody::LoopSettingsSaved(Box::new(LoopSettingsSaved {
                id: "s1".into(),
                project: Some("api".into()),
                settings: loop_settings(),
                by: crate::loops::settings::SavedBy::User,
                from: crate::loops::settings::SavedFrom::Editor,
                ..Default::default()
            })),
            EventBody::LoopSettingsReset(LoopSettingsReset {
                project: Some("api".into()),
                ..Default::default()
            }),
            EventBody::LoopStarted(Box::new(LoopStarted {
                id: "l1".into(),
                kind: crate::loops::LoopKind::Review,
                profile: crate::loops::config::Profile::builtin("high").unwrap(),
                max_rounds_per_tier: 25,
                settings: loop_settings(),
                settings_from: crate::loops::settings::SettingsSource::Saved,
                settings_id: "s1".into(),
                settings_of: Some(crate::loops::settings::SettingsOf::Project),
                overrides: crate::loops::settings::Overrides {
                    profile: Some("high".into()),
                    ..Default::default()
                },
                scope: Some(crate::loops::settings::Scope::Since("main".into())),
                bases: vec![LoopBase {
                    slug: "api".into(),
                    repo: "/w".into(),
                    base: "abc123".into(),
                }],
                baseline_digests: [("api".to_string(), "sha256:00".to_string())].into(),
                task: Some("add a CSV export".into()),
                commit_fixes: true,
                folder: Some("/data/loops/l1".into()),
                ext: ext("twr"),
                ..Default::default()
            })),
            EventBody::LoopPhase(LoopPhaseChanged {
                id: "l1".into(),
                phase: crate::loops::Phase::Verify,
                goal: Some("Make exports safe.".into()),
                sweep: Some(vec![crate::loops::contract::SweepItem {
                    rule: "identity-gating".into(),
                    result: crate::loops::contract::SweepResult::AcceptedResidual,
                    reason: Some("bounded".into()),
                    location: Some("a.rs:1".into()),
                }]),
                problems: vec!["no ```twr-goal block".into()],
                ..Default::default()
            }),
            EventBody::LoopReviewStarted(LoopReviewStarted {
                id: "l1".into(),
                round: "m3".into(),
                tier: "m".into(),
                effort: "medium".into(),
                diffs: vec!["/data/loops/l1/diff-api-m3.patch".into()],
                prompt_digest: Some("sha256:01".into()),
                retry: true,
                ..Default::default()
            }),
            EventBody::LoopFindings(LoopFindings {
                id: "l1".into(),
                round: "m3".into(),
                findings: vec![crate::loops::contract::Finding {
                    id: "m3.1".into(),
                    severity: crate::loops::contract::Severity::Major,
                    location: "a.rs:3".into(),
                    problem: "p".into(),
                    fix: "f".into(),
                }],
                answer_path: Some("/data/loops/l1/round-m3.answer.json".into()),
                usage: Some(Usage {
                    input: 1,
                    output: 2,
                    cost: Some(0.5),
                }),
                failed: true,
                reason: Some("timeout".into()),
                unchanged: true,
                ..Default::default()
            }),
            EventBody::LoopTriage(LoopTriage {
                id: "l1".into(),
                round: "m3".into(),
                items: vec![crate::loops::contract::TriageItem {
                    id: "m3.1".into(),
                    verdict: crate::loops::contract::Verdict::Fixed,
                    class: Some(crate::loops::contract::FindingClass::KnownSite),
                    rule: Some("identity-gating".into()),
                    ..Default::default()
                }],
                gates: Some(crate::loops::contract::Gates {
                    ran: vec!["cargo test".into()],
                    result: crate::loops::contract::GateResult::Pass,
                    reused: false,
                }),
                problems: vec!["m3.2 has no item".into()],
                ..Default::default()
            }),
            EventBody::LoopLedger(LoopLedger {
                id: "l1".into(),
                entries: vec![crate::loops::contract::LedgerEntry {
                    id: "L1".into(),
                    kind: crate::loops::contract::LedgerKind::Dismissed,
                    from: "m3.2".into(),
                    location: "b.rs:9".into(),
                    problem: "q".into(),
                    reason: "intended".into(),
                    open_risk: true,
                }],
                ..Default::default()
            }),
            EventBody::LoopTransition(LoopTransition {
                id: "l1".into(),
                reason: crate::loops::TransitionReason::NoNewClass,
                round: "m4".into(),
                verify_skipped: true,
                ..Default::default()
            }),
            EventBody::LoopControl(LoopControl {
                id: "l1".into(),
                action: crate::loops::ControlAction::SkipToVerify,
                by: crate::loops::ControlBy::Hub,
                why: Some("the turn crashed".into()),
                ..Default::default()
            }),
            EventBody::LoopEnded(LoopEnded {
                id: "l1".into(),
                outcome: crate::loops::Outcome::LedgerFixedPoint,
                report_path: Some("/data/loops/l1/report.md".into()),
                commits: vec![crate::loops::contract::Commit {
                    repo: "/w".into(),
                    sha: "abc1234".into(),
                }],
                commit_problem: Some("1 path is uncommitted".into()),
                reason: Some("why".into()),
                open_risks: vec!["q (b.rs:9)".into()],
                ..Default::default()
            }),
            EventBody::LoopPlan(LoopPlanned {
                id: "l1".into(),
                revision: 2,
                contract_risk: true,
                reason: "a migration".into(),
                path: Some("/data/loops/l1/plan.md".into()),
                ..Default::default()
            }),
            EventBody::LoopImplemented(LoopImplemented {
                id: "l1".into(),
                status: crate::loops::contract::ImplementStatus::Partial,
                gates: crate::loops::contract::Gates {
                    ran: vec!["cargo test".into()],
                    result: crate::loops::contract::GateResult::Fail,
                    reused: false,
                },
                ..Default::default()
            }),
            EventBody::LoopCommit(LoopCommitChecked {
                id: "l1".into(),
                commits: vec![crate::loops::contract::Commit {
                    repo: "/w".into(),
                    sha: "abc1234".into(),
                }],
                problems: vec!["/w: 1 path is uncommitted beyond the baseline: a.rs".into()],
                ..Default::default()
            }),
            EventBody::LoopRules(LoopRules {
                id: "l1".into(),
                rules: vec![crate::loops::contract::AuditRule {
                    name: "identity-gating".into(),
                    rule: "Every handler checks the caller.".into(),
                    r#where: "src/api/**".into(),
                }],
                ..Default::default()
            }),
            EventBody::LoopAuditStarted(LoopAuditStarted {
                id: "l1".into(),
                rule: 1,
                name: "identity-gating".into(),
                effort: "xhigh".into(),
                prompt_digest: Some("sha256:ab".into()),
                retry: true,
                ..Default::default()
            }),
            EventBody::LoopAudit(LoopAudit {
                id: "l1".into(),
                rule: 1,
                name: "identity-gating".into(),
                findings: vec![crate::loops::contract::Finding {
                    id: "s1.1".into(),
                    location: "a.rs:3".into(),
                    problem: "p".into(),
                    fix: "f".into(),
                    ..Default::default()
                }],
                usage: Some(Usage::default()),
                ..Default::default()
            }),
            EventBody::LoopBox(LoopBoxAway {
                id: "l1".into(),
                box_name: "gpu".into(),
                away: true,
                ..Default::default()
            }),
        ]
    }

    /// Loop settings with every field set.
    fn loop_settings() -> crate::loops::settings::LoopSettings {
        crate::loops::settings::LoopSettings {
            profile: "high".into(),
            implementer: Some(
                crate::loops::config::ModelChoice::parse("claude-code:work/claude-opus-5-5:high")
                    .unwrap(),
            ),
            workers: crate::loops::config::WorkersChoice::parse("claude-opus-5-5:high").unwrap(),
            reviewer: crate::loops::config::ReviewerChoice::parse("codex:team/gpt-6.1-sol")
                .unwrap(),
            plan_check: Some(crate::loops::config::PlanCheck::Always),
            commit: crate::loops::config::ImplCommit::PerRound,
            review_commit: crate::loops::config::ReviewCommit::None,
            sweep: crate::loops::config::SweepMode::Runs,
        }
    }

    /// A setup card's marker reads back as its typed payload.
    #[test]
    fn a_loop_setup_card_is_marked_and_typed() {
        let setup = LoopSetup {
            kind: crate::loops::LoopKind::Review,
            first_run: true,
            settings: loop_settings(),
            scope: Some(crate::loops::settings::Scope::Branch),
            warnings: vec!["same family".into()],
            ..Default::default()
        };
        let mut twr = JsonMap::new();
        twr.insert(LOOP_SETUP_KEY.into(), serde_json::to_value(&setup).unwrap());
        let mut e = JsonMap::new();
        e.insert("twr".into(), Value::Object(twr));
        assert!(is_loop_setup_card(&Some(e.clone())));
        assert!(!is_loop_setup_card(&None));
        let back: LoopSetup = serde_json::from_value(e["twr"][LOOP_SETUP_KEY].clone()).unwrap();
        assert_eq!(back, setup);
    }

    /// The transcript line of a compaction, and a context's share of its window.
    #[test]
    fn compaction_lines_and_context_sizes() {
        let mut c = ContextCompacted {
            trigger: "auto".into(),
            pre_tokens: Some(34_878),
            post_tokens: Some(12_726),
            ..Default::default()
        };
        assert_eq!(c.line(), "context compacted (auto) · 34.9k tokens → 12.7k");
        c.trigger = "manual".into();
        c.pre_tokens = Some(500_000);
        assert_eq!(c.line(), "context compacted (manual) · 500k tokens → 12.7k");
        c.post_tokens = None;
        assert_eq!(c.line(), "context compacted (manual) · from 500k tokens");
        c.error = Some("too_few_groups".into());
        assert_eq!(
            c.line(),
            "context compaction failed (manual): too_few_groups"
        );
        let size = ContextSize {
            tokens: 34_878,
            window: Some(100_000),
        };
        assert_eq!(size.percent(), Some(35));
        let bare = ContextSize {
            tokens: 34_878,
            window: None,
        };
        assert_eq!(bare.percent(), None);
    }

    #[test]
    fn every_known_kind_round_trips() {
        let bodies = all_bodies();
        assert_eq!(bodies.len(), KNOWN_KINDS.len());
        for (i, body) in bodies.into_iter().enumerate() {
            assert_eq!(body.kind(), KNOWN_KINDS[i]);
            let ev = Event::new("t1", i as u64 + 1, Some(1), Source::Hub, body);
            let json = serde_json::to_string(&ev).unwrap();
            let back: Event = serde_json::from_str(&json).unwrap();
            assert_eq!(back, ev, "round trip of {json}");
        }
    }

    /// The payload parsed straight from its text ([`EventBody::from_kind_json`]) is what the
    /// `Value` way builds ([`EventBody::from_kind_data`]), for every kind, with unknown fields,
    /// `null`, an unknown kind and a key given twice (where a `Value` keeps the last); and both
    /// refuse what the other refuses.
    #[test]
    fn a_payload_parsed_from_its_text_is_the_one_a_value_gives() {
        let value_way = |kind: &str, json: &str| {
            serde_json::from_str::<Value>(json).and_then(|v| EventBody::from_kind_data(kind, v))
        };
        let mut cases: Vec<(String, String)> = all_bodies()
            .into_iter()
            .map(|b| {
                let mut data = b.data().unwrap();
                if let Some(m) = data.as_object_mut() {
                    m.insert("from_a_later_build".into(), json!({"x": [1, 2.5, null]}));
                }
                (b.kind().to_string(), data.to_string())
            })
            .collect();
        for kind in KNOWN_KINDS {
            cases.push((kind.to_string(), "null".into()));
            cases.push((kind.to_string(), "{}".into()));
            cases.push((kind.to_string(), "[1]".into()));
            cases.push((kind.to_string(), "{\"text\": 1}".into()));
        }
        cases.push(("agent.text".into(), r#"{"text":"a","text":"b"}"#.into()));
        cases.push((
            "thread.renamed".into(),
            r#"{"name":"x","name":"y","by":"user"}"#.into(),
        ));
        cases.push(("from.a.later.build".into(), r#"{"a":1,"a":2}"#.into()));
        cases.push(("agent.text".into(), "{".into()));
        for (kind, json) in &cases {
            let direct = EventBody::from_kind_json(kind, Some(json));
            match (direct, value_way(kind, json)) {
                (Ok(d), Ok(v)) => assert_eq!(d, v, "{kind} {json}"),
                (Err(_), Err(_)) => {}
                (d, v) => panic!("{kind} {json}: {d:?} but {v:?}"),
            }
        }
        assert_eq!(
            EventBody::from_kind_json("agent.text", None).unwrap(),
            EventBody::from_kind_data("agent.text", Value::Null).unwrap()
        );
        // The envelope too, `null` and missing `data` alike.
        let ev = Event::new(
            "t1",
            1,
            None,
            Source::Hub,
            EventBody::AgentText(Default::default()),
        );
        let mut v = serde_json::to_value(&ev).unwrap();
        v["data"] = Value::Null;
        assert_eq!(serde_json::from_value::<Event>(v.clone()).unwrap(), ev);
        v.as_object_mut().unwrap().remove("data");
        assert_eq!(serde_json::from_str::<Event>(&v.to_string()).unwrap(), ev);
    }

    /// [`EventBody::maybe_capped`] is never `false` for a payload with a field moved to the
    /// blob store, wherever the marker is.
    #[test]
    fn maybe_capped_never_misses_a_capped_payload() {
        use crate::blob::{cap_payload, has_capped, MemoryBlobStore};
        let store = MemoryBlobStore::new();
        for body in all_bodies() {
            assert_eq!(
                body.maybe_capped(),
                has_capped(&body.data().unwrap()),
                "{body:?}"
            );
            let mut data = body.data().unwrap();
            if let Some(m) = data.as_object_mut() {
                m.insert("big".into(), json!("x".repeat(10_000)));
                m.insert("nested".into(), json!({"list": vec!["y".repeat(100); 100]}));
            }
            cap_payload(&mut data, &store).unwrap();
            let capped = EventBody::from_kind_data(body.kind(), data.clone()).unwrap();
            if has_capped(&capped.data().unwrap()) {
                assert!(capped.maybe_capped(), "{}", body.kind());
            }
        }
    }

    #[test]
    fn golden_envelope_shape() {
        let ev = Event {
            v: 1,
            id: "01J00000000000000000000000".into(),
            seq: 3,
            ts: DateTime::parse_from_rfc3339("2026-09-29T12:00:00.5Z")
                .unwrap()
                .with_timezone(&Utc),
            thread: "t1".into(),
            turn: Some(2),
            source: Source::Adapter("fake".into()),
            body: EventBody::AgentText(AgentText {
                text: "hello".into(),
                delta: false,
                is_final: true,
                ..Default::default()
            }),
            raw: None,
        };
        let s = serde_json::to_string(&ev).unwrap();
        assert_eq!(
            s,
            r#"{"v":1,"id":"01J00000000000000000000000","seq":3,"ts":"2026-09-29T12:00:00.500Z","thread":"t1","turn":2,"source":"adapter:fake","kind":"agent.text","data":{"text":"hello","delta":false,"final":true},"raw":null}"#
        );
    }

    #[test]
    fn golden_payloads() {
        let body = EventBody::ThreadCreated(ThreadCreated {
            name: "api".into(),
            box_name: "local".into(),
            runtime: "fake".into(),
            mode: "manual".into(),
            ..Default::default()
        });
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            json!({"kind":"thread.created","data":{"name":"api","project":null,"repo":null,
                "worktree":null,"box":"local","runtime":"fake","mode":"manual","aliases":[]}})
        );
        let body = EventBody::AttentionResolved(AttentionResolved {
            attn_id: "a".into(),
            by: ResolvedBy::AutoRetry,
            answer: None,
            ..Default::default()
        });
        assert_eq!(
            body.data().unwrap(),
            json!({"attn_id":"a","by":"auto_retry","answer":null})
        );
        let body = EventBody::DecisionMade(DecisionMade {
            site: DecisionSite::BlockKind,
            provider: DecisionProvider::Orchestrator,
            ..Default::default()
        });
        let d = body.data().unwrap();
        assert_eq!(d["site"], "block_kind");
        assert_eq!(d["provider"], "orchestrator");
        let body = EventBody::ReportReady(ReportReady {
            grade: Grade::GaveUp,
            ..Default::default()
        });
        assert_eq!(body.data().unwrap()["grade"], "gave_up");
        let body = EventBody::TurnStarted(TurnStarted {
            from: TurnFrom::Orchestrator,
            ..Default::default()
        });
        assert_eq!(body.data().unwrap()["from"], "orchestrator");
        let body = EventBody::TurnEnded(TurnEnded::default());
        assert_eq!(body.data().unwrap()["result"], "completed");
        let body = EventBody::AttentionRaised(AttentionRaised::default());
        assert_eq!(body.data().unwrap()["reason"], "permission");
        let body = EventBody::ThreadModeChanged(ThreadModeChanged {
            mode: "auto".into(),
            previous: "manual".into(),
            by: ChangedBy::User,
            ..Default::default()
        });
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            json!({"kind":"thread.mode_changed",
                "data":{"mode":"auto","previous":"manual","by":"user"}})
        );
        assert!(body.is_control());
        // A cleared value is null; a log line without the effort fields reads them as `None`.
        let body = EventBody::ThreadModelChanged(ThreadModelChanged {
            model: Some("claude-fable-5-2".into()),
            effort: None,
            previous_model: None,
            previous_effort: Some("high".into()),
            by: ChangedBy::Orchestrator,
            ..Default::default()
        });
        let v = serde_json::to_value(&body).unwrap();
        assert_eq!(
            v,
            json!({"kind":"thread.model_changed",
                "data":{"model":"claude-fable-5-2","effort":null,"previous_model":null,
                    "previous_effort":"high","by":"orchestrator"}})
        );
        assert!(body.is_control());
        let old = EventBody::from_kind_data("thread.model_changed", json!({"model": "m"}));
        let EventBody::ThreadModelChanged(p) = old.unwrap() else {
            panic!()
        };
        assert_eq!(
            (p.model.as_deref(), p.effort, p.by),
            (Some("m"), None, ChangedBy::User)
        );
    }

    /// Confirm cards and delete cards are both cards only the user answers; only the hub's
    /// own thread holds them.
    #[test]
    fn delete_cards_are_confirm_cards() {
        let ext = |v: Value| v.as_object().cloned();
        let delete = ext(json!({"twr": {"delete": {"threads": [{"thread": "t1", "name": "a"}]}}}));
        let proposal = ext(json!({"twr": {"proposal": {"actions": []}}}));
        assert!(is_delete_card(HUB_THREAD, &delete) && is_confirm_card(HUB_THREAD, &delete));
        assert!(!is_delete_card(HUB_THREAD, &proposal) && is_confirm_card(HUB_THREAD, &proposal));
        assert!(!is_delete_card("t1", &delete) && !is_confirm_card("t1", &delete));
        let null = ext(json!({"twr": {"delete": null}}));
        assert!(!is_delete_card(HUB_THREAD, &null) && !is_confirm_card(HUB_THREAD, &null));
        assert!(!is_confirm_card(HUB_THREAD, &None));
        // So is a land card.
        let land = ext(json!({"twr": {"land": {"by": "user", "threads": []}}}));
        assert!(!is_delete_card(HUB_THREAD, &land) && is_confirm_card(HUB_THREAD, &land));
        assert!(!is_confirm_card("t1", &land));
    }

    #[test]
    fn settings_restart_stops_are_recognized() {
        let mut p = SessionPayload::default();
        assert!(!is_settings_restart(&p));
        for reason in [
            MODE_RESTART_REASON,
            MODEL_RESTART_REASON,
            TRIM_RESTART_REASON,
            RUNTIME_RESTART_REASON,
            ACCOUNT_RESTART_REASON,
            BOX_UPGRADE_REASON,
        ] {
            let mut ext = JsonMap::new();
            ext.insert("twr".into(), json!({ "reason": reason }));
            p.ext = Some(ext);
            assert!(is_settings_restart(&p), "{reason}");
        }
        let mut ext = JsonMap::new();
        ext.insert("twr".into(), json!({"reason": "hub_shutdown"}));
        p.ext = Some(ext);
        assert!(!is_settings_restart(&p));
    }

    #[test]
    fn source_strings() {
        let cases = [
            (Source::Adapter("claude-code".into()), "adapter:claude-code"),
            (Source::Hub, "hub"),
            (Source::User("tui".into()), "user:tui"),
            (Source::Orchestrator, "orchestrator"),
            (Source::Decision("code".into()), "decision:code"),
        ];
        for (src, s) in cases {
            assert_eq!(src.to_string(), s);
            assert_eq!(serde_json::to_value(&src).unwrap(), json!(s));
            assert_eq!(s.parse::<Source>().unwrap(), src);
        }
        for bad in ["", "adapter", "adapter:", "robot:x", "HUB"] {
            assert!(bad.parse::<Source>().is_err(), "{bad}");
        }
    }

    #[test]
    fn unknown_kind_is_preserved() {
        let s = r#"{"v":1,"id":"x","seq":1,"ts":"2026-09-29T12:00:00Z","thread":"t","turn":null,"source":"hub","kind":"future.thing","data":{"a":[1,2]},"raw":null}"#;
        let ev: Event = serde_json::from_str(s).unwrap();
        assert_eq!(
            ev.body,
            EventBody::Unknown {
                kind: "future.thing".into(),
                data: json!({"a":[1,2]})
            }
        );
        assert_eq!(ev.kind(), "future.thing");
        let again = serde_json::to_value(&ev).unwrap();
        assert_eq!(again["kind"], "future.thing");
        assert_eq!(again["data"], json!({"a":[1,2]}));
    }

    #[test]
    fn malformed_known_kind_is_an_error() {
        let s = r#"{"v":1,"id":"x","seq":1,"ts":"2026-09-29T12:00:00Z","thread":"t","turn":null,"source":"hub","kind":"agent.text","data":{"text":5},"raw":null}"#;
        assert!(serde_json::from_str::<Event>(s).is_err());
        let s = r#"{"v":1,"id":"x","seq":1,"ts":"2026-09-29T12:00:00Z","thread":"t","turn":null,"source":"hub","kind":"turn.ended","data":{"result":"exploded"},"raw":null}"#;
        assert!(serde_json::from_str::<Event>(s).is_err());
    }

    #[test]
    fn unknown_fields_and_refs_survive_round_trip() {
        let data = json!({"text":"short","delta":false,"final":true,"text_ref":"sha256:ab",
            "ext":{"claude-code":{"id":"m1"}},"future_field":7});
        let body = EventBody::from_kind_data("agent.text", data.clone()).unwrap();
        let EventBody::AgentText(t) = &body else {
            panic!("wrong variant")
        };
        assert_eq!(t.extra.get("text_ref"), Some(&json!("sha256:ab")));
        assert_eq!(t.ext.as_ref().unwrap()["claude-code"]["id"], "m1");
        assert_eq!(body.data().unwrap(), data);
    }

    #[test]
    fn missing_fields_default_and_null_data_is_accepted() {
        let body = EventBody::from_kind_data("thread.stopped", Value::Null).unwrap();
        assert_eq!(body, EventBody::ThreadStopped(SessionPayload::default()));
        let body = EventBody::from_kind_data("turn.ended", json!({})).unwrap();
        assert_eq!(body, EventBody::TurnEnded(TurnEnded::default()));
    }

    #[test]
    fn ts_accepts_offsets_and_normalizes_to_utc() {
        let s = r#"{"v":1,"id":"x","seq":1,"ts":"2026-09-29T14:00:00+02:00","thread":"t","source":"hub","kind":"thread.stopped","data":{}}"#;
        let ev: Event = serde_json::from_str(s).unwrap();
        let out = serde_json::to_value(&ev).unwrap();
        assert_eq!(out["ts"], "2026-09-29T12:00:00.000Z");
        assert_eq!(out["turn"], Value::Null);
        assert_eq!(out["raw"], Value::Null);
    }

    #[test]
    fn withdrawals_carry_the_messages_ref() {
        let body = EventBody::TurnWithdrawn(TurnWithdrawn {
            msg_ref: 7,
            turn: 2,
            ..Default::default()
        });
        assert_eq!(body.data().unwrap(), json!({"ref": 7, "turn": 2}));
        let body = EventBody::TurnInterrupted(TurnInterrupted {
            msg_ref: 9,
            turn: 3,
            ..Default::default()
        });
        assert_eq!(body.data().unwrap(), json!({"ref": 9, "turn": 3}));
        let back = EventBody::from_kind_data("prompt.withdrawn", json!({"ref": 8, "prompt": "x"}));
        assert_eq!(
            back.unwrap(),
            EventBody::PromptWithdrawn(PromptWithdrawn {
                msg_ref: 8,
                prompt: "x".into(),
                ..Default::default()
            })
        );
        let started = TurnStarted {
            ext: Some(json!({"twr": {"ref": 12}}).as_object().unwrap().clone()),
            ..Default::default()
        };
        assert_eq!(message_ref(&started), Some(12));
        assert_eq!(message_ref(&TurnStarted::default()), None);
    }

    #[test]
    fn control_filter() {
        let yes = [
            "thread.created",
            "project.read",
            "memory.changed",
            "config.changed",
            "thread.crashed",
            "thread.attached",
            "thread.renamed",
            "turn.started",
            "turn.ended",
            "turn.withdrawn",
            "turn.interrupted",
            "prompt.withdrawn",
            "task.updated",
            "attention.raised",
            "attention.annotated",
            "attention.resolved",
            "decision.made",
            "report.ready",
            "git.snapshot",
            "runner.connected",
            "runner.disconnected",
            "context.updated",
            "context.compacting",
            "context.compacted",
            "account.usage",
            "account.added",
            "account.removed",
            "account.status",
            "worktree.disk",
            "worktree.trimmed",
            "thread.landed",
            "trash.purged",
            "request.opened",
            "request.linked",
            "request.closed",
            "loop.settings_saved",
            "loop.settings_reset",
            "loop.started",
            "loop.phase",
            "loop.review_started",
            "loop.findings",
            "loop.triage",
            "loop.ledger",
            "loop.transition",
            "loop.control",
            "loop.ended",
            "loop.rules",
            "loop.audit_started",
            "loop.audit",
            "loop.box",
        ];
        let no = [
            "runtime.limits",
            "agent.text",
            "agent.tool_call",
            "agent.tool_result",
            "agent.thinking",
            "turn.other",
            "context.other",
            "future.thing",
        ];
        for k in yes {
            assert!(is_control_kind(k), "{k}");
        }
        for k in no {
            assert!(!is_control_kind(k), "{k}");
        }
        for body in all_bodies() {
            // A usage report is neither: the hub folds it and never records it.
            let recorded = body.kind() != "runtime.limits";
            assert_eq!(
                body.is_control(),
                recorded && !body.is_agent(),
                "{}",
                body.kind()
            );
        }
    }

    /// Account events and an account move: what they write, and that a move without an
    /// account (every log from before accounts) writes none of the account keys.
    #[test]
    fn account_events_and_moves_serialize() {
        let added = EventBody::AccountAdded(AccountAdded {
            runtime: "claude-code".into(),
            account: "work".into(),
            dir: Some("/w".into()),
            ..Default::default()
        });
        assert_eq!(
            added.data().unwrap(),
            json!({"runtime": "claude-code", "account": "work", "dir": "/w", "share": "config",
                "by": "user"})
        );
        let status = EventBody::from_kind_data(
            "account.status",
            json!({"runtime": "codex", "account": "team", "login": "logged_out"}),
        )
        .unwrap();
        let EventBody::AccountStatus(p) = &status else {
            panic!("wrong variant")
        };
        assert_eq!(p.login, crate::account::Login::LoggedOut);
        let plain = ThreadModelChanged {
            model: Some("m".into()),
            ..Default::default()
        };
        let j = serde_json::to_value(&plain).unwrap();
        for k in ["account_changed", "account", "previous_account"] {
            assert!(j.get(k).is_none(), "{k} in {j}");
        }
        let moved = ThreadModelChanged {
            runtime: Some("claude-code".into()),
            previous_runtime: Some("claude-code".into()),
            account_changed: true,
            account: Some("work".into()),
            ..Default::default()
        };
        let j = serde_json::to_value(&moved).unwrap();
        assert_eq!(j["account_changed"], json!(true));
        assert_eq!(j["account"], json!("work"));
        assert!(j.get("previous_account").is_none());
        assert_eq!(
            serde_json::from_value::<ThreadModelChanged>(j).unwrap(),
            moved
        );
    }

    #[test]
    fn body_serializes_as_kind_and_data() {
        let body = EventBody::AgentThinking(AgentThinking {
            text: "t".into(),
            ..Default::default()
        });
        let v = serde_json::to_value(&body).unwrap();
        assert_eq!(v, json!({"kind":"agent.thinking","data":{"text":"t"}}));
        let back: EventBody = serde_json::from_value(v).unwrap();
        assert_eq!(back, body);
    }

    #[test]
    fn reason_priority_order() {
        use AttentionReason::*;
        let mut v = vec![Stalled, Review, Error, Question, Permission];
        v.sort();
        assert_eq!(v, vec![Permission, Question, Error, Review, Stalled]);
        assert_eq!(Permission.priority(), 0);
        assert_eq!(Stalled.priority(), 4);
        assert!(Question.is_blocking() && !Error.is_blocking());
        assert!(Grade::GaveUp.needs_review() && !Grade::Partial.needs_review());
    }

    /// A twr from before runtime turns decodes `turn.started` with the `TurnFrom` below: a
    /// runtime's turn is an error to it, which is why such a client is refused at `hello`
    /// ([`crate::proto::PROTOCOL_VERSION`]) and such a hub refuses the database (schema 7).
    #[test]
    fn a_decoder_from_before_runtime_turns_cannot_read_one() {
        #[derive(Debug, Default, Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum PreviousTurnFrom {
            #[default]
            User,
            Orchestrator,
        }
        #[derive(Debug, Default, Deserialize)]
        #[serde(default)]
        #[allow(dead_code)]
        struct PreviousTurnStarted {
            prompt: String,
            from: PreviousTurnFrom,
            #[serde(flatten)]
            extra: JsonMap,
        }
        let data = |from| {
            EventBody::TurnStarted(TurnStarted {
                prompt: "go".into(),
                from,
                ..Default::default()
            })
            .data()
            .unwrap()
        };
        for from in [TurnFrom::User, TurnFrom::Orchestrator] {
            assert!(serde_json::from_value::<PreviousTurnStarted>(data(from)).is_ok());
        }
        assert!(serde_json::from_value::<PreviousTurnStarted>(data(TurnFrom::Runtime)).is_err());
        assert_eq!(
            EventBody::from_kind_data("turn.started", data(TurnFrom::Runtime)).unwrap(),
            EventBody::TurnStarted(TurnStarted {
                prompt: "go".into(),
                from: TurnFrom::Runtime,
                ..Default::default()
            })
        );
    }
}

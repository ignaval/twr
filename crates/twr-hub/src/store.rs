//! SQLite persistence: the append-only event log, the control index, blobs and delivery
//! bookkeeping.
//!
//! Tables (schema version [`SCHEMA_VERSION`], kept in `PRAGMA user_version`):
//!
//! - `events(thread, seq, id, v, ts, turn, source, kind, data, raw)`: one logical append-only
//!   log per thread, primary key `(thread, seq)`. Triggers abort any UPDATE, and any DELETE
//!   but that of an agent event ([`AGENT_KINDS`], never a control one) the hub archives or
//!   prunes (`hub::prune`, schema 9).
//! - `control(gseq, thread, seq)`: the hub control stream, a materialized index over `events`
//!   with its own global sequence. Also append-only (triggers).
//! - `blobs(hash, bytes)`: content-addressed payload overflow and raw runtime messages.
//! - `pending_prompts`: prompts accepted by `thread.send` but not yet dispatched as a turn
//!   (delivery bookkeeping). `turn.started` is appended in the same transaction
//!   that removes the row. `said_after` is the control head when the prompt arrived (schema
//!   2); the turn records it as `ext.twr.said_after` for the relay guard (`hub::orch`). The row
//!   id is the message's ref (`thread.send` / `say` return it, the turn records it as
//!   `ext.twr.ref`): AUTOINCREMENT, so never reused. `message.withdraw` removes a row in the
//!   same transaction as its `prompt.withdrawn`. `user_sent` (schema 8) is the control head
//!   after the batch that queued the row when the row is the user's own send (`thread.send`,
//!   `say`, an answer that routes the user's message), and NULL for every other prompt (a
//!   job's wake, the orchestrator's send, a prompt that waited for other threads): only the
//!   user's send releases a queue a crash held, also at the next hub start
//!   ([`Store::user_sent_since`]). Rows from before schema 8 have none.
//! - `runner_acks(box, thread, rseq)`: runner delivery watermarks: the highest
//!   runner sequence number of each (box, thread) whose frame is committed. Updated in the same
//!   transaction as the events a runner frame produced ([`AppendBatch::runner_ack`]), and
//!   only ever raised. That transaction is synced to disk before the hub acks the
//!   frame (the runner deletes an acked frame for good): either as it commits (`synchronous =
//!   FULL`), or, for a batch of frames of one connection, once for the whole batch
//!   ([`Store::sync`]) before any of them is acked.
//! - `runner_boxes(box, generation, forgotten)`: each box's generation
//!   ([`twr_core::runner::SpoolStamp`]), made the first time the box is welcomed. Forgetting a
//!   box (it was removed: [`Store::forget_runner_box`]) deletes its `runner_acks` and gives it
//!   a new generation with `forgotten` set, in one transaction, so its runner forgets its
//!   spool at its next welcome instead of replaying frames numbered against watermarks the hub
//!   no longer has; `forgotten` is cleared once a runner has taken the new generation
//!   ([`Store::confirm_runner_box`]). The row of a box removed for good stays, one per box
//!   name, as what tells a runner that comes back later to forget. Created on every open
//!   (no schema version: a twr before it ignores the table).
//! - `remote_outbox(box, cmd_id, thread, turn, op, created)` (schema 3): the session commands
//!   (`send`, `respond`) a remote box still has to get. Recorded in the same transaction as the
//!   state change that implies them ([`AppendBatch::remote_cmds`]: `turn.started`,
//!   `attention.resolved`), so a hub that dies before the command reaches the runner sends it
//!   again, with the same id, once the box is back (the runner deduplicates ids). Deleted once
//!   the runner answers it, or when it no longer applies (`hub::runners`). One older than the
//!   runner keeps command results ([`OUTBOX_RETENTION`]: sending it again could run it twice)
//!   is never sent again, and is deleted in the same transaction as the `turn.ended` `error`
//!   its expiry means ([`AppendBatch::remote_done`]): until that commits it stays, so its turn
//!   is still ended later. A `stop` is never dropped this way: while its runtime lives it is
//!   sent again (running a stop twice is harmless).
//! - `stop_requests(thread, ts)` (schema 4): a `thread.stop` the hub has asked a runtime for
//!   (or a stop the hub decided on when a remote runtime's `send` / `respond` failed or
//!   expired, [`AppendBatch::stop_requests`]) and whose closing sequence is not recorded yet.
//!   A hub that restarts (or takes a remote session over again) closes such a runtime as
//!   stopped, not crashed, and asks it to stop again. Deleted in the transaction that records the thread's `thread.stopped` /
//!   `thread.crashed` / `thread.parked` / `thread.attached`.
//! - `spawn_intents(thread, min_start, ts)` (schema 4): a local runtime being started: recorded
//!   before the process exists, so a hub that dies before the runtime reported its pid can
//!   still find it at startup (the processes marked for the thread that started after
//!   `min_start`, [`twr_runner::reap::reap_marked`]). Deleted with the thread's closing events,
//!   when the start fails, and by the startup that reaped it.
//! - `attach_processes(thread, pid, start_time, marker, dir, ts)` (schema 5): the interactive
//!   process of the thread's attach, as its client reported it (`attach.child`): while it runs
//!   the thread stays attached even when the lease connection is gone, also across a hub
//!   restart (`hub`, Attach). Deleted in the transaction that records `thread.detached` (and
//!   `thread.attached`: a new attach has no process yet).
//!
//! - `checkpoints(id, format, build, config, gseq, last_event, created, checksum, state)`
//!   (schema 9): the
//!   hub's folded state as of control event `last_event` (at control position `gseq`), so that
//!   a hub start folds only the events after it (`hub::checkpoint`). A cache: written from a
//!   replay of the log alone, used only by the same build (`build`) with the same settings the
//!   fold reads (`config`), whose `checksum` (SHA-256 of the row) still holds, and dropped
//!   without loss. The newest [`CHECKPOINTS_KEPT`] of each of the [`CHECKPOINT_BUILDS_KEPT`]
//!   builds with the newest checkpoints are kept.
//!
//! Schema 7 changes no table: from it, `events` may hold `turn.started` `from: runtime`, which
//! a twr before it cannot decode. Such a twr refuses the database as newer than itself rather
//! than failing on those rows. Schema 8 adds `pending_prompts.user_sent`, schema 9
//! `checkpoints` and lets agent events be deleted (`events_no_delete` becomes
//! `events_delete_agent_only`).
//!
//! Schema 10 ([`ACCOUNTS_SCHEMA_VERSION`]) changes no table either: it marks a database that
//! holds account data. A twr before accounts would ignore `account.*` events and a thread's
//! account (`ext.twr.account`), and start a named account's threads on the native login. The
//! first transaction that records account data ([`account_dependent`]: an `account.added`,
//! `account.removed` or `account.status`, a `thread.created` with an account, a
//! `thread.model_changed` that moves a thread between accounts) raises the version to 10 in
//! that same transaction, so such a twr refuses the database as newer than itself. A database
//! without account data stays at 9 (one that has some from before this fence is raised when
//! the hub replays it, [`Store::fence_accounts`]): until an account is added, an older twr can
//! still open it. This twr opens both, and so do its checkpoints ([`is_own_schema`]). (A
//! development build of accounts made before schema 9 marked account data with 9: such a
//! database has no `checkpoints`, and gets them when it is opened.)
//!
//! Every append (event row, control row, blobs, dequeued prompt) is one transaction, and so is
//! every [`AppendBatch`]: several events plus queued prompts that make up one logical operation.

use std::collections::HashSet;
use std::path::Path;
use std::str::FromStr;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use twr_core::blob::{blob_ref, has_capped, hydrate_with, BlobStore};
use twr_core::event::{AttentionReason, DecisionSite, EventBody, Grade, TurnFrom};
use twr_core::{Event, Source};

/// Current schema version (`PRAGMA user_version`) of a database without account data.
pub const SCHEMA_VERSION: i32 = 9;

/// Schema 9: checkpoints of the hub's folded state (`hub::checkpoint`).
const SCHEMA_9: &str = r#"
CREATE TABLE IF NOT EXISTS checkpoints (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    format     INTEGER NOT NULL,
    build      TEXT NOT NULL,
    config     TEXT NOT NULL,
    gseq       INTEGER NOT NULL,
    last_event TEXT NOT NULL,
    created    TEXT NOT NULL,
    checksum   TEXT NOT NULL,
    state      BLOB NOT NULL
);
"#;

/// Schema 9 too: the agent events (and only those) may be deleted, once archived or pruned
/// (`hub::prune`). Control events, and every other kind, stay append-only.
const SCHEMA_9_PRUNE: &str = r#"
DROP TRIGGER IF EXISTS events_no_delete;
CREATE TRIGGER IF NOT EXISTS events_delete_agent_only BEFORE DELETE ON events
WHEN OLD.kind NOT IN ('agent.text', 'agent.thinking', 'agent.tool_call', 'agent.tool_result')
  OR EXISTS (SELECT 1 FROM control c WHERE c.thread = OLD.thread AND c.seq = OLD.seq)
BEGIN SELECT RAISE(ABORT, 'events are append-only (but archived agent events)'); END;
"#;

/// The kinds of the events `twr.db` may delete (once archived, `hub::prune`): what agents said,
/// thought and did. Never on the control stream.
pub const AGENT_KINDS: [&str; 4] = [
    "agent.text",
    "agent.thinking",
    "agent.tool_call",
    "agent.tool_result",
];

/// How many checkpoints of one build are kept (its newest).
pub const CHECKPOINTS_KEPT: usize = 2;

/// Of how many builds checkpoints are kept (those whose newest checkpoint is newest): a build
/// installed next to a running hub writes one for itself before the hub restarts (`twr log
/// checkpoint`), and the running hub's next one must not drop it.
pub const CHECKPOINT_BUILDS_KEPT: usize = 3;

/// Schema version of a database that holds account data (see the module docs): the newest
/// this twr knows. Same tables as [`SCHEMA_VERSION`].
pub const ACCOUNTS_SCHEMA_VERSION: i32 = 10;

/// Whether schema `version` is one this twr writes ([`SCHEMA_VERSION`], or
/// [`ACCOUNTS_SCHEMA_VERSION`] once the database holds account data): a database at it needs
/// no migration (`hub::checkpoint`'s prewarm writes a checkpoint for it).
pub fn is_own_schema(version: i32) -> bool {
    version == SCHEMA_VERSION || version == ACCOUNTS_SCHEMA_VERSION
}

/// Whether recording `ev` makes the database one a twr before accounts must refuse
/// ([`ACCOUNTS_SCHEMA_VERSION`]): an `account.added` / `account.removed` / `account.status`,
/// a `thread.created` with an account (`ext.twr.account`), or a `thread.model_changed` that
/// moves the thread between accounts (`account_changed`).
pub fn account_dependent(ev: &Event) -> bool {
    match &ev.body {
        EventBody::AccountAdded(_) | EventBody::AccountRemoved(_) | EventBody::AccountStatus(_) => {
            true
        }
        EventBody::ThreadCreated(c) => c
            .ext
            .as_ref()
            .and_then(|e| e.get("twr"))
            .and_then(|t| t.get(twr_core::event::ACCOUNT_KEY))
            .is_some_and(|a| !a.is_null()),
        EventBody::ThreadModelChanged(m) => m.account_changed,
        _ => false,
    }
}

/// Refuses a database whose schema `version` is newer than `known` (the newest version this
/// twr knows).
fn check_version(version: i32, known: i32) -> anyhow::Result<()> {
    if version > known {
        bail!("database schema version {version} is newer than this twr ({known})");
    }
    Ok(())
}

/// Raises the schema version to [`ACCOUNTS_SCHEMA_VERSION`] within `conn`'s transaction
/// (once: a no-op when it is there already).
fn fence_accounts(conn: &Connection) -> anyhow::Result<()> {
    let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version < ACCOUNTS_SCHEMA_VERSION {
        conn.pragma_update(None, "user_version", ACCOUNTS_SCHEMA_VERSION)?;
    }
    Ok(())
}

const SCHEMA_6: &str = r#"
CREATE TABLE IF NOT EXISTS spawn_operations (
    operation_id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    request TEXT NOT NULL,
    result TEXT,
    created TEXT NOT NULL
);
"#;

/// How long a recorded command for a remote box may wait to be sent again
/// ([`twr_core::runner::RESEND_HORIZON`]): the runner keeps command results (which make a
/// repeated command a no-op) a day longer, so an older command could run twice. Older records
/// are dropped (`hub::runners`).
pub const OUTBOX_RETENTION: Duration = twr_core::runner::RESEND_HORIZON;

/// Schema 4: durable stop requests, local spawn intents, and an index for the per-kind scans
/// (turn reactions, startup recovery).
const SCHEMA_4: &str = r#"
CREATE TABLE IF NOT EXISTS stop_requests (
    thread TEXT PRIMARY KEY,
    ts     TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS spawn_intents (
    thread    TEXT PRIMARY KEY,
    min_start INTEGER NOT NULL,
    ts        TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS events_kind_turn ON events (kind, thread, turn);
CREATE INDEX IF NOT EXISTS events_thread_id ON events (thread, id);
"#;

/// Schema 5: the interactive processes of attaches.
const SCHEMA_5: &str = r#"
CREATE TABLE IF NOT EXISTS attach_processes (
    thread     TEXT PRIMARY KEY,
    pid        INTEGER NOT NULL,
    start_time INTEGER NOT NULL,
    marker     TEXT NOT NULL,
    dir        TEXT,
    ts         TEXT NOT NULL
);
"#;

/// The box generations (`runner_boxes`, see the module docs). No schema version of its own:
/// created on every open when missing, as a twr before it ignores the table.
const RUNNER_BOXES: &str = r#"
CREATE TABLE IF NOT EXISTS runner_boxes (
    box        TEXT PRIMARY KEY,
    generation TEXT NOT NULL,
    forgotten  INTEGER NOT NULL
);
"#;

/// Schema 3: the outbox of commands for remote boxes.
const REMOTE_OUTBOX: &str = r#"
CREATE TABLE IF NOT EXISTS remote_outbox (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    box     TEXT NOT NULL,
    cmd_id  TEXT NOT NULL,
    thread  TEXT NOT NULL,
    turn    INTEGER,
    op      TEXT NOT NULL,
    created TEXT NOT NULL,
    UNIQUE (box, cmd_id)
);
"#;

const SCHEMA: &str = r#"
CREATE TABLE events (
    thread TEXT NOT NULL,
    seq    INTEGER NOT NULL,
    id     TEXT NOT NULL UNIQUE,
    v      INTEGER NOT NULL,
    ts     TEXT NOT NULL,
    turn   INTEGER,
    source TEXT NOT NULL,
    kind   TEXT NOT NULL,
    data   TEXT NOT NULL,
    raw    TEXT,
    PRIMARY KEY (thread, seq)
);
CREATE TABLE control (
    gseq   INTEGER PRIMARY KEY AUTOINCREMENT,
    thread TEXT NOT NULL,
    seq    INTEGER NOT NULL,
    UNIQUE (thread, seq)
);
CREATE TABLE blobs (
    hash  TEXT PRIMARY KEY,
    bytes BLOB NOT NULL
);
CREATE TABLE pending_prompts (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    thread    TEXT NOT NULL,
    prompt    TEXT NOT NULL,
    from_     TEXT NOT NULL,
    routed_by TEXT,
    source    TEXT NOT NULL,
    queued_at TEXT NOT NULL,
    said_after INTEGER,
    user_sent INTEGER
);
CREATE INDEX pending_prompts_thread ON pending_prompts (thread, id);
CREATE TABLE runner_acks (
    box    TEXT NOT NULL,
    thread TEXT NOT NULL,
    rseq   INTEGER NOT NULL,
    PRIMARY KEY (box, thread)
);
CREATE TRIGGER events_no_update BEFORE UPDATE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER events_no_delete BEFORE DELETE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER control_no_update BEFORE UPDATE ON control
BEGIN SELECT RAISE(ABORT, 'control is append-only'); END;
CREATE TRIGGER control_no_delete BEFORE DELETE ON control
BEGIN SELECT RAISE(ABORT, 'control is append-only'); END;
"#;

/// Opens a connection with the hub's pragmas (WAL, busy timeout) without touching the schema.
pub fn connect(path: &Path) -> anyhow::Result<Connection> {
    let conn =
        Connection::open(path).with_context(|| format!("opening database {}", path.display()))?;
    conn.busy_timeout(Duration::from_secs(5))?;
    // Room for every statement the writer prepares cached (its commits' and its lookups'):
    // the default of 16 would evict the ones each commit runs.
    conn.set_prepared_statement_cache_capacity(64);
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(conn)
}

/// [`connect`] to a database that must exist: one that does not is an error, never made
/// (a workspace's that `twr ws rm` removed meanwhile).
pub fn connect_existing(path: &Path) -> anyhow::Result<Connection> {
    use rusqlite::OpenFlags;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)
        .with_context(|| format!("opening database {}", path.display()))?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.set_prepared_statement_cache_capacity(64);
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    Ok(conn)
}

/// A connection to a database that must exist, as it is: no pragma that writes (not even the
/// journal mode), for a look at its schema before anything else opens it
/// ([`connect_existing`] sets WAL, which rewrites a database not in WAL mode).
pub fn connect_as_is(path: &Path) -> anyhow::Result<Connection> {
    use rusqlite::OpenFlags;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)
        .with_context(|| format!("opening database {}", path.display()))?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(conn)
}

// The predicate must match TURN_HAS_PHASE exactly for SQLite to use the partial index.
macro_rules! codex_phase_row {
    () => {
        "kind = 'agent.text' AND CASE WHEN json_valid(data)
            THEN json_type(data, '$.ext.codex.phase') != 'null' END"
    };
}

pub(crate) const PHASE_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_codex_phase_turn ON events (thread, turn) WHERE ",
    codex_phase_row!(),
    ";"
);

// Keep the index expressions identical to the item-final page predicate.
macro_rules! codex_item_key {
    () => {
        "CASE WHEN json_valid(data) THEN json_extract(data, '$.ext.codex.item') END"
    };
}

macro_rules! final_text_row {
    () => {
        "kind = 'agent.text' AND CASE WHEN json_valid(data)
            THEN json_extract(data, '$.final') = 1 END"
    };
}

pub(crate) const ITEM_FINAL_INDEX: &str = concat!(
    "CREATE INDEX IF NOT EXISTS events_item_final ON events (thread, turn, ",
    codex_item_key!(),
    ", seq) WHERE ",
    final_text_row!(),
    ";"
);

pub(crate) fn build_item_final_index(path: &Path) -> anyhow::Result<()> {
    build_optional_index(
        path,
        "events_item_final",
        ITEM_FINAL_INDEX,
        None,
        INDEX_BUILD_BUDGET,
    )
}

const INDEX_BUILD_BUDGET: Duration = Duration::from_secs(1);
const INDEX_BUILD_RETRY: Duration = Duration::from_secs(24 * 60 * 60);

/// Builds the optional phase index on a separate connection once the hub is serving.
pub(crate) fn build_phase_index(path: &Path) -> anyhow::Result<()> {
    build_optional_index(
        path,
        "events_codex_phase_turn",
        PHASE_INDEX,
        Some(codex_phase_row!()),
        INDEX_BUILD_BUDGET,
    )
}

pub(crate) const KIND_TURN_INDEX: &str =
    "CREATE INDEX IF NOT EXISTS events_kind_turn ON events(kind, thread, turn);";

pub(crate) fn build_archive_kind_turn_index(path: &Path) -> anyhow::Result<()> {
    build_optional_index(
        path,
        "events_kind_turn",
        KIND_TURN_INDEX,
        None,
        INDEX_BUILD_BUDGET,
    )
}

/// Retry transient SQLite contention here, where builds already run off the serving path.
fn build_optional_index(
    path: &Path,
    name: &str,
    create: &str,
    predicate: Option<&str>,
    budget: Duration,
) -> anyhow::Result<()> {
    for delay in [50, 100, 200, 400] {
        let result = try_build_optional_index(path, name, create, predicate, budget);
        if !matches!(
            result
                .as_ref()
                .err()
                .and_then(|error| error.downcast_ref::<rusqlite::Error>())
                .and_then(rusqlite::Error::sqlite_error_code),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        ) {
            return result;
        }
        std::thread::sleep(Duration::from_millis(delay));
    }
    try_build_optional_index(path, name, create, predicate, budget)
}

/// The writer lock is held for a bounded build. Persist a backoff only when the
/// progress handler interrupts the build for exceeding that budget.
fn try_build_optional_index(
    path: &Path,
    name: &str,
    create: &str,
    predicate: Option<&str>,
    budget: Duration,
) -> anyhow::Result<()> {
    let mut conn = connect_as_is(path)?;
    conn.busy_timeout(Duration::from_millis(100))?;
    let old: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type = 'index' AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .optional()?;
    if old
        .as_ref()
        .is_some_and(|sql| predicate.is_none_or(|predicate| sql.contains(predicate)))
    {
        return Ok(());
    }
    let mut marker = path.as_os_str().to_os_string();
    marker.push(format!(".{name}.retry"));
    let marker = std::path::PathBuf::from(marker);
    if std::fs::metadata(&marker)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < INDEX_BUILD_RETRY)
    {
        return Ok(());
    }

    let until = std::time::Instant::now() + budget;
    conn.progress_handler(1000, Some(move || std::time::Instant::now() >= until))?;
    let result = (|| -> rusqlite::Result<()> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if old.is_some() {
            // Keep the old index intact if the replacement is interrupted.
            tx.execute_batch(&format!("DROP INDEX IF EXISTS {name};"))?;
        }
        tx.execute_batch(create)?;
        tx.commit()
    })();

    if let Err(error) = result {
        if error.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
            if let Err(marker_error) = std::fs::File::create(&marker) {
                tracing::debug!(%marker_error, path = %marker.display(), "could not record index build backoff");
            }
        }
        return Err(error.into());
    }
    let _ = std::fs::remove_file(marker);
    Ok(())
}

/// Creates or checks the schema.
fn migrate(conn: &mut Connection) -> anyhow::Result<()> {
    let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    check_version(version, ACCOUNTS_SCHEMA_VERSION)?;
    // (10 has 9's tables: only its account data is new.)
    if version >= SCHEMA_VERSION {
        conn.execute_batch("CREATE INDEX IF NOT EXISTS events_thread_id ON events (thread, id);")?;
        // A database a development build of schema 9 made before agent events could be
        // deleted: its trigger is replaced. One a development build of accounts raised from 8
        // to 9 when 9 marked account data has no `checkpoints`: it gets 9's tables.
        let old: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'trigger'
             AND name = 'events_no_delete')",
            [],
            |r| r.get(0),
        )?;
        let checkpoints: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table'
             AND name = 'checkpoints')",
            [],
            |r| r.get(0),
        )?;
        if old || !checkpoints {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(&format!("{SCHEMA_9} {SCHEMA_9_PRUNE}"))?;
            tx.commit()?;
        }
        conn.execute_batch(RUNNER_BOXES)?;
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if version == 0 {
        tx.execute_batch(SCHEMA)?;
        tx.execute_batch(PHASE_INDEX)?;
        tx.execute_batch(ITEM_FINAL_INDEX)?;
    }
    // 1 → 2: `pending_prompts.said_after`. Rows queued before it stay NULL: their turns carry
    // no `said_after`, so the relay guard refuses to relay in them (fail-closed).
    if version == 1 {
        tx.execute_batch("ALTER TABLE pending_prompts ADD COLUMN said_after INTEGER;")?;
    }
    // → 3: `remote_outbox`.
    if version < 3 {
        tx.execute_batch(REMOTE_OUTBOX)?;
    }
    // → 4: `stop_requests`, `spawn_intents`, the kind index.
    tx.execute_batch(SCHEMA_4)?;
    // → 5: `attach_processes`.
    tx.execute_batch(SCHEMA_5)?;
    tx.execute_batch(SCHEMA_6)?;
    // → 7: no table; events a twr before it cannot decode (see the module docs).
    // → 8: `pending_prompts.user_sent`. Rows queued before it stay NULL: none of them
    // releases a crash's hold at the next start (the user sends again).
    if version != 0 && version < 8 {
        tx.execute_batch("ALTER TABLE pending_prompts ADD COLUMN user_sent INTEGER;")?;
    }
    // → 9: `checkpoints`; agent events may be deleted.
    if version < 9 {
        tx.execute_batch(SCHEMA_9)?;
        tx.execute_batch(SCHEMA_9_PRUNE)?;
    }
    tx.execute_batch(RUNNER_BOXES)?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}

/// Kinds that end a runtime's life in the log: they retire its stop request and spawn intent.
const CLOSING_KINDS: [&str; 4] = [
    "thread.stopped",
    "thread.crashed",
    "thread.parked",
    "thread.attached",
];

/// Kinds that begin or end an attach: they retire the attach's recorded process.
const ATTACH_KINDS: [&str; 2] = ["thread.attached", "thread.detached"];

/// The interactive process of an attach (`attach_processes`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachProcess {
    /// Its pid.
    pub pid: u32,
    /// Its start time ([`twr_runner::reap::process_start_time`]: on Linux clock ticks after
    /// boot, `/proc/<pid>/stat` field 22; on macOS seconds since the Unix epoch, from `ps`).
    pub start_time: u64,
    /// Its [`twr_runner::reap::ATTACH_ENV`] value.
    pub marker: String,
    /// The directory the attach works in on the thread's box.
    pub dir: Option<String>,
}

/// A prompt waiting to be dispatched as a turn.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingPrompt {
    /// Queue row id (dispatch order).
    pub id: i64,
    /// Thread id.
    pub thread: String,
    /// Prompt text.
    pub prompt: String,
    /// Who sent it.
    pub from: TurnFrom,
    /// Routing decision event id, if any.
    pub routed_by: Option<String>,
    /// Who queued it (becomes the `turn.started` source).
    pub source: Source,
    /// The control head when it was queued (`None` for rows from schema 1).
    pub said_after: Option<u64>,
}

/// A queued prompt as `thread.queue` lists it ([`Store::pending_list`]).
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedPrompt {
    /// Its row id: the message's ref, and its place in the queue.
    pub id: i64,
    /// The prompt.
    pub prompt: String,
    /// Who sent it.
    pub from: TurnFrom,
    /// Who queued it.
    pub source: Source,
    /// When (RFC 3339).
    pub queued_at: String,
    /// Marked as a send of the user's (`user_sent`).
    pub user_sent: bool,
}

/// The writer side of the database. The hub owns exactly one.
#[derive(Debug)]
pub struct Store {
    conn: Connection,
    /// Syncs the write-ahead log ([`Store::sync`]), also from outside the hub's lock.
    wal: WalSync,
}

/// What [`Store::sync`] does, apart from the [`Store`]: syncing the write-ahead log needs no
/// connection, so a runner connection syncs the frames it committed without holding the
/// hub's lock (`hub::runners`). Cheap to clone.
#[derive(Debug, Clone)]
pub struct WalSync {
    /// The database's write-ahead log (`None`: an in-memory database, nothing to sync).
    wal: Option<String>,
    /// Successful syncs (for tests: what was made durable when).
    syncs: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl WalSync {
    fn of(conn: &Connection) -> WalSync {
        WalSync {
            wal: conn
                .path()
                .filter(|p| !p.is_empty())
                .map(|db| format!("{db}-wal")),
            syncs: Default::default(),
        }
    }

    /// One that syncs nothing (for tests without a database).
    #[cfg(test)]
    pub fn none() -> WalSync {
        WalSync {
            wal: None,
            syncs: Default::default(),
        }
    }

    /// [`Store::sync`]. Every commit made before the call is durable once it returns: SQLite
    /// writes a commit to the log file before the commit returns, a checkpoint syncs the log
    /// before it copies it into the database and the database after, and syncing the file
    /// through any descriptor makes its writes durable. Needs no lock: commits made meanwhile
    /// are synced too, or not, and were not asked about.
    pub fn sync(&self) -> anyhow::Result<()> {
        let Some(wal) = &self.wal else {
            return Ok(());
        };
        match std::fs::File::open(wal) {
            Ok(f) => f.sync_all().with_context(|| format!("syncing {wal}"))?,
            // No log: everything is in the database file, synced by the checkpoint that
            // emptied it.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(anyhow::Error::new(e).context(format!("opening {wal}"))),
        }
        self.syncs
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
}

/// Extra writes committed together with an appended event.
#[derive(Debug, Default)]
pub struct AppendExtras<'a> {
    /// Blobs to store (`(ref, bytes)`), idempotent.
    pub blobs: &'a [(String, Vec<u8>)],
    /// Pending prompt row to remove (dispatch).
    pub dequeue: Option<i64>,
}

/// A prompt queued by [`Store::append_batch`] in the same transaction as the batch's events.
#[derive(Debug, Clone, PartialEq)]
pub struct NewPrompt {
    /// Thread id.
    pub thread: String,
    /// Prompt text.
    pub prompt: String,
    /// Who sent it.
    pub from: TurnFrom,
    /// Routing decision event id, if any (may be an event of the same batch).
    pub routed_by: Option<String>,
    /// Who queued it (becomes the `turn.started` source).
    pub source: Source,
    /// The control head when it arrived; `None`: the head after the batch's own events (what
    /// [`Store::enqueue_prompt`] would get right after those events were appended one by one).
    pub said_after: Option<u64>,
    /// The user's own send (`pending_prompts.user_sent`, the head after the batch's events):
    /// what releases a queue a crash held.
    pub user_send: bool,
}

/// Several appends committed as one transaction ([`Store::append_batch`]): a logical operation
/// that must not be half-recorded (a crash or write failure between its parts would lose
/// work that no recovery can rebuild from the log).
#[derive(Debug, Default)]
pub struct AppendBatch<'a> {
    /// Events in append order, each with whether it gets a control row.
    pub events: Vec<(&'a Event, bool)>,
    /// Each event's `data` as the JSON text to store, in the same order, when the caller made
    /// it already (the hub's writer, `blob::cap_for_log`); empty: written here from the events.
    pub data: &'a [String],
    /// Blobs to store (`(ref, bytes)`), idempotent.
    pub blobs: &'a [(String, Vec<u8>)],
    /// Pending prompt row to remove (dispatch).
    pub dequeue: Option<i64>,
    /// More pending prompt rows to remove, each recorded `prompt.withdrawn` by an event of the
    /// batch: a loop's prompts still queued when it ends (`hub::loops::driver`).
    pub withdraw: &'a [i64],
    /// Prompts to queue, after the events.
    pub enqueue: Vec<NewPrompt>,
    /// A runner frame this batch commits: its watermark is raised in the same transaction.
    pub runner_ack: Option<&'a RunnerAck>,
    /// Commit a runner frame without syncing it to disk: the caller syncs a batch of such
    /// frames at once ([`Store::sync`]) before acknowledging any of them.
    pub defer_sync: bool,
    /// Commands for remote boxes this batch implies (`remote_outbox`).
    pub remote_cmds: &'a [RemoteCmd],
    /// Recorded commands (`(box, cmd_id)`) this batch retires (`remote_outbox`): an expired
    /// command goes with the event that ends its turn.
    pub remote_done: &'a [(String, String)],
    /// Threads whose runtime this batch asks to stop (`stop_requests`): a `thread.stop`
    /// (with [`AppendBatch::drop_queues`]), a settings restart, or a remote command that failed
    /// or expired and left the runtime in a state no later command can repair (`hub::runners`).
    pub stop_requests: &'a [String],
    /// Threads whose queued prompts this batch drops (before its events and queued prompts):
    /// a `thread.stop`.
    pub drop_queues: &'a [String],
}

/// A command for a remote box, recorded until the box answers it (`remote_outbox`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCmd {
    /// Box.
    pub box_name: String,
    /// Command id (the runner deduplicates by it).
    pub cmd_id: String,
    /// Thread it acts on.
    pub thread: String,
    /// The thread's open turn when it was issued (it no longer applies once another turn is
    /// open or none is).
    pub turn: Option<u64>,
    /// The operation (`twr_core::runner::Op` as JSON).
    pub op: String,
}

/// A box's generation (`runner_boxes`, see the module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerBox {
    /// The generation ([`twr_core::runner::SpoolStamp`]).
    pub generation: String,
    /// The hub forgot the box's watermarks and no runner has taken this generation since.
    pub forgotten: bool,
}

/// A committed runner frame: `rseq` of `thread` from box `box_name` (see `runner_acks`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerAck {
    /// Box.
    pub box_name: String,
    /// Thread.
    pub thread: String,
    /// Runner sequence number.
    pub rseq: u64,
}

/// What [`Store::append_batch`] committed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchCommit {
    /// The control gseq of each event (`None` for non-control events), in batch order.
    pub gseqs: Vec<Option<u64>>,
    /// Queue row id of each queued prompt, in batch order.
    pub queued: Vec<i64>,
    /// Queued prompts dropped ([`AppendBatch::drop_queues`]).
    pub dropped: usize,
}

impl Store {
    /// Opens (creating if needed) the database at `path`.
    ///
    /// The log holds every prompt, transcript and answer, so it is private to its owner
    /// whatever the umask: the directory is made 0700 ([`twr_core::paths::ensure_private_dir`])
    /// and the database is created 0600 before SQLite opens it (SQLite gives the `-wal` and
    /// `-shm` files it creates the database file's mode). Existing files others can read are
    /// restricted.
    pub fn open(path: &Path) -> anyhow::Result<Store> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            twr_core::paths::ensure_private_dir(dir)?;
        }
        create_private(path)?;
        let mut conn = connect(path)?;
        migrate(&mut conn)?;
        restrict_db_files(path)?;
        Ok(Store {
            wal: WalSync::of(&conn),
            conn,
        })
    }

    /// Another connection to the database at `path`, which a [`Store::open`] created and
    /// migrated already: for a replay in the background that writes nothing but a checkpoint
    /// (`hub::checkpoint`).
    pub fn open_existing(path: &Path) -> anyhow::Result<Store> {
        // Never made here: a log gone meanwhile (its workspace removed) stays gone.
        let conn = connect_existing(path)?;
        Ok(Store {
            wal: WalSync::of(&conn),
            conn,
        })
    }

    /// Raises the schema version to [`ACCOUNTS_SCHEMA_VERSION`] if it is not there: for a
    /// database whose account data was recorded before the fence (the hub's replay finds it,
    /// [`account_dependent`]). Appends raise it themselves.
    pub fn fence_accounts(&mut self) -> anyhow::Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        fence_accounts(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// The schema version recorded in the database (`PRAGMA user_version`).
    pub fn schema_version(&self) -> anyhow::Result<i32> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    /// The underlying connection (reads).
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Appends `ev` (and its control row when `control`), plus `extras`, in one transaction.
    /// Returns the control stream gseq, if any.
    pub fn append(
        &mut self,
        ev: &Event,
        control: bool,
        extras: AppendExtras<'_>,
    ) -> anyhow::Result<Option<u64>> {
        let commit = self.append_batch(AppendBatch {
            events: vec![(ev, control)],
            data: &[],
            blobs: extras.blobs,
            dequeue: extras.dequeue,
            withdraw: &[],
            enqueue: Vec::new(),
            runner_ack: None,
            defer_sync: false,
            remote_cmds: &[],
            remote_done: &[],
            stop_requests: &[],
            drop_queues: &[],
        })?;
        Ok(commit.gseqs.into_iter().next().flatten())
    }

    /// Commits `batch` in one transaction: its blobs, the dequeued prompt, every event (with
    /// its control row) in order, then the queued prompts. Either all of it is recorded or
    /// none of it.
    pub fn append_batch(&mut self, batch: AppendBatch<'_>) -> anyhow::Result<BatchCommit> {
        let written;
        let data: &[String] = if batch.data.is_empty() {
            written = batch
                .events
                .iter()
                .map(|(ev, _)| Ok(serde_json::to_string(&ev.body.data()?)?))
                .collect::<anyhow::Result<Vec<String>>>()?;
            &written
        } else if batch.data.len() == batch.events.len() {
            batch.data
        } else {
            bail!(
                "{} events with {} data texts",
                batch.events.len(),
                batch.data.len()
            );
        };
        // A runner frame is acked once this commits, and the runner then deletes it: that
        // commit must survive a power loss too, not only a crash of the hub (unless the caller
        // syncs a batch of frames before acking them, `defer_sync`).
        let durable = batch.runner_ack.is_some() && !batch.defer_sync;
        if durable {
            self.conn.pragma_update(None, "synchronous", "FULL")?;
        }
        let r = Self::commit_batch(&mut self.conn, batch, data);
        if durable {
            if let Err(e) = self.conn.pragma_update(None, "synchronous", "NORMAL") {
                tracing::warn!(error = %e, "cannot restore synchronous = NORMAL");
            }
        }
        r
    }

    fn commit_batch(
        conn: &mut Connection,
        batch: AppendBatch<'_>,
        data: &[String],
    ) -> anyhow::Result<BatchCommit> {
        // Take the WAL writer lock before reading (the account fence or control head).
        // A background index commit can invalidate a deferred transaction's snapshot,
        // and SQLite cannot wait out SQLITE_BUSY_SNAPSHOT.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Every statement here runs on most commits: prepared once per connection.
        let exec = |sql: &str, p: &[&dyn rusqlite::ToSql]| tx.prepare_cached(sql)?.execute(p);
        for (r, bytes) in batch.blobs {
            exec(
                "INSERT OR IGNORE INTO blobs (hash, bytes) VALUES (?1, ?2)",
                params![r, bytes],
            )?;
        }
        if let Some(id) = batch.dequeue {
            let n = exec("DELETE FROM pending_prompts WHERE id = ?1", params![id])?;
            if n != 1 {
                bail!("pending prompt {id} is gone");
            }
        }
        for id in batch.withdraw {
            let n = exec("DELETE FROM pending_prompts WHERE id = ?1", params![id])?;
            if n != 1 {
                bail!("pending prompt {id} is gone");
            }
        }
        // Account data raises the schema version before it is written, in the same
        // transaction (the module docs).
        if batch.events.iter().any(|(ev, _)| account_dependent(ev)) {
            fence_accounts(&tx)?;
        }
        let mut out = BatchCommit::default();
        for thread in batch.drop_queues {
            out.dropped += exec(
                "DELETE FROM pending_prompts WHERE thread = ?1",
                params![thread],
            )?;
        }
        for ((ev, control), data) in batch.events.iter().zip(data) {
            exec(
                "INSERT INTO events (thread, seq, id, v, ts, turn, source, kind, data, raw)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    ev.thread,
                    to_i64(ev.seq)?,
                    ev.id,
                    ev.v,
                    ev.ts.to_rfc3339_opts(SecondsFormat::Millis, true),
                    ev.turn.map(to_i64).transpose()?,
                    ev.source.to_string(),
                    ev.kind(),
                    data,
                    ev.raw,
                ],
            )?;
            let gseq = if *control {
                exec(
                    "INSERT INTO control (thread, seq) VALUES (?1, ?2)",
                    params![ev.thread, to_i64(ev.seq)?],
                )?;
                Some(tx.last_insert_rowid() as u64)
            } else {
                None
            };
            out.gseqs.push(gseq);
            if CLOSING_KINDS.contains(&ev.kind()) {
                exec(
                    "DELETE FROM stop_requests WHERE thread = ?1",
                    params![ev.thread],
                )?;
                exec(
                    "DELETE FROM spawn_intents WHERE thread = ?1",
                    params![ev.thread],
                )?;
            }
            if ATTACH_KINDS.contains(&ev.kind()) {
                exec(
                    "DELETE FROM attach_processes WHERE thread = ?1",
                    params![ev.thread],
                )?;
            }
        }
        for p in &batch.enqueue {
            let head = control_head(&tx)?;
            out.queued
                .push(insert_prompt(&tx, p, p.said_after.unwrap_or(head), head)?);
        }
        if let Some(a) = batch.runner_ack {
            exec(
                "INSERT INTO runner_acks (box, thread, rseq) VALUES (?1, ?2, ?3)
                 ON CONFLICT(box, thread) DO UPDATE SET rseq = MAX(rseq, excluded.rseq)",
                params![a.box_name, a.thread, to_i64(a.rseq)?],
            )?;
        }
        if !batch.remote_cmds.is_empty() {
            let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
            for c in batch.remote_cmds {
                exec(
                    "INSERT OR IGNORE INTO remote_outbox (box, cmd_id, thread, turn, op, created)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        c.box_name,
                        c.cmd_id,
                        c.thread,
                        c.turn.map(to_i64).transpose()?,
                        c.op,
                        now
                    ],
                )?;
            }
        }
        for (box_name, cmd_id) in batch.remote_done {
            exec(
                "DELETE FROM remote_outbox WHERE box = ?1 AND cmd_id = ?2",
                params![box_name, cmd_id],
            )?;
        }
        for thread in batch.stop_requests {
            exec(
                "INSERT OR REPLACE INTO stop_requests (thread, ts) VALUES (?1, ?2)",
                params![
                    thread,
                    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
                ],
            )?;
        }
        tx.commit()?;
        Ok(out)
    }

    /// Makes every transaction committed so far survive a power loss, as `synchronous = FULL`
    /// does for each commit: syncs the write-ahead log, where commits made with `synchronous =
    /// NORMAL` wait until a checkpoint (which syncs what it moves into the database itself).
    /// For runner frames committed with [`AppendBatch::defer_sync`]: one sync covers them all,
    /// and only then are they acknowledged. SQLite writes a commit to the log file before the
    /// commit returns; syncing the file through any descriptor makes those writes durable.
    pub fn sync(&self) -> anyhow::Result<()> {
        self.wal.sync()
    }

    /// [`Store::sync`] for use without the store, or the lock that guards it.
    pub fn wal_sync(&self) -> WalSync {
        self.wal.clone()
    }

    /// How many [`Store::sync`] (and [`WalSync::sync`]) calls succeeded so far.
    pub fn sync_count(&self) -> u64 {
        self.wal.syncs.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The committed watermark of `thread` from box `box_name` (0: nothing yet).
    pub fn runner_ack(&self, box_name: &str, thread: &str) -> anyhow::Result<u64> {
        let n: Option<i64> = self
            .conn
            .query_row(
                "SELECT rseq FROM runner_acks WHERE box = ?1 AND thread = ?2",
                params![box_name, thread],
                |r| r.get(0),
            )
            .optional()?;
        Ok(n.map_or(0, |n| n as u64))
    }

    /// The commands box `box_name` still has to get (`remote_outbox`), in the order they were
    /// issued.
    pub fn remote_cmds(&self, box_name: &str) -> anyhow::Result<Vec<RemoteCmd>> {
        let mut st = self.conn.prepare(
            "SELECT box, cmd_id, thread, turn, op FROM remote_outbox WHERE box = ?1 ORDER BY id",
        )?;
        let rows = st.query_map([box_name], |r| {
            Ok(RemoteCmd {
                box_name: r.get(0)?,
                cmd_id: r.get(1)?,
                thread: r.get(2)?,
                turn: r.get::<_, Option<i64>>(3)?.map(|t| t as u64),
                op: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Forgets command `cmd_id` of box `box_name` (answered, or no longer applies). Returns
    /// whether it was recorded.
    pub fn remote_cmd_done(&self, box_name: &str, cmd_id: &str) -> anyhow::Result<bool> {
        let n = self.conn.execute(
            "DELETE FROM remote_outbox WHERE box = ?1 AND cmd_id = ?2",
            params![box_name, cmd_id],
        )?;
        Ok(n > 0)
    }

    /// Whether `thread` has a recorded `respond` (`remote_outbox`) its box has not answered.
    pub fn unanswered_respond(&self, thread: &str) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM remote_outbox
             WHERE thread = ?1 AND substr(cmd_id, 1, 8) = 'respond:')",
            params![thread],
            |r| r.get(0),
        )?)
    }

    /// Command `cmd_id` of box `box_name`, while it is recorded.
    pub fn remote_cmd(&self, box_name: &str, cmd_id: &str) -> anyhow::Result<Option<RemoteCmd>> {
        Ok(self
            .conn
            .query_row(
                "SELECT box, cmd_id, thread, turn, op FROM remote_outbox
                 WHERE box = ?1 AND cmd_id = ?2",
                params![box_name, cmd_id],
                |r| {
                    Ok(RemoteCmd {
                        box_name: r.get(0)?,
                        cmd_id: r.get(1)?,
                        thread: r.get(2)?,
                        turn: r.get::<_, Option<i64>>(3)?.map(|t| t as u64),
                        op: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// Whether `thread`'s runtime recorded anything in turn `turn` (it got the turn's prompt).
    pub fn turn_has_runtime_events(&self, thread: &str, turn: u64) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM events
             WHERE thread = ?1 AND turn = ?2 AND source LIKE 'adapter:%')",
            params![thread, to_i64(turn)?],
            |r| r.get(0),
        )?)
    }

    /// The commands of box `box_name` recorded before `cutoff` (see [`OUTBOX_RETENTION`]), in
    /// the order they were issued. Read only: each is retired with what its expiry records
    /// ([`AppendBatch::remote_done`], or [`Store::remote_cmd_done`] when that is nothing).
    pub fn expired_remote_cmds(
        &self,
        box_name: &str,
        cutoff: DateTime<Utc>,
    ) -> anyhow::Result<Vec<RemoteCmd>> {
        let cutoff = cutoff.to_rfc3339_opts(SecondsFormat::Millis, true);
        let mut st = self.conn.prepare(
            "SELECT box, cmd_id, thread, turn, op FROM remote_outbox
             WHERE box = ?1 AND created < ?2 ORDER BY id",
        )?;
        let rows = st.query_map(params![box_name, cutoff], |r| {
            Ok(RemoteCmd {
                box_name: r.get(0)?,
                cmd_id: r.get(1)?,
                thread: r.get(2)?,
                turn: r.get::<_, Option<i64>>(3)?.map(|t| t as u64),
                op: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Threads with a stop request whose closing sequence is not recorded yet.
    pub fn stop_requests(&self) -> anyhow::Result<Vec<String>> {
        let mut st = self
            .conn
            .prepare("SELECT thread FROM stop_requests ORDER BY thread")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Records that a local runtime of `thread` is being started by a hub whose own process
    /// started at `min_start` (see `spawn_intents`).
    pub fn add_spawn_intent(&mut self, thread: &str, min_start: u64) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO spawn_intents (thread, min_start, ts) VALUES (?1, ?2, ?3)",
            params![
                thread,
                to_i64(min_start)?,
                Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
            ],
        )?;
        Ok(())
    }

    /// Forgets `thread`'s spawn intent.
    pub fn clear_spawn_intent(&mut self, thread: &str) -> anyhow::Result<()> {
        self.conn.execute(
            "DELETE FROM spawn_intents WHERE thread = ?1",
            params![thread],
        )?;
        Ok(())
    }

    /// Every spawn intent: `(thread, min_start)`.
    pub fn spawn_intents(&self) -> anyhow::Result<Vec<(String, u64)>> {
        let mut st = self
            .conn
            .prepare("SELECT thread, min_start FROM spawn_intents ORDER BY thread")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Records the interactive process of `thread`'s attach (see `attach_processes`).
    pub fn set_attach_process(&mut self, thread: &str, p: &AttachProcess) -> anyhow::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO attach_processes (thread, pid, start_time, marker, dir, ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                thread,
                i64::from(p.pid),
                to_i64(p.start_time)?,
                p.marker,
                p.dir,
                Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
            ],
        )?;
        Ok(())
    }

    /// The recorded interactive process of `thread`'s attach, if any.
    pub fn attach_process(&self, thread: &str) -> anyhow::Result<Option<AttachProcess>> {
        Ok(self
            .conn
            .query_row(
                "SELECT pid, start_time, marker, dir FROM attach_processes WHERE thread = ?1",
                params![thread],
                |r| {
                    Ok(AttachProcess {
                        pid: u32::try_from(r.get::<_, i64>(0)?).unwrap_or(0),
                        start_time: r.get::<_, i64>(1)?.max(0) as u64,
                        marker: r.get(2)?,
                        dir: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    /// Every committed watermark of box `box_name`, by thread.
    pub fn runner_watermarks(
        &self,
        box_name: &str,
    ) -> anyhow::Result<std::collections::BTreeMap<String, u64>> {
        let mut st = self
            .conn
            .prepare("SELECT thread, rseq FROM runner_acks WHERE box = ?1")?;
        let rows = st.query_map([box_name], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Forgets every box's watermark of `thread` (it can never run again: its trash item is
    /// purged). Returns how many there were.
    pub fn forget_runner_acks(&self, thread: &str) -> anyhow::Result<usize> {
        Ok(self
            .conn
            .execute("DELETE FROM runner_acks WHERE thread = ?1", [thread])?)
    }

    /// Every committed watermark's `(box, thread)`.
    pub fn runner_ack_keys(&self) -> anyhow::Result<Vec<(String, String)>> {
        let mut st = self.conn.prepare("SELECT box, thread FROM runner_acks")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Forgets the watermarks of `keys` (`(box, thread)`), in one transaction. Returns how
    /// many there were.
    pub fn forget_runner_acks_of(&mut self, keys: &[(String, String)]) -> anyhow::Result<usize> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut n = 0;
        {
            let mut st = tx.prepare("DELETE FROM runner_acks WHERE box = ?1 AND thread = ?2")?;
            for (b, t) in keys {
                n += st.execute(params![b, t])?;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    /// Box `box_name`'s generation (`runner_boxes`), made now when it has none (`fresh`, a
    /// new random one: [`twr_core::runner::new_generation`]), and whether it is `forgotten`.
    pub fn runner_box(
        &self,
        box_name: &str,
        fresh: impl FnOnce() -> anyhow::Result<String>,
    ) -> anyhow::Result<RunnerBox> {
        if let Some(b) = self.runner_box_of(box_name)? {
            return Ok(b);
        }
        let generation = fresh()?;
        self.conn.execute(
            "INSERT INTO runner_boxes (box, generation, forgotten) VALUES (?1, ?2, 0)",
            params![box_name, generation],
        )?;
        Ok(RunnerBox {
            generation,
            forgotten: false,
        })
    }

    /// Box `box_name`'s generation, when it has one.
    pub fn runner_box_of(&self, box_name: &str) -> anyhow::Result<Option<RunnerBox>> {
        Ok(self
            .conn
            .query_row(
                "SELECT generation, forgotten FROM runner_boxes WHERE box = ?1",
                [box_name],
                |r| {
                    Ok(RunnerBox {
                        generation: r.get(0)?,
                        forgotten: r.get::<_, i64>(1)? != 0,
                    })
                },
            )
            .optional()?)
    }

    /// Every box the hub keeps a generation of, with it.
    pub fn runner_boxes(&self) -> anyhow::Result<Vec<(String, RunnerBox)>> {
        let mut st = self
            .conn
            .prepare("SELECT box, generation, forgotten FROM runner_boxes ORDER BY box")?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                RunnerBox {
                    generation: r.get(1)?,
                    forgotten: r.get::<_, i64>(2)? != 0,
                },
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Forgets box `box_name` (it was removed): every watermark of it goes and it gets
    /// generation `generation` with `forgotten` set, in one transaction (see the module docs).
    /// Returns how many watermarks there were.
    pub fn forget_runner_box(&mut self, box_name: &str, generation: &str) -> anyhow::Result<usize> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let n = tx.execute("DELETE FROM runner_acks WHERE box = ?1", [box_name])?;
        tx.execute(
            "INSERT INTO runner_boxes (box, generation, forgotten) VALUES (?1, ?2, 1)
             ON CONFLICT(box) DO UPDATE SET generation = excluded.generation, forgotten = 1",
            params![box_name, generation],
        )?;
        tx.commit()?;
        Ok(n)
    }

    /// A runner of box `box_name` took generation `generation`: when that is the box's, it is
    /// no longer `forgotten`. Returns whether it was.
    pub fn confirm_runner_box(&self, box_name: &str, generation: &str) -> anyhow::Result<bool> {
        Ok(self.conn.execute(
            "UPDATE runner_boxes SET forgotten = 0
             WHERE box = ?1 AND generation = ?2 AND forgotten != 0",
            params![box_name, generation],
        )? > 0)
    }

    /// Every event in append order.
    pub fn load_all(&self) -> anyhow::Result<Vec<Event>> {
        let mut st = self
            .conn
            .prepare(&format!("SELECT {EVENT_COLS} FROM events ORDER BY rowid"))?;
        let rows = st.query_map([], row_to_raw)?;
        rows.map(|r| r?.into_event()).collect()
    }

    /// Every event in append order with its control gseq (`None` for non-control events).
    pub fn load_all_with_gseq(&self) -> anyhow::Result<Vec<(Event, Option<u64>)>> {
        load_with_gseq(&self.conn, None)
    }

    /// Highest control gseq (0 when empty).
    pub fn control_head(&self) -> anyhow::Result<u64> {
        control_head(&self.conn)
    }

    /// Queues a prompt that arrived when the control head was `said_after`; returns its row
    /// id.
    pub fn enqueue_prompt(
        &mut self,
        thread: &str,
        prompt: &str,
        from: TurnFrom,
        routed_by: Option<&str>,
        source: &Source,
        said_after: u64,
    ) -> anyhow::Result<i64> {
        let p = NewPrompt {
            thread: thread.to_string(),
            prompt: prompt.to_string(),
            from,
            routed_by: routed_by.map(str::to_string),
            source: source.clone(),
            said_after: Some(said_after),
            user_send: false,
        };
        let head = control_head(&self.conn)?;
        insert_prompt(&self.conn, &p, said_after, head)
    }

    /// Whether `thread` has a prompt the user sent queued at control head `gseq` or later
    /// (`pending_prompts.user_sent`: a job's wake, the orchestrator's send and rows from
    /// before schema 8 never count). Not `said_after`: `say` caps that at what the user had
    /// seen, which can be before the crash the send came after.
    pub fn user_sent_since(&self, thread: &str, gseq: u64) -> anyhow::Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pending_prompts WHERE thread = ?1 AND user_sent >= ?2)",
            params![thread, to_i64(gseq)?],
            |r| r.get(0),
        )?)
    }

    /// Whether queued prompt `id` is the user's own send ([`NewPrompt::user_send`]); false
    /// once it is no longer queued.
    pub fn is_user_send(&self, id: i64) -> anyhow::Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT user_sent IS NOT NULL FROM pending_prompts WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// The oldest queued prompt of `thread`.
    pub fn next_pending(&self, thread: &str) -> anyhow::Result<Option<PendingPrompt>> {
        self.conn
            .query_row(
                "SELECT id, thread, prompt, from_, routed_by, source, said_after FROM pending_prompts
                 WHERE thread = ?1 ORDER BY id LIMIT 1",
                params![thread],
                row_to_pending,
            )
            .optional()?
            .map(pending_from_row)
            .transpose()
    }

    /// Queued prompt `id` (a message's ref), while it is still queued.
    pub fn pending_prompt(&self, id: i64) -> anyhow::Result<Option<PendingPrompt>> {
        self.conn
            .query_row(
                "SELECT id, thread, prompt, from_, routed_by, source, said_after FROM pending_prompts
                 WHERE id = ?1",
                params![id],
                row_to_pending,
            )
            .optional()?
            .map(pending_from_row)
            .transpose()
    }

    /// The first `limit` queued prompts of `thread`, in the order they run (`thread.queue`).
    pub fn pending_list(&self, thread: &str, limit: usize) -> anyhow::Result<Vec<QueuedPrompt>> {
        let mut st = self.conn.prepare(
            "SELECT id, prompt, from_, source, queued_at, user_sent IS NOT NULL
             FROM pending_prompts WHERE thread = ?1 ORDER BY id LIMIT ?2",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = st.query_map(params![thread, limit], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, bool>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, prompt, from, source, queued_at, user_sent) = row?;
            out.push(QueuedPrompt {
                id,
                prompt,
                from: turn_from_parse(&from)?,
                source: Source::from_str(&source)?,
                queued_at,
                user_sent,
            });
        }
        Ok(out)
    }

    /// The newest queued prompt of `thread` that a user sent (a client of theirs, the row
    /// marked as their send: a gated send let go later holds reports agents wrote), wherever
    /// it is in the queue: what the TUI's `↑` takes back to edit.
    pub fn newest_user_pending(&self, thread: &str) -> anyhow::Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM pending_prompts WHERE thread = ?1 AND from_ = 'user'
                 AND source LIKE 'user:%' AND user_sent IS NOT NULL ORDER BY id DESC LIMIT 1",
                params![thread],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Records that the user asked for queued prompt `id` to run (`message.send_now` on a held
    /// queue), at control head `head`, as a send of theirs records it (`user_sent`): a hub
    /// started after a crash finds the hold released ([`Store::user_sent_since`]). The row's
    /// sender and authority (`from_`, `source`, `said_after`) stay as they were; a mark from
    /// an earlier send of the user's (before the crash that holds the queue) moves to `head`.
    /// Whether a row changed.
    pub fn mark_user_sent(&mut self, id: i64, head: u64) -> anyhow::Result<bool> {
        Ok(self.conn.execute(
            "UPDATE pending_prompts SET user_sent = ?2
             WHERE id = ?1 AND (user_sent IS NULL OR user_sent < ?2)",
            params![id, to_i64(head)?],
        )? > 0)
    }

    /// Number of queued prompts of `thread`.
    pub fn pending_count(&self, thread: &str) -> anyhow::Result<u64> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM pending_prompts WHERE thread = ?1",
            params![thread],
            |r| r.get(0),
        )?;
        Ok(n as u64)
    }

    /// Threads that have queued prompts.
    pub fn threads_with_pending(&self) -> anyhow::Result<Vec<String>> {
        let mut st = self
            .conn
            .prepare("SELECT DISTINCT thread FROM pending_prompts ORDER BY thread")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Drops every queued prompt of `thread`; returns how many.
    pub fn clear_pending(&mut self, thread: &str) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM pending_prompts WHERE thread = ?1",
            params![thread],
        )?)
    }
}

/// Inserts a `pending_prompts` row queued at control head `head`; returns its id.
fn insert_prompt(
    conn: &Connection,
    p: &NewPrompt,
    said_after: u64,
    head: u64,
) -> anyhow::Result<i64> {
    let user_sent = if p.user_send {
        Some(to_i64(head)?)
    } else {
        None
    };
    conn.execute(
        "INSERT INTO pending_prompts
             (thread, prompt, from_, routed_by, source, queued_at, said_after, user_sent)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            p.thread,
            p.prompt,
            turn_from_str(p.from),
            p.routed_by,
            p.source.to_string(),
            Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            to_i64(said_after)?,
            user_sent,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Creates `path` empty with mode 0600 if it does not exist (SQLite then initializes it).
pub(crate) fn create_private(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(anyhow!("creating {}: {e}", path.display())),
    }
}

/// Restricts the database and its `-wal` / `-shm` files to their owner (mode 0600).
pub(crate) fn restrict_db_files(path: &Path) -> anyhow::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let mut f = path.as_os_str().to_owned();
        f.push(suffix);
        let f = std::path::PathBuf::from(f);
        twr_core::paths::restrict_file(&f)
            .with_context(|| format!("restricting {}", f.display()))?;
    }
    Ok(())
}

fn to_i64(n: u64) -> anyhow::Result<i64> {
    i64::try_from(n).map_err(|_| anyhow!("{n} does not fit in SQLite INTEGER"))
}

fn turn_from_str(f: TurnFrom) -> &'static str {
    match f {
        TurnFrom::User => "user",
        TurnFrom::Orchestrator => "orchestrator",
        TurnFrom::Runtime => "runtime",
    }
}

type PendingRow = (
    i64,
    String,
    String,
    String,
    Option<String>,
    String,
    Option<i64>,
);

fn row_to_pending(r: &Row<'_>) -> rusqlite::Result<PendingRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
    ))
}

/// A `pending_prompts.from_` value.
fn turn_from_parse(from: &str) -> anyhow::Result<TurnFrom> {
    Ok(match from {
        "user" => TurnFrom::User,
        "orchestrator" => TurnFrom::Orchestrator,
        "runtime" => TurnFrom::Runtime,
        other => bail!("bad pending prompt sender {other:?}"),
    })
}

fn pending_from_row(
    (id, thread, prompt, from, routed_by, source, said_after): PendingRow,
) -> anyhow::Result<PendingPrompt> {
    let from = turn_from_parse(&from)?;
    Ok(PendingPrompt {
        id,
        thread,
        prompt,
        from,
        routed_by,
        source: Source::from_str(&source)?,
        said_after: said_after.and_then(|n| u64::try_from(n).ok()),
    })
}

/// The columns of an event row, in [`row_to_raw`]'s order (a macro, for `concat!`).
macro_rules! event_cols {
    () => {
        "thread, seq, id, v, ts, turn, source, kind, data, raw"
    };
}

const EVENT_COLS: &str = event_cols!();

/// An event row before parsing.
struct RawRow {
    thread: String,
    seq: i64,
    id: String,
    v: u32,
    ts: String,
    turn: Option<i64>,
    source: String,
    kind: String,
    data: String,
    raw: Option<String>,
}

fn row_to_raw(r: &Row<'_>) -> rusqlite::Result<RawRow> {
    Ok(RawRow {
        thread: r.get(0)?,
        seq: r.get(1)?,
        id: r.get(2)?,
        v: r.get(3)?,
        ts: r.get(4)?,
        turn: r.get(5)?,
        source: r.get(6)?,
        kind: r.get(7)?,
        data: r.get(8)?,
        raw: r.get(9)?,
    })
}

impl RawRow {
    fn into_event(self) -> anyhow::Result<Event> {
        let body = EventBody::from_kind_json(&self.kind, Some(&self.data))
            .with_context(|| format!("event {} ({}) data", self.id, self.kind))?;
        Ok(Event {
            v: self.v,
            seq: self.seq as u64,
            ts: DateTime::parse_from_rfc3339(&self.ts)?.with_timezone(&Utc),
            thread: self.thread,
            turn: self.turn.map(|t| t as u64),
            source: Source::from_str(&self.source)?,
            body,
            raw: self.raw,
            id: self.id,
        })
    }
}

/// Events of `thread` with `seq > since_seq`, oldest first, at most `limit`.
pub fn read_thread_events(
    conn: &Connection,
    thread: &str,
    since_seq: u64,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT {EVENT_COLS} FROM events WHERE thread = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3"
    ))?;
    let rows = st.query_map(
        params![thread, to_i64(since_seq)?, limit as i64],
        row_to_raw,
    )?;
    rows.map(|r| r?.into_event()).collect()
}

/// Newest searchable event candidates before an exclusive event-id cursor. ULIDs are
/// monotonic when recorded; a cursor covers every thread, including non-control output.
pub fn search_candidates(
    conn: &Connection,
    thread: Option<&str>,
    before: &str,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let sql = if thread.is_some() {
        SEARCH_THREAD
    } else {
        SEARCH_ALL
    };
    let mut st = conn.prepare_cached(sql)?;
    let rows = st.query_map(params![before, thread, limit as i64], row_to_raw)?;
    rows.map(|r| r?.into_event()).collect()
}

/// The searchable kinds and the filter that drops streamed text deltas. The `+` keeps the
/// planner off `events_kind_turn` for the kinds: walking that index reads every matching
/// row of the log (with its data) and sorts them all by id for a `LIMIT` of a few hundred,
/// where walking the id index backwards stops after the limit.
macro_rules! search_filter {
    () => {
        " AND +kind IN ('turn.started','agent.text','agent.tool_call','agent.tool_result',
                        'decision.made','conversation.update','report.ready')
         AND (kind != 'agent.text' OR coalesce(json_extract(data,'$.delta'),0) != 1
              OR json_extract(data,'$.final') = 1)
         ORDER BY id DESC LIMIT ?3"
    };
}

/// Search across every thread: walks the id index backwards from the cursor.
const SEARCH_ALL: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE id < ?1 AND ?2 IS NULL",
    search_filter!()
);

/// Search in one thread: walks `events_thread_id` backwards from the cursor.
const SEARCH_THREAD: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE id < ?1 AND thread = ?2",
    search_filter!()
);

/// The name a thread was created with or last renamed to, read off `events_kind_turn`
/// (`+seq` keeps the planner from walking the thread's whole primary key backwards).
const LATEST_THREAD_NAME: &str = "SELECT json_extract(data, '$.name') FROM events
     WHERE thread = ?1 AND kind IN ('thread.created','thread.renamed')
     ORDER BY +seq DESC LIMIT 1";

/// A deleted thread still has its creation/rename event even after its live view is gone.
pub fn latest_thread_name(conn: &Connection, thread: &str) -> anyhow::Result<Option<String>> {
    Ok(conn
        .prepare_cached(LATEST_THREAD_NAME)?
        .query_row([thread], |row| row.get(0))
        .optional()?)
}

/// One exact event, scoped to its recorded thread (also in an archive).
pub fn event_by_id(conn: &Connection, thread: &str, id: &str) -> anyhow::Result<Option<Event>> {
    conn.query_row(
        &format!("SELECT {EVENT_COLS} FROM events WHERE thread = ?1 AND id = ?2"),
        params![thread, id],
        row_to_raw,
    )
    .optional()?
    .map(RawRow::into_event)
    .transpose()
}

/// The nearest events on one side of `seq`; the selected event is read separately.
pub fn event_neighbors(
    conn: &Connection,
    thread: &str,
    seq: u64,
    before: bool,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let comparison = if before { "<" } else { ">" };
    let order = if before { "DESC" } else { "ASC" };
    let mut st = conn.prepare_cached(&format!(
        "SELECT {EVENT_COLS} FROM events WHERE thread = ?1 AND seq {comparison} ?2 ORDER BY seq {order} LIMIT ?3"
    ))?;
    let rows = st.query_map(params![thread, to_i64(seq)?, limit as i64], row_to_raw)?;
    rows.map(|r| r?.into_event()).collect()
}

/// [`read_thread_events`] as the lines a thread subscription writes ([`stream_line`]), each
/// with its seq.
pub fn read_thread_lines(
    conn: &Connection,
    thread: &str,
    since_seq: u64,
    limit: usize,
) -> anyhow::Result<Vec<(u64, Vec<u8>)>> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT {EVENT_COLS} FROM events WHERE thread = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3"
    ))?;
    let rows = st.query_map(
        params![thread, to_i64(since_seq)?, limit as i64],
        row_to_raw,
    )?;
    rows.map(|r| {
        let row = r?;
        let seq = row.seq as u64;
        let mut line = Vec::new();
        stream_line(row, None, &mut line)?;
        Ok((seq, line))
    })
    .collect()
}

/// The line a subscription writes for event row `row` (with its newline), a control item
/// when it has a `gseq`: what serializing its [`twr_core::proto::StreamItem`] writes, read
/// back the same. The row's `data` goes in as stored, without parsing it into its type and
/// writing that back out, which costs a replay of thousands most of its time. Only a row
/// whose `data` is not one JSON value on one line, or whose `ts` or `source` does not read,
/// goes through its type ([`RawRow::into_event`]), which then also fails as it would.
fn stream_line(row: RawRow, gseq: Option<u64>, out: &mut Vec<u8>) -> anyhow::Result<()> {
    use serde_json::value::RawValue;
    let data = serde_json::from_str::<&RawValue>(&row.data)
        .ok()
        .filter(|d| !d.get().contains(['\n', '\r']));
    // The envelope as `Event` writes it: the time to the millisecond in UTC, the source
    // spelled its way.
    let ts = DateTime::parse_from_rfc3339(&row.ts).ok().map(|t| {
        t.with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Millis, true)
    });
    let source = Source::from_str(&row.source).ok().map(|s| s.to_string());
    let readable = row.seq >= 0 && row.turn.is_none_or(|t| t >= 0);
    let (Some(data), Some(ts), Some(source), true) = (data, ts, source, readable) else {
        let item = twr_core::proto::StreamItem {
            stream: if gseq.is_some() {
                twr_core::proto::StreamKind::Control
            } else {
                twr_core::proto::StreamKind::Thread
            },
            gseq,
            event: row.into_event()?,
        };
        serde_json::to_writer(&mut *out, &item)?;
        out.push(b'\n');
        return Ok(());
    };
    // (Neither is negative: `readable`.)
    write_line(
        out,
        gseq,
        &Envelope {
            v: row.v,
            id: &row.id,
            seq: row.seq as u64,
            ts: &ts,
            thread: &row.thread,
            turn: row.turn.map(|t| t as u64),
            source: &source,
            kind: &row.kind,
            data: data.get(),
            raw: row.raw.as_deref(),
        },
    )?;
    Ok(())
}

/// An event's envelope as text, for [`write_line`]: `ts` as `Event` writes it (to the
/// millisecond, in UTC), `source` spelled its way, `data` one JSON value on one line.
pub(crate) struct Envelope<'a> {
    pub v: u32,
    pub id: &'a str,
    pub seq: u64,
    pub ts: &'a str,
    pub thread: &'a str,
    pub turn: Option<u64>,
    pub source: &'a str,
    pub kind: &'a str,
    pub data: &'a str,
    pub raw: Option<&'a str>,
}

/// Appends the line a subscription writes for event `e` (a control item when it has a
/// `gseq`), with its newline: what serializing its [`twr_core::proto::StreamItem`] writes,
/// `data` going in as it is (its keys in the order it has them).
pub(crate) fn write_line(
    out: &mut Vec<u8>,
    gseq: Option<u64>,
    e: &Envelope<'_>,
) -> serde_json::Result<()> {
    let text = |out: &mut Vec<u8>, s: &str| serde_json::to_writer(&mut *out, s);
    let number = |out: &mut Vec<u8>, n: u64| out.extend_from_slice(n.to_string().as_bytes());
    match gseq {
        Some(g) => {
            out.extend_from_slice(br#"{"stream":"control","gseq":"#);
            number(out, g);
        }
        None => out.extend_from_slice(br#"{"stream":"thread""#),
    }
    out.extend_from_slice(br#","event":{"v":"#);
    number(out, u64::from(e.v));
    out.extend_from_slice(br#","id":"#);
    text(out, e.id)?;
    out.extend_from_slice(br#","seq":"#);
    number(out, e.seq);
    out.extend_from_slice(br#","ts":"#);
    text(out, e.ts)?;
    out.extend_from_slice(br#","thread":"#);
    text(out, e.thread)?;
    out.extend_from_slice(br#","turn":"#);
    match e.turn {
        Some(t) => number(out, t),
        None => out.extend_from_slice(b"null"),
    }
    out.extend_from_slice(br#","source":"#);
    text(out, e.source)?;
    out.extend_from_slice(br#","kind":"#);
    text(out, e.kind)?;
    out.extend_from_slice(br#","data":"#);
    out.extend_from_slice(e.data.as_bytes());
    out.extend_from_slice(br#","raw":"#);
    match e.raw {
        Some(r) => text(out, r)?,
        None => out.extend_from_slice(b"null"),
    }
    out.extend_from_slice(b"}}\n");
    Ok(())
}

/// Semantic transcript rows. Hidden streaming text never consumes a page slot. Thinking is
/// in (one row per block, logged only with `[threads] thinking`): clients show it on request,
/// and `read_transcript` (twr-mcp) skips it. So are a turn's `turn.withdrawn` and
/// `turn.interrupted` (small control rows): a client that rebuilds a turn from its transcript
/// (a gap in its live stream) learns from them that the turn's message was taken back or cut
/// short, as the live stream told the others.
pub fn read_transcript_events(
    conn: &Connection,
    thread: &str,
    since: u64,
    before: u64,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT {EVENT_COLS} FROM events WHERE thread = ?1 AND seq > ?2 AND seq < ?3
         AND (kind IN ('turn.started', 'turn.ended', 'turn.withdrawn', 'turn.interrupted',
              'agent.thinking', 'agent.tool_call',
              'agent.tool_result',
              'attention.raised', 'attention.resolved', 'attention.annotated', 'report.ready',
              'thread.stopped', 'thread.crashed', 'thread.mode_changed', 'thread.model_changed',
              'thread.renamed', 'conversation.update', 'thread.deleted', 'thread.restored',
              'project.read', 'memory.changed', 'config.changed', 'context.compacted')
              OR (kind = 'task.updated' AND COALESCE(json_extract(data, '$.heartbeat'), 0) = 0)
              OR (kind = 'agent.text' AND json_extract(data, '$.final') = 1))
         ORDER BY seq LIMIT ?4"
    ))?;
    let rows = st.query_map(
        params![thread, to_i64(since)?, to_i64(before)?, limit as i64],
        row_to_raw,
    )?;
    rows.map(|r| r?.into_event()).collect()
}

/// [`transcript_bounds`]'s start: the seq of `thread`'s latest `turn.started` (of turn `?2`,
/// when given), read off `events_kind_turn` (the thread's turn starts alone; SQLite would
/// walk every row of the thread otherwise).
const TURN_START: &str = "SELECT MAX(seq) FROM events INDEXED BY events_kind_turn
     WHERE kind = 'turn.started' AND thread = ?1 AND (?2 IS NULL OR turn = ?2)";

/// [`turn_reactions`]: off `events_kind_turn`, three short lookups. SQLite otherwise walks
/// every row of the thread (`(thread, seq)`), which start-up recovery does for each thread's
/// last turn: seconds for a long-lived thread whose pages are not in the cache.
const TURN_REACTIONS: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events INDEXED BY events_kind_turn WHERE thread = ?1 AND turn = ?2
     AND kind IN ('decision.made', 'report.ready', 'attention.raised') ORDER BY seq"
);

/// The sequence bounds of a turn, including lifecycle events after its end.
pub fn transcript_bounds(
    conn: &Connection,
    thread: &str,
    turn: Option<u64>,
) -> anyhow::Result<(u64, u64, Option<u64>)> {
    let start: Option<i64> = conn.query_row(
        TURN_START,
        params![thread, turn.map(to_i64).transpose()?],
        |r| r.get(0),
    )?;
    if turn.is_some() && start.is_none() {
        bail!("turn not found");
    }
    let chosen = start
        .map(|seq| {
            conn.query_row(
                "SELECT turn FROM events WHERE thread=?1 AND seq=?2",
                params![thread, seq],
                |r| r.get::<_, Option<i64>>(0),
            )
        })
        .transpose()?
        .flatten()
        .map(|t| t as u64);
    let start = start.unwrap_or(1);
    let next: Option<i64> = conn.query_row(
        "SELECT MIN(seq) FROM events WHERE thread = ?1 AND kind = 'turn.started' AND seq > ?2",
        params![thread, start],
        |r| r.get(0),
    )?;
    Ok((
        start.saturating_sub(1) as u64,
        next.unwrap_or(i64::MAX) as u64,
        chosen,
    ))
}

/// Control items with `gseq > since`, oldest first, at most `limit`.
pub fn read_control(
    conn: &Connection,
    since: u64,
    limit: usize,
) -> anyhow::Result<Vec<(u64, Event)>> {
    let cols = EVENT_COLS
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut st = conn.prepare_cached(&format!(
        "SELECT c.gseq, {cols} FROM control c JOIN events e ON e.thread = c.thread AND e.seq = c.seq
         WHERE c.gseq > ?1 ORDER BY c.gseq LIMIT ?2"
    ))?;
    let rows = st.query_map(params![to_i64(since)?, limit as i64], |r| {
        let gseq: i64 = r.get(0)?;
        Ok((
            gseq as u64,
            RawRow {
                thread: r.get(1)?,
                seq: r.get(2)?,
                id: r.get(3)?,
                v: r.get(4)?,
                ts: r.get(5)?,
                turn: r.get(6)?,
                source: r.get(7)?,
                kind: r.get(8)?,
                data: r.get(9)?,
                raw: r.get(10)?,
            },
        ))
    })?;
    rows.map(|r| {
        let (g, raw) = r?;
        Ok((g, raw.into_event()?))
    })
    .collect()
}

/// [`read_decisions`]'s query, selecting the events' columns `cols`. (`CROSS JOIN`: the events
/// of the kind first, whatever the planner would make of the order.)
fn decisions_sql(cols: &str) -> String {
    format!(
        "SELECT c.gseq, {cols} FROM events e CROSS JOIN control c
         ON c.thread = e.thread AND c.seq = e.seq
         WHERE e.kind = 'decision.made' AND c.gseq < ?1
         ORDER BY c.gseq DESC LIMIT ?2"
    )
}

/// The newest `limit` `decision.made` control items with `gseq < before`, newest first (as
/// stored: a capped payload is not hydrated). Read from the kind's rows (`events_kind_turn`),
/// not the whole control stream: a decision is one item in hundreds.
pub fn read_decisions(
    conn: &Connection,
    before: u64,
    limit: usize,
) -> anyhow::Result<Vec<(u64, Event)>> {
    let cols = EVENT_COLS
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut st = conn.prepare_cached(&decisions_sql(&cols))?;
    let before = i64::try_from(before).unwrap_or(i64::MAX);
    let rows = st.query_map(params![before, limit as i64], |r| {
        let gseq: i64 = r.get(0)?;
        Ok((
            gseq as u64,
            RawRow {
                thread: r.get(1)?,
                seq: r.get(2)?,
                id: r.get(3)?,
                v: r.get(4)?,
                ts: r.get(5)?,
                turn: r.get(6)?,
                source: r.get(7)?,
                kind: r.get(8)?,
                data: r.get(9)?,
                raw: r.get(10)?,
            },
        ))
    })?;
    rows.map(|r| {
        let (g, raw) = r?;
        Ok((g, raw.into_event()?))
    })
    .collect()
}

/// [`read_control`] as the lines a control subscription writes ([`stream_line`]).
pub fn read_control_lines(
    conn: &Connection,
    since: u64,
    limit: usize,
) -> anyhow::Result<Vec<(u64, Vec<u8>)>> {
    let cols = EVENT_COLS
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut st = conn.prepare_cached(&format!(
        "SELECT c.gseq, {cols} FROM control c JOIN events e ON e.thread = c.thread AND e.seq = c.seq
         WHERE c.gseq > ?1 ORDER BY c.gseq LIMIT ?2"
    ))?;
    let rows = st.query_map(params![to_i64(since)?, limit as i64], |r| {
        let gseq: i64 = r.get(0)?;
        Ok((
            gseq as u64,
            RawRow {
                thread: r.get(1)?,
                seq: r.get(2)?,
                id: r.get(3)?,
                v: r.get(4)?,
                ts: r.get(5)?,
                turn: r.get(6)?,
                source: r.get(7)?,
                kind: r.get(8)?,
                data: r.get(9)?,
                raw: r.get(10)?,
            },
        ))
    })?;
    rows.map(|r| {
        let (g, row) = r?;
        let mut line = Vec::new();
        stream_line(row, Some(g), &mut line)?;
        Ok((g, line))
    })
    .collect()
}

/// The events after row `after` (every event for `None`) in append order, each with its control
/// gseq (`None` for non-control events).
pub fn load_with_gseq(
    conn: &Connection,
    after: Option<i64>,
) -> anyhow::Result<Vec<(Event, Option<u64>)>> {
    let cols = EVENT_COLS
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut st = conn.prepare(&format!(
        "SELECT {cols}, c.gseq FROM events e
         LEFT JOIN control c ON c.thread = e.thread AND c.seq = e.seq
         WHERE e.rowid > ?1
         ORDER BY e.rowid"
    ))?;
    let rows = st.query_map([after.unwrap_or(i64::MIN)], |r| {
        let gseq: Option<i64> = r.get(10)?;
        Ok((row_to_raw(r)?, gseq))
    })?;
    rows.map(|r| {
        let (raw, gseq) = r?;
        Ok((raw.into_event()?, gseq.map(|g| g as u64)))
    })
    .collect()
}

/// How many events come after row `after` (every event for `None`).
pub fn events_after(conn: &Connection, after: Option<i64>) -> anyhow::Result<u64> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM events WHERE rowid > ?1",
        [after.unwrap_or(i64::MIN)],
        |r| r.get(0),
    )?;
    Ok(n as u64)
}

/// Where event `id` is in the log now: its row id (rows keep their order, but a `VACUUM` may
/// renumber them: never kept across one) and its control gseq (`None` for a non-control event).
/// `None` when the log has no such event.
pub fn event_position(conn: &Connection, id: &str) -> anyhow::Result<Option<(i64, Option<u64>)>> {
    Ok(conn
        .query_row(
            "SELECT e.rowid, c.gseq FROM events e
             LEFT JOIN control c ON c.thread = e.thread AND c.seq = e.seq
             WHERE e.id = ?1",
            [id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?)),
        )
        .optional()?
        .map(|(row, g)| (row, g.map(|g| g as u64))))
}

/// A checkpoint of the hub's folded state (`checkpoints`), without the state itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointMeta {
    /// Row id: the newest has the highest.
    pub id: i64,
    /// The state's format version.
    pub format: i64,
    /// The build that wrote it.
    pub build: String,
    /// What the fold read of the hub's settings then.
    pub config: String,
    /// The control position of `last_event`.
    pub gseq: u64,
    /// The id of the last event it covers: a control event.
    pub last_event: String,
    /// When it was written (RFC 3339).
    pub created: String,
    /// What the writer computed of the row (`hub::checkpoint`): a state or a field changed
    /// since does not match it.
    pub checksum: String,
    /// The size of the state, in bytes.
    pub bytes: u64,
}

/// A checkpoint to record ([`insert_checkpoint`]).
#[derive(Debug, Clone)]
pub struct NewCheckpoint<'a> {
    /// The state's format version.
    pub format: i64,
    /// The build that writes it.
    pub build: &'a str,
    /// What the fold read of the hub's settings.
    pub config: &'a str,
    /// The control position of `last_event`.
    pub gseq: u64,
    /// The last event it covers: a control event.
    pub last_event: &'a str,
    /// What the writer computed of the row.
    pub checksum: &'a str,
    /// The state.
    pub state: &'a [u8],
}

/// Every checkpoint, newest first.
pub fn checkpoints(conn: &Connection) -> anyhow::Result<Vec<CheckpointMeta>> {
    let mut st = conn.prepare(
        "SELECT id, format, build, config, gseq, last_event, created, checksum, length(state)
         FROM checkpoints ORDER BY id DESC",
    )?;
    let rows = st.query_map([], |r| {
        Ok(CheckpointMeta {
            id: r.get(0)?,
            format: r.get(1)?,
            build: r.get(2)?,
            config: r.get(3)?,
            gseq: r.get::<_, i64>(4)? as u64,
            last_event: r.get(5)?,
            created: r.get(6)?,
            checksum: r.get(7)?,
            bytes: r.get::<_, i64>(8)? as u64,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The state of checkpoint `id` (`None`: no such checkpoint).
pub fn checkpoint_state(conn: &Connection, id: i64) -> anyhow::Result<Option<Vec<u8>>> {
    Ok(conn
        .query_row("SELECT state FROM checkpoints WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()?)
}

/// Records checkpoint `c` and drops all but the newest [`CHECKPOINTS_KEPT`] of each of the
/// [`CHECKPOINT_BUILDS_KEPT`] builds whose newest checkpoint is newest, in one transaction.
/// Returns its id.
pub fn insert_checkpoint(conn: &Connection, c: &NewCheckpoint<'_>) -> anyhow::Result<i64> {
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO checkpoints
             (format, build, config, gseq, last_event, created, checksum, state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            c.format,
            c.build,
            c.config,
            to_i64(c.gseq)?,
            c.last_event,
            Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            c.checksum,
            c.state
        ],
    )?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "DELETE FROM checkpoints WHERE id NOT IN
         (SELECT id FROM
            (SELECT id, build,
                    ROW_NUMBER() OVER (PARTITION BY build ORDER BY id DESC) AS nth
             FROM checkpoints)
          WHERE nth <= ?1
            AND build IN (SELECT build FROM checkpoints GROUP BY build
                          ORDER BY MAX(id) DESC LIMIT ?2))",
        params![CHECKPOINTS_KEPT as i64, CHECKPOINT_BUILDS_KEPT as i64],
    )?;
    tx.commit()?;
    Ok(id)
}

/// Drops every checkpoint (the next hub start replays the whole log). Returns how many.
pub fn drop_checkpoints(conn: &Connection) -> anyhow::Result<usize> {
    Ok(conn.execute("DELETE FROM checkpoints", [])?)
}

/// The control items with `gseq` in `(since, until]`, oldest first, at most `limit`, as the
/// compacted backlog's selection reads them ([`twr_core::compact::Row::stored`]): no event is
/// decoded, and only the `data` of the kinds it reads is fetched.
pub fn read_control_rows(
    conn: &Connection,
    since: u64,
    until: u64,
    limit: usize,
) -> anyhow::Result<Vec<twr_core::compact::Row>> {
    let kinds = twr_core::compact::DATA_KINDS
        .iter()
        .map(|k| format!("'{k}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut st = conn.prepare_cached(&format!(
        "SELECT c.gseq, c.thread, c.seq, e.kind, e.source,
                CASE WHEN e.kind IN ({kinds}) THEN e.data END
         FROM control c JOIN events e ON e.thread = c.thread AND e.seq = c.seq
         WHERE c.gseq > ?1 AND c.gseq <= ?2 ORDER BY c.gseq LIMIT ?3"
    ))?;
    let mut rows = st.query(params![to_i64(since)?, to_i64(until)?, limit as i64])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let gseq: i64 = r.get(0)?;
        let seq: i64 = r.get(2)?;
        out.push(twr_core::compact::Row::stored(
            gseq as u64,
            r.get(1)?,
            seq as u64,
            r.get_ref(3)?.as_str()?,
            r.get_ref(4)?.as_str()?,
            r.get_ref(5)?.as_str_or_null()?,
        ));
    }
    Ok(out)
}

/// The control items at `gseqs` (ascending), as the lines a control subscription writes
/// ([`stream_line`]), oldest first. A gseq with no item is skipped.
pub fn read_control_lines_at(
    conn: &Connection,
    gseqs: &[u64],
) -> anyhow::Result<Vec<(u64, Vec<u8>)>> {
    read_control_at(conn, gseqs, |g, row| {
        let mut line = Vec::new();
        stream_line(row, Some(g), &mut line)?;
        Ok(line)
    })
}

/// The control items at `gseqs` (ascending), oldest first ([`read_control_lines_at`] as
/// events).
pub fn read_control_events_at(
    conn: &Connection,
    gseqs: &[u64],
) -> anyhow::Result<Vec<(u64, Event)>> {
    read_control_at(conn, gseqs, |_, row| row.into_event())
}

/// The rows of the control items at `gseqs`, each made into what `f` makes of it.
fn read_control_at<T>(
    conn: &Connection,
    gseqs: &[u64],
    mut f: impl FnMut(u64, RawRow) -> anyhow::Result<T>,
) -> anyhow::Result<Vec<(u64, T)>> {
    /// Gseqs asked per statement.
    const CHUNK: usize = 256;
    let cols = EVENT_COLS
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = Vec::with_capacity(gseqs.len());
    for chunk in gseqs.chunks(CHUNK) {
        let marks = vec!["?"; chunk.len()].join(", ");
        let mut st = conn.prepare_cached(&format!(
            "SELECT c.gseq, {cols} FROM control c JOIN events e ON e.thread = c.thread AND e.seq = c.seq
             WHERE c.gseq IN ({marks}) ORDER BY c.gseq"
        ))?;
        let args = chunk
            .iter()
            .map(|g| to_i64(*g))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let rows = st.query_map(rusqlite::params_from_iter(args), |r| {
            let gseq: i64 = r.get(0)?;
            Ok((
                gseq as u64,
                RawRow {
                    thread: r.get(1)?,
                    seq: r.get(2)?,
                    id: r.get(3)?,
                    v: r.get(4)?,
                    ts: r.get(5)?,
                    turn: r.get(6)?,
                    source: r.get(7)?,
                    kind: r.get(8)?,
                    data: r.get(9)?,
                    raw: r.get(10)?,
                },
            ))
        })?;
        for r in rows {
            let (g, row) = r?;
            out.push((g, f(g, row)?));
        }
    }
    Ok(out)
}

/// Highest control gseq (0 when empty).
pub fn control_head(conn: &Connection) -> anyhow::Result<u64> {
    let n: Option<i64> = conn.query_row("SELECT MAX(gseq) FROM control", [], |r| r.get(0))?;
    Ok(n.unwrap_or(0) as u64)
}

/// Highest seq of `thread` (0 when empty).
pub fn thread_head(conn: &Connection, thread: &str) -> anyhow::Result<u64> {
    let n: Option<i64> = conn.query_row(
        "SELECT MAX(seq) FROM events WHERE thread = ?1",
        params![thread],
        |r| r.get(0),
    )?;
    Ok(n.unwrap_or(0) as u64)
}

/// Fetches a blob.
pub fn get_blob(conn: &Connection, blob_ref: &str) -> anyhow::Result<Option<Vec<u8>>> {
    Ok(conn
        .query_row(
            "SELECT bytes FROM blobs WHERE hash = ?1",
            params![blob_ref],
            |r| r.get(0),
        )
        .optional()?)
}

/// Up to `len` bytes of a blob starting at byte `offset`, plus the blob's total size. `None`
/// when the blob does not exist. Reads only the requested range.
pub fn get_blob_chunk(
    conn: &Connection,
    blob_ref: &str,
    offset: u64,
    len: usize,
) -> anyhow::Result<Option<(u64, Vec<u8>)>> {
    let row: Option<(i64, Option<Vec<u8>>)> = conn
        .query_row(
            // substr() on a BLOB counts bytes, 1-based.
            "SELECT length(bytes), substr(bytes, ?2, ?3) FROM blobs WHERE hash = ?1",
            params![blob_ref, to_i64(offset)?.saturating_add(1), len as i64],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.map(|(size, bytes)| (size as u64, bytes.unwrap_or_default())))
}

/// What the hub already appended in reaction to turn `turn` of `thread` ending (grade decision,
/// report, review attention), so the reaction can be completed idempotently after a crash.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TurnReactions {
    /// A `decision.made{site: grade}` exists.
    pub graded: bool,
    /// `chosen` of the latest `decision.made{site: grade}`, when it is a grade.
    pub grade: Option<Grade>,
    /// A `report.ready` exists.
    pub reported: bool,
    /// The grade of the latest `report.ready`.
    pub report_grade: Option<Grade>,
    /// A hub-raised `attention.raised{reason: review}` exists.
    pub reviewed: bool,
    /// `chosen` of the latest `decision.made{site: block_kind}` (the ladder's accepted answer,
    /// or the default the hub logged after it), if the failure was classified.
    pub block_kind: Option<String>,
    /// A hub-raised `attention.raised{reason: error}` exists for this turn.
    pub errored: bool,
}

/// Reads the [`TurnReactions`] of a turn from the log.
pub fn turn_reactions(conn: &Connection, thread: &str, turn: u64) -> anyhow::Result<TurnReactions> {
    let mut st = conn.prepare_cached(TURN_REACTIONS)?;
    let rows = st.query_map(params![thread, to_i64(turn)?], row_to_raw)?;
    let mut out = TurnReactions::default();
    for r in rows {
        let ev = r?.into_event()?;
        match &ev.body {
            EventBody::DecisionMade(d) if d.site == DecisionSite::Grade => {
                out.graded = true;
                out.grade = twr_decisions::parse_grade(&d.chosen);
            }
            EventBody::DecisionMade(d) if d.site == DecisionSite::BlockKind => {
                out.block_kind = Some(d.chosen.clone())
            }
            EventBody::ReportReady(r) => {
                out.reported = true;
                out.report_grade = Some(r.grade);
            }
            EventBody::AttentionRaised(a)
                if a.reason == AttentionReason::Review && ev.source == Source::Hub =>
            {
                out.reviewed = true
            }
            EventBody::AttentionRaised(a)
                if a.reason == AttentionReason::Error && ev.source == Source::Hub =>
            {
                out.errored = true
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Every `turn.ended` (as stored) of a turn that has no `report.ready`, oldest first, of the
/// threads in `threads` (the live workers: the orchestrators' turns get no report, and a deleted
/// thread's are never completed): the turns whose reactions startup recovery completes
/// (`Core::recover_turn_reactions`). Reads only those threads' ends (`events_kind_turn`), not
/// every thread's history.
pub fn unreported_turn_ends(conn: &Connection, threads: &[String]) -> anyhow::Result<Vec<Event>> {
    let mut st = conn.prepare(&format!(
        "SELECT {EVENT_COLS} FROM events e WHERE e.kind = 'turn.ended'
         AND e.thread IN (SELECT value FROM json_each(?1)) AND e.turn IS NOT NULL
         AND NOT EXISTS (SELECT 1 FROM events r WHERE r.kind = 'report.ready'
                         AND r.thread = e.thread AND r.turn = e.turn)
         ORDER BY e.rowid"
    ))?;
    let rows = st.query_map(params![serde_json::to_string(threads)?], row_to_raw)?;
    rows.map(|r| r?.into_event()).collect()
}

/// The turns of `thread` that ended `error` (as recorded), or are a compaction the user asked
/// for (`ext.twr.compact`) whose `context.compacted` says it failed though the turn ended
/// `completed` (not `interrupted`: a cancelled one is no failure, as live), and have no
/// hub-raised `attention.raised{reason: error}`, oldest first: the
/// failed orchestrator turns whose item startup recovery raises
/// (`Core::recover_turn_reactions`).
pub fn failed_turns_without_error_item(
    conn: &Connection,
    thread: &str,
) -> anyhow::Result<Vec<u64>> {
    let mut st = conn.prepare_cached(
        "SELECT e.turn FROM events e WHERE e.kind = 'turn.ended' AND e.thread = ?1
         AND e.turn IS NOT NULL
         AND (json_extract(e.data, '$.result') = 'error'
              OR (json_extract(e.data, '$.result') != 'interrupted'
                  AND EXISTS (SELECT 1 FROM events s WHERE s.kind = 'turn.started'
                          AND s.thread = e.thread AND s.turn = e.turn
                          AND json_extract(s.data, '$.ext.twr.compact') = 1)
                  AND EXISTS (SELECT 1 FROM events c WHERE c.kind = 'context.compacted'
                              AND c.thread = e.thread AND c.turn = e.turn
                              AND json_extract(c.data, '$.error') IS NOT NULL)))
         AND NOT EXISTS (SELECT 1 FROM events a WHERE a.kind = 'attention.raised'
                         AND a.thread = e.thread AND a.turn = e.turn AND a.source = ?2
                         AND json_extract(a.data, '$.reason') = 'error')
         ORDER BY e.rowid",
    )?;
    let rows = st.query_map(params![thread, Source::Hub.to_string()], |r| {
        r.get::<_, i64>(0)
    })?;
    let mut turns: Vec<u64> = Vec::new();
    for t in rows {
        let t = u64::try_from(t?)?;
        if !turns.contains(&t) {
            turns.push(t);
        }
    }
    Ok(turns)
}

/// Tool calls, and tool results with `ok: false`, of turn `turn` of `thread` (structured
/// fields for the grading decision).
pub fn turn_tool_counts(conn: &Connection, thread: &str, turn: u64) -> anyhow::Result<(u32, u32)> {
    let mut st = conn.prepare_cached(
        "SELECT COALESCE(SUM(kind = 'agent.tool_call'), 0),
                COALESCE(SUM(kind = 'agent.tool_result' AND json_extract(data, '$.ok') = 0), 0)
         FROM events WHERE thread = ?1 AND turn = ?2
         AND kind IN ('agent.tool_call', 'agent.tool_result')",
    )?;
    let (calls, failures): (i64, i64) = st.query_row(params![thread, to_i64(turn)?], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    let clamp = |n: i64| u32::try_from(n.max(0)).unwrap_or(u32::MAX);
    Ok((clamp(calls), clamp(failures)))
}

// The per-kind lookups of one thread below are keyed on `events_kind_turn (kind, thread,
// turn)`. Without the `+` in `ORDER BY +seq`, SQLite (which has no statistics here) orders by
// walking the primary key `(thread, seq)` and tests every event of the thread on the way: one
// lookup read every event after the one it found, and all of them when there was none. Where
// several events of the kind may match, the subquery picks their `seq` (no payload read) and
// only the events it names are read in full.

/// [`last_of_kind`] in one turn.
const LAST_OF_KIND_IN_TURN: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE kind = ?1 AND thread = ?2 AND turn = ?3 ORDER BY +seq DESC LIMIT 1"
);

/// [`last_of_kind`] in any turn.
const LAST_OF_KIND: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE thread = ?2 AND seq = (SELECT seq FROM events
     WHERE kind = ?1 AND thread = ?2 ORDER BY +seq DESC LIMIT 1)"
);

/// [`first_of_kind`].
const FIRST_OF_KIND: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE thread = ?2 AND seq = (SELECT seq FROM events
     WHERE kind = ?1 AND thread = ?2 ORDER BY +seq LIMIT 1)"
);

// Match Rust's Unicode whitespace, and leave blank capped previews for hydration.
macro_rules! candidate_agent_text {
    () => {
        "(trim(json_extract(data, '$.text'), char(9,10,11,12,13,32,133,160,5760,
         8192,8193,8194,8195,8196,8197,8198,8199,8200,8201,8202,8232,8233,8239,8287,12288)) != ''
         OR EXISTS (SELECT 1 FROM json_each(data, '$._capped') WHERE value = 'text'))"
    };
}

/// [`last_final_text`] (`final` survives capping: only long strings move to blobs).
const LAST_FINAL_TEXT: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE kind = 'agent.text' AND thread = ?1 AND turn = ?2
     AND json_extract(data, '$.final') = 1 AND ",
    candidate_agent_text!(),
    "
     ORDER BY +seq DESC"
);

/// [`latest_final_text`]. Ordered by `turn` first, which `events_kind_turn` gives walking
/// backwards: SQLite reads the texts of the newest turns until a turn has a final one (and
/// sorts only that turn's by `seq`), where `ORDER BY +seq` would read and sort every text of
/// the thread.
const LATEST_FINAL_TEXT: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE kind = 'agent.text' AND thread = ?1
     AND json_extract(data, '$.final') = 1 AND ",
    candidate_agent_text!(),
    "
     ORDER BY turn DESC, seq DESC"
);

/// [`speakable_finals`]: the thread's events walked backwards by `seq` from `?2` (the
/// primary key; `+kind` keeps SQLite off `events_kind_turn`, which would read and sort every
/// text of the thread), its final texts only. By `seq`, not by turn: a late text of an older
/// turn (a runtime's notice in a turn it reopened) comes where it was said, and the page's
/// cursor is a `seq`.
const FINALS_BEFORE: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE thread = ?1 AND seq < ?2 AND +kind = 'agent.text' AND turn IS NOT NULL
     AND json_extract(data, '$.final') = 1 AND ",
    candidate_agent_text!(),
    "
     ORDER BY seq DESC LIMIT ?3"
);

/// Through `events_kind_turn` when available. Filter phase and cutoff before paging.
const TURN_FINALS: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE kind = 'agent.text' AND thread = ?1 AND turn = ?2
     AND seq >= ?3 AND seq <= ?4
     AND CASE WHEN json_valid(data) THEN json_extract(data, '$.final') = 1 AND ",
    candidate_agent_text!(),
    " AND (NOT ?5 OR json_extract(data, '$.ext.codex.phase') = 'final_answer')
     END ORDER BY +seq DESC LIMIT ?6"
);

macro_rules! item_finals {
    ($index:literal, $order:literal) => {
        concat!(
            "SELECT ",
            event_cols!(),
            " FROM events ",
            $index,
            " WHERE thread = ?1 AND turn = ?2 AND seq >= ?3 AND seq <= ?4 AND ",
            final_text_row!(),
            " AND (",
            codex_item_key!(),
            ") = ?5 AND CASE WHEN json_valid(data) THEN ",
            candidate_agent_text!(),
            " AND json_extract(data, '$.ext.codex.phase') = 'final_answer'
              END ORDER BY ",
            $order,
            " LIMIT ?6"
        )
    };
}

const ITEM_FINALS: &str = item_finals!("INDEXED BY events_item_final", "seq");
// On a legacy store, prefer the turn's text rows over the thread's whole log.
const ITEM_FINALS_LEGACY: &str = item_finals!("", "+seq");

macro_rules! turn_has_phase_query {
    ($index:literal) => {
        concat!(
            "SELECT EXISTS (SELECT 1 FROM events",
            $index,
            " WHERE thread = ?1 AND turn = ?2 AND ",
            codex_phase_row!(),
            ")"
        )
    };
}

const TURN_HAS_PHASE: &str = turn_has_phase_query!(" INDEXED BY events_codex_phase_turn");
// Also works on stores and archives without the optional phase index.
const TURN_HAS_PHASE_UNINDEXED: &str = turn_has_phase_query!("");

/// [`next_final_text`].
const NEXT_FINAL_TEXT: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE kind = 'agent.text' AND thread = ?1 AND turn = ?2 AND seq >= ?3
     AND json_extract(data, '$.final') = 1 ORDER BY +seq LIMIT 1"
);

/// [`updates_about`]: through the kind index (`+seq`: not the primary key's order, which would
/// read every event of the conversation), the thread's updates only, filtered before the limit.
const UPDATES_ABOUT: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE kind = 'conversation.update' AND thread = ?1
     AND json_extract(data, '$.about_thread') = ?2 ORDER BY +seq DESC LIMIT ?3"
);

/// [`latest_of_kind`].
const LATEST_OF_KIND: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE thread = ?2 AND seq IN (SELECT seq FROM events
     WHERE kind = ?1 AND thread = ?2 ORDER BY +seq DESC LIMIT ?3) ORDER BY seq DESC"
);

/// [`newest_runtime_start`]: through the kind index (`+seq`, as [`UPDATES_ABOUT`]), every
/// predicate applied before the limit.
const NEWEST_RUNTIME_START: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE kind IN ('thread.started', 'thread.resumed') AND thread = ?1
     AND seq < ?2 AND source LIKE 'adapter:%'
     AND (json_extract(data, '$.session_id') = ?3
          OR (?4 AND json_extract(data, '$.session_id') IS NULL))
     ORDER BY +seq DESC LIMIT 1"
);

/// [`has_stamped_start`].
const HAS_STAMPED_START: &str = "SELECT EXISTS (SELECT 1 FROM events
     WHERE kind IN ('thread.started', 'thread.resumed') AND thread = ?1 AND seq < ?2
     AND source LIKE 'adapter:%' AND json_extract(data, '$.ext.twr.mode') IS NOT NULL)";

/// [`latest_runtime_moves`]: the runtime moves only, filtered before the limit.
const LATEST_RUNTIME_MOVES: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE kind = 'thread.model_changed' AND thread = ?1
     AND json_extract(data, '$.runtime') IS NOT NULL ORDER BY +seq DESC LIMIT ?2"
);

/// [`newest_account_move`].
const NEWEST_ACCOUNT_MOVE: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE kind = 'thread.model_changed' AND thread = ?1 AND seq < ?2
     AND json_extract(data, '$.runtime') IS NOT NULL
     AND json_extract(data, '$.account_changed') = 1 ORDER BY +seq DESC LIMIT 1"
);

/// [`seqs_of_kind`].
const SEQS_OF_KIND: &str =
    "SELECT seq FROM events WHERE kind = ?1 AND thread = ?2 ORDER BY +seq DESC";

/// [`work_turn_seqs_after`].
const WORK_TURN_SEQS_AFTER: &str = "SELECT seq FROM events WHERE kind = 'turn.started'
     AND thread = ?1 AND seq > ?2 AND json_extract(data, '$.ext.twr.compact') IS NOT 1
     ORDER BY +seq DESC";

/// [`event_at`].
const EVENT_AT: &str = concat!(
    "SELECT ",
    event_cols!(),
    " FROM events WHERE thread = ?1 AND seq = ?2"
);

/// The latest event of kind `kind` of `thread` in turn `turn` (any turn when `None`), as
/// stored (possibly capped).
pub fn last_of_kind(
    conn: &Connection,
    thread: &str,
    turn: Option<u64>,
    kind: &str,
) -> anyhow::Result<Option<Event>> {
    let row = match turn {
        Some(turn) => conn
            .prepare_cached(LAST_OF_KIND_IN_TURN)?
            .query_row(params![kind, thread, to_i64(turn)?], row_to_raw),
        None => conn
            .prepare_cached(LAST_OF_KIND)?
            .query_row(params![kind, thread], row_to_raw),
    }
    .optional()?;
    row.map(|r| r.into_event()).transpose()
}

/// The first event of kind `kind` of `thread`, as stored (possibly capped).
pub fn first_of_kind(conn: &Connection, thread: &str, kind: &str) -> anyhow::Result<Option<Event>> {
    let mut st = conn.prepare_cached(FIRST_OF_KIND)?;
    let row = st.query_row(params![kind, thread], row_to_raw).optional()?;
    row.map(|r| r.into_event()).transpose()
}

/// The latest nonblank final text of this turn. Hydrates only blank-looking previews.
pub fn last_final_text(
    conn: &Connection,
    thread: &str,
    turn: u64,
) -> anyhow::Result<Option<Event>> {
    first_nonblank_final(conn, LAST_FINAL_TEXT, params![thread, to_i64(turn)?])
}

/// The latest nonblank final text of the thread, ordered by turn then sequence.
/// Hydrates only blank-looking previews.
pub fn latest_final_text(conn: &Connection, thread: &str) -> anyhow::Result<Option<Event>> {
    first_nonblank_final(conn, LATEST_FINAL_TEXT, params![thread])
}

fn first_nonblank_final(
    conn: &Connection,
    sql: &str,
    args: impl rusqlite::Params,
) -> anyhow::Result<Option<Event>> {
    fn nonblank(ev: &Event) -> bool {
        matches!(&ev.body, EventBody::AgentText(t) if !t.text.trim().is_empty())
    }

    let mut st = conn.prepare_cached(sql)?;
    let rows = st.query_map(args, row_to_raw)?;
    for row in rows {
        let ev = row?.into_event()?;
        if nonblank(&ev) {
            return Ok(Some(ev));
        }
        match try_hydrated(conn, &ev) {
            Ok(Some((full, _))) if nonblank(&full) => return Ok(Some(full)),
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(event = %ev.id, error = %format!("{e:#}"), "cannot hydrate a capped final");
            }
        }
    }
    Ok(None)
}

/// The final `agent.text`s of `thread` in a turn, newest first, those with `seq < before_seq`
/// (all with `None`), at most `limit`, as stored (possibly capped): what `speech.request` reads
/// aloud (`hub::speech`), a page at a time.
pub fn speakable_finals(
    conn: &Connection,
    thread: &str,
    before_seq: Option<u64>,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let before = match before_seq {
        Some(s) => to_i64(s)?,
        None => i64::MAX,
    };
    let mut st = conn.prepare_cached(FINALS_BEFORE)?;
    let rows = st.query_map(params![thread, before, limit as i64], row_to_raw)?;
    rows.map(|r| r?.into_event()).collect()
}

/// Candidate finals, newest first, with phase and sequence filters applied before the limit.
pub fn turn_final_page(
    conn: &Connection,
    thread: &str,
    turn: u64,
    seqs: std::ops::RangeInclusive<u64>,
    answer_only: bool,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let mut st = conn.prepare_cached(TURN_FINALS)?;
    let rows = st.query_map(
        params![
            thread,
            to_i64(turn)?,
            to_i64(*seqs.start())?,
            to_i64(*seqs.end())?,
            answer_only,
            limit as i64
        ],
        row_to_raw,
    )?;
    rows.map(|r| r?.into_event()).collect()
}

/// A tagged item's first text event at or before the cutoff, if it has one.
pub fn item_started_by(
    conn: &Connection,
    thread: &str,
    turn: u64,
    cutoff: u64,
    item: &str,
) -> anyhow::Result<bool> {
    let sql = "SELECT EXISTS (
        SELECT 1 FROM events WHERE kind = 'agent.text' AND thread = ?1 AND turn = ?2
        AND seq <= ?3 AND CASE WHEN json_valid(data) THEN
            json_extract(data, '$.ext.codex.item') = ?4
            AND (json_extract(data, '$.delta') = 1 OR json_extract(data, '$.final') = 1)
        END
    )";
    Ok(conn.prepare_cached(sql)?.query_row(
        params![thread, to_i64(turn)?, to_i64(cutoff)?, item],
        |row| row.get(0),
    )?)
}

/// Find the latest preceding itemless final of this phase (or without a phase)
/// and the latest itemless delta of this phase by the cutoff. Callers can
/// compare the sequences even when they are in different databases.
pub fn itemless_text_bounds(
    conn: &Connection,
    thread: &str,
    turn: u64,
    before: u64,
    cutoff: u64,
    phase: Option<&str>,
) -> anyhow::Result<(Option<i64>, Option<i64>)> {
    let sql = "SELECT
        MAX(CASE WHEN json_extract(data, '$.final') = 1
                 AND json_extract(data, '$.ext.codex.phase') IS ?5 THEN seq END),
        MAX(CASE WHEN seq <= ?4 AND json_extract(data, '$.delta') = 1
                 AND json_extract(data, '$.ext.codex.phase') IS ?5 THEN seq END)
        FROM events WHERE kind = 'agent.text' AND thread = ?1 AND turn = ?2
        AND seq < ?3 AND CASE WHEN json_valid(data) THEN
            nullif(json_extract(data, '$.ext.codex.item'), '') IS NULL
        END";
    Ok(conn.prepare_cached(sql)?.query_row(
        params![
            thread,
            to_i64(turn)?,
            to_i64(before)?,
            to_i64(cutoff)?,
            phase
        ],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

/// Candidate final answers for the exact item, oldest first. The caller checks blank capped
/// previews after hydration. Older databases can use the kind/turn or thread/seq index
/// while the item index is built.
pub fn item_final_page(
    conn: &Connection,
    thread: &str,
    turn: u64,
    item: &str,
    seqs: std::ops::RangeInclusive<u64>,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let mut stmt = conn
        .prepare_cached(ITEM_FINALS)
        .or_else(|_| conn.prepare_cached(ITEM_FINALS_LEGACY))?;
    let rows = stmt.query_map(
        params![
            thread,
            to_i64(turn)?,
            to_i64(*seqs.start())?,
            to_i64(*seqs.end())?,
            item,
            limit as i64
        ],
        row_to_raw,
    )?;
    rows.map(|r| r?.into_event()).collect()
}

/// Whether any text of this turn, including a delta or empty final, carries a Codex phase.
pub fn turn_has_phase(conn: &Connection, thread: &str, turn: u64) -> anyhow::Result<bool> {
    let turn = to_i64(turn)?;
    let query = |sql| {
        conn.prepare_cached(sql)?
            .query_row(params![thread, turn], |row| row.get(0))
    };
    Ok(query(TURN_HAS_PHASE).or_else(|_| query(TURN_HAS_PHASE_UNINDEXED))?)
}

/// The `turn.started` of turn `turn` of `thread`, as stored (possibly capped).
pub fn turn_start(conn: &Connection, thread: &str, turn: u64) -> anyhow::Result<Option<Event>> {
    last_of_kind(conn, thread, Some(turn), "turn.started")
}

/// The first final `agent.text` of turn `turn` of `thread` at or after `seq`, as stored
/// (possibly capped): the message a streamed text from `seq` (a delta of it) became.
/// A blank final is still the boundary of that message. The caller rejects it as unspeakable.
pub fn next_final_text(
    conn: &Connection,
    thread: &str,
    turn: u64,
    seq: u64,
) -> anyhow::Result<Option<Event>> {
    let mut st = conn.prepare_cached(NEXT_FINAL_TEXT)?;
    let row = st
        .query_row(params![thread, to_i64(turn)?, to_i64(seq)?], row_to_raw)
        .optional()?;
    row.map(|r| r.into_event()).transpose()
}

/// Read off `events_kind_turn`: `+seq` keeps the planner from walking the thread's whole
/// primary key backwards (with every event's data) to find the newest `turn.started`.
const TURN_OF_MESSAGE: &str = "SELECT turn FROM events WHERE kind = 'turn.started' AND thread = ?1
     AND json_extract(data, '$.ext.twr.ref') = ?2 ORDER BY +seq DESC LIMIT 1";

/// The turn of `thread` that message `msg_ref` started (its `turn.started` `ext.twr.ref`),
/// if one did.
pub fn turn_of_message(
    conn: &Connection,
    thread: &str,
    msg_ref: i64,
) -> anyhow::Result<Option<u64>> {
    let turn: Option<i64> = conn
        .prepare_cached(TURN_OF_MESSAGE)?
        .query_row(params![thread, msg_ref], |r| r.get(0))
        .optional()?
        .flatten();
    Ok(turn.map(u64::try_from).transpose()?)
}

/// Whether `thread`'s message `msg_ref` was taken back (`prompt.withdrawn` or
/// `turn.withdrawn`).
pub fn message_withdrawn(conn: &Connection, thread: &str, msg_ref: i64) -> anyhow::Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT 1 FROM events WHERE kind IN ('prompt.withdrawn', 'turn.withdrawn')
             AND thread = ?1 AND json_extract(data, '$.ref') = ?2 LIMIT 1",
        )?
        .query_row(params![thread, msg_ref], |_| Ok(()))
        .optional()?
        .is_some())
}

/// The turns of `thread` whose message the user took back (`turn.withdrawn`).
pub fn withdrawn_turns(conn: &Connection, thread: &str) -> anyhow::Result<HashSet<u64>> {
    let mut st = conn.prepare_cached(
        "SELECT turn FROM events WHERE kind = 'turn.withdrawn' AND thread = ?1
         AND turn IS NOT NULL",
    )?;
    let rows = st.query_map(params![thread], |r| r.get::<_, i64>(0))?;
    rows.map(|t| Ok(u64::try_from(t?)?)).collect()
}

/// Every `loop.*` event of `thread` (a review loop's steps, `hub::loops`), oldest first, as
/// stored (possibly capped).
pub fn loop_events(conn: &Connection, thread: &str) -> anyhow::Result<Vec<Event>> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT {EVENT_COLS} FROM events WHERE kind >= 'loop.' AND kind < 'loop/' AND thread = ?1
         ORDER BY rowid"
    ))?;
    let rows = st.query_map(params![thread], row_to_raw)?;
    rows.map(|r| r?.into_event()).collect()
}

/// The latest `limit` events of kind `kind` of `thread`, newest first, as stored (possibly
/// capped).
pub fn latest_of_kind(
    conn: &Connection,
    thread: &str,
    kind: &str,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let mut st = conn.prepare_cached(LATEST_OF_KIND)?;
    let rows = st.query_map(params![kind, thread, limit as i64], row_to_raw)?;
    rows.map(|r| r?.into_event()).collect()
}

/// The newest `thread.started` / `thread.resumed` of `thread` before `before` that a runtime
/// reported (`source` `adapter:<runtime>`: not a park's or a user's resume the hub recorded)
/// naming session `session`, or, with `or_none`, naming none; as stored (possibly capped: a
/// session id is never moved to a blob). However many other starts came after it.
pub fn newest_runtime_start(
    conn: &Connection,
    thread: &str,
    before: u64,
    session: &str,
    or_none: bool,
) -> anyhow::Result<Option<Event>> {
    let before = i64::try_from(before).unwrap_or(i64::MAX);
    let row = conn
        .prepare_cached(NEWEST_RUNTIME_START)?
        .query_row(params![thread, before, session, or_none], row_to_raw)
        .optional()?;
    row.map(|r| r.into_event()).transpose()
}

/// Whether `thread` has a `thread.started` / `thread.resumed` before `before` a runtime
/// reported that the hub (or a runner) stamped with the settings it ran in (`ext.twr.mode`,
/// `hub::restart`).
pub fn has_stamped_start(conn: &Connection, thread: &str, before: u64) -> anyhow::Result<bool> {
    let before = i64::try_from(before).unwrap_or(i64::MAX);
    Ok(conn
        .prepare_cached(HAS_STAMPED_START)?
        .query_row(params![thread, before], |r| r.get(0))?)
}

/// The latest `limit` runtime moves of `thread` (`thread.model_changed` with a `runtime`),
/// newest first, as stored (possibly capped): however many model or effort changes came
/// after them.
pub fn latest_runtime_moves(
    conn: &Connection,
    thread: &str,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let mut st = conn.prepare_cached(LATEST_RUNTIME_MOVES)?;
    let rows = st.query_map(params![thread, limit as i64], row_to_raw)?;
    rows.map(|r| r?.into_event()).collect()
}

/// The newest runtime move of `thread` before `before` that changed the account
/// (`thread.model_changed` with a `runtime` and `account_changed`), as stored (possibly
/// capped): however many other moves came after it.
pub fn newest_account_move(
    conn: &Connection,
    thread: &str,
    before: u64,
) -> anyhow::Result<Option<Event>> {
    let before = i64::try_from(before).unwrap_or(i64::MAX);
    let row = conn
        .prepare_cached(NEWEST_ACCOUNT_MOVE)?
        .query_row(params![thread, before], row_to_raw)
        .optional()?;
    row.map(|r| r.into_event()).transpose()
}

/// The latest `limit` `conversation.update`s of `thread` about thread `about`
/// (`about_thread`), newest first, as stored (possibly capped): however many updates about
/// other threads came after them.
pub fn updates_about(
    conn: &Connection,
    thread: &str,
    about: &str,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let mut st = conn.prepare_cached(UPDATES_ABOUT)?;
    let rows = st.query_map(params![thread, about, limit as i64], row_to_raw)?;
    rows.map(|r| r?.into_event()).collect()
}

/// The `seq` of every event of kind `kind` of `thread`, newest first: for reading them one at
/// a time ([`event_at`]) until enough are read.
pub fn seqs_of_kind(conn: &Connection, thread: &str, kind: &str) -> anyhow::Result<Vec<u64>> {
    let mut st = conn.prepare_cached(SEQS_OF_KIND)?;
    let rows = st.query_map(params![kind, thread], |r| r.get::<_, i64>(0))?;
    rows.map(|s| Ok(u64::try_from(s?)?)).collect()
}

/// The `seq` of every `turn.started` of `thread` after `after` that is no compaction
/// (`ext.twr.compact`), newest first: the work turns since then, for reading them one at a
/// time ([`event_at`]).
pub fn work_turn_seqs_after(
    conn: &Connection,
    thread: &str,
    after: u64,
) -> anyhow::Result<Vec<u64>> {
    let mut st = conn.prepare_cached(WORK_TURN_SEQS_AFTER)?;
    let rows = st.query_map(params![thread, to_i64(after)?], |r| r.get::<_, i64>(0))?;
    rows.map(|s| Ok(u64::try_from(s?)?)).collect()
}

/// The event `seq` of `thread`, as stored (possibly capped).
pub fn event_at(conn: &Connection, thread: &str, seq: u64) -> anyhow::Result<Option<Event>> {
    let mut st = conn.prepare_cached(EVENT_AT)?;
    let row = st
        .query_row(params![thread, to_i64(seq)?], row_to_raw)
        .optional()?;
    row.map(|r| r.into_event()).transpose()
}

/// The latest `limit` events of kind `kind` across every thread, newest first (event ids are
/// monotonic), as stored (possibly capped).
pub fn latest_of_kind_anywhere(
    conn: &Connection,
    kind: &str,
    limit: usize,
) -> anyhow::Result<Vec<Event>> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT {EVENT_COLS} FROM events WHERE kind = ?1 ORDER BY id DESC LIMIT ?2"
    ))?;
    let rows = st.query_map(params![kind, limit as i64], row_to_raw)?;
    rows.map(|r| r?.into_event()).collect()
}

/// Restore an event's capped fields from this database. Returns whether every field came
/// back (one whose blob no longer matches its preview stays capped). Missing or unreadable
/// blobs are errors.
pub(crate) fn try_hydrated(conn: &Connection, ev: &Event) -> anyhow::Result<Option<(Event, bool)>> {
    // Most events have nothing moved: told without building their `data` (a hub start asks
    // this of every control event of the log).
    if !ev.body.maybe_capped() {
        return Ok(None);
    }
    let mut data = ev.body.data()?;
    if !has_capped(&data) {
        return Ok(None);
    }
    hydrate_with(&mut data, &mut |r: &str| get_blob(conn, r), false)?;
    let whole = !has_capped(&data);
    let body = EventBody::from_kind_data(ev.kind(), data)?;
    Ok(Some((Event { body, ..ev.clone() }, whole)))
}

/// [`BlobStore`] over the hub database (its own connection).
#[derive(Debug)]
pub struct SqliteBlobStore {
    conn: Mutex<Connection>,
}

impl SqliteBlobStore {
    /// Opens a blob store on the database at `path` (the schema must exist).
    pub fn open(path: &Path) -> anyhow::Result<SqliteBlobStore> {
        Ok(SqliteBlobStore {
            conn: Mutex::new(connect(path)?),
        })
    }

    fn lock(&self) -> anyhow::Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| anyhow!("blob store poisoned"))
    }
}

impl BlobStore for SqliteBlobStore {
    fn put(&self, bytes: &[u8]) -> anyhow::Result<String> {
        let r = blob_ref(bytes);
        self.lock()?.execute(
            "INSERT OR IGNORE INTO blobs (hash, bytes) VALUES (?1, ?2)",
            params![r, bytes],
        )?;
        Ok(r)
    }

    fn get(&self, blob_ref: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let conn = self.lock()?;
        get_blob(&conn, blob_ref)
    }
}

/// A [`BlobStore`] that only records puts, so an append can commit its blobs in the same
/// transaction as the event.
#[derive(Debug, Default)]
pub struct StagedBlobs {
    staged: Mutex<Vec<(String, Vec<u8>)>>,
}

impl StagedBlobs {
    /// Number of staged blobs.
    pub fn len(&self) -> usize {
        self.staged.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Whether nothing is staged.
    pub fn is_empty(&self) -> bool {
        self.staged
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    }

    /// Takes the staged blobs.
    pub fn take(&self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut *self.staged.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl BlobStore for StagedBlobs {
    fn put(&self, bytes: &[u8]) -> anyhow::Result<String> {
        let r = blob_ref(bytes);
        let mut staged = self.staged.lock().map_err(|_| anyhow!("poisoned"))?;
        if !staged.iter().any(|(k, _)| *k == r) {
            staged.push((r.clone(), bytes.to_vec()));
        }
        Ok(r)
    }

    fn get(&self, blob_ref: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let staged = self.staged.lock().map_err(|_| anyhow!("poisoned"))?;
        Ok(staged
            .iter()
            .find(|(k, _)| k == blob_ref)
            .map(|(_, b)| b.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use twr_core::event::{AgentText, SessionPayload};

    fn ev(thread: &str, seq: u64, body: EventBody) -> Event {
        Event::new(thread, seq, Some(1), Source::Hub, body)
    }

    fn text(t: &str) -> EventBody {
        EventBody::AgentText(AgentText {
            text: t.into(),
            is_final: true,
            ..Default::default()
        })
    }

    #[test]
    fn follow_lookups_ignore_malformed_rows_and_use_matching_final_boundaries() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("twr.db");
        let archive = crate::archive::path_of(&db);
        let store = Store::open(&db).unwrap();
        let archived = crate::archive::open(&archive).unwrap();
        for conn in [store.conn(), &archived] {
            conn.execute_batch(
                r#"INSERT INTO events (thread, seq, id, v, ts, turn, source, kind, data) VALUES
                     ('t1',  9, 'bad',  1, '2026-01-01T00:00:00Z', 1, 'hub', 'agent.text', 'malformed'),
                     ('t1', 10, 'd1',   1, '2026-01-01T00:00:00Z', 1, 'hub', 'agent.text',
                        '{"text":"prefix","delta":true,"ext":{"codex":{"phase":"final_answer"}}}'),
                     ('t1', 11, 'f1',   1, '2026-01-01T00:00:00Z', 1, 'hub', 'agent.text',
                        '{"text":"commentary","final":true,"ext":{"codex":{"phase":"commentary"}}}'),
                     ('t1', 12, 'f2',   1, '2026-01-01T00:00:00Z', 1, 'hub', 'agent.text',
                        '{"text":"","final":true,"ext":{"codex":{"phase":"final_answer"}}}'),
                     ('t1', 13, 'f3',   1, '2026-01-01T00:00:00Z', 1, 'hub', 'agent.text',
                        '{"text":"","final":true,"ext":{"codex":{"phase":null}}}'),
                     ('t1', 14, 'd2',   1, '2026-01-01T00:00:00Z', 1, 'hub', 'agent.text',
                        '{"text":"prefix","delta":true,"ext":{"codex":{"phase":"final_answer","item":"A"}}}'),
                     ('t1', 15, 'f4',   1, '2026-01-01T00:00:00Z', 1, 'hub', 'agent.text',
                        '{"text":" \t\u2003","final":true,"ext":{"codex":{"phase":"final_answer","item":"A"}}}'),
                     ('t1', 16, 'f5',   1, '2026-01-01T00:00:00Z', 1, 'hub', 'agent.text',
                        '{"text":"answer","final":true,"ext":{"codex":{"phase":"final_answer","item":"A"}}}');"#,
            )
            .unwrap();
            assert!(!item_started_by(conn, "t1", 1, 13, "A").unwrap());
            assert!(item_started_by(conn, "t1", 1, 14, "A").unwrap());
            let bounds = |before| {
                itemless_text_bounds(conn, "t1", 1, before, 10, Some("final_answer")).unwrap()
            };
            assert_eq!(bounds(12), (None, Some(10)));
            assert_eq!(bounds(13), (Some(12), Some(10)));
            assert_eq!(bounds(14), (Some(12), Some(10)));
            assert!(item_final_page(conn, "t1", 1, "A", 1..=15, 10)
                .unwrap()
                .is_empty());
            assert_eq!(
                item_final_page(conn, "t1", 1, "A", 1..=16, 10).unwrap()[0].seq,
                16
            );
            let finals = turn_final_page(conn, "t1", 1, 1..=i64::MAX as u64, false, 10).unwrap();
            assert_eq!(finals.iter().map(|ev| ev.seq).collect::<Vec<_>>(), [16, 11]);
        }
    }

    #[test]
    fn item_final_pages_seek_the_item_in_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("twr.db");
        let store = Store::open(&db).unwrap();
        let conn = store.conn();
        let mut plan = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {ITEM_FINALS}"))
            .unwrap();
        let lines: Vec<String> = plan
            .query_map(params!["t1", 2, 1, 100, "A", 64], |row| row.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            lines.iter().any(
                |line| line.contains("SEARCH events USING INDEX events_item_final")
                    && line.contains("<expr>=?")
            ),
            "{lines:?}"
        );
    }

    #[test]
    fn phase_lookup_tolerates_malformed_json_with_or_without_an_index() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("twr.db");
        let archive = crate::archive::path_of(&db);
        let store = Store::open(&db).unwrap();
        let archived = crate::archive::open(&archive).unwrap();
        for conn in [store.conn(), &archived] {
            conn.execute_batch(
                r#"DROP INDEX IF EXISTS events_codex_phase_turn;
                   INSERT INTO events (thread, seq, id, v, ts, turn, source, kind, data) VALUES
                     ('t1', 1, 'bad', 1, '', 1, '', 'agent.text', 'malformed'),
                     ('t1', 2, 'phased', 1, '', 2, '', 'agent.text',
                        '{"text":"","ext":{"codex":{"phase":"final_answer"}}}'),
                     ('t1', 3, 'phase-null', 1, '', 3, '', 'agent.text',
                        '{"ext":{"codex":{"phase":null}}}'),
                     ('t1', 4, 'phase-missing', 1, '', 4, '', 'agent.text', '{}');"#,
            )
            .unwrap();
        }
        drop(store);
        drop(archived);

        // Even after reopening, migration and archive reads leave the optional
        // index deferred, and phase queries can use the kind/thread/turn index.
        let store = Store::open(&db).unwrap();
        assert!(crate::archive::open(&archive).is_ok());
        let archived = crate::archive::open_reader(&archive).unwrap();
        for (path, conn) in [(&db, store.conn()), (&archive, &archived)] {
            assert!(conn.prepare(TURN_HAS_PHASE).is_err());
            let assert_phases = || {
                for turn in 1..=4 {
                    assert_eq!(turn_has_phase(conn, "t1", turn).unwrap(), turn == 2);
                }
            };
            assert_phases();
            conn.execute_batch(
                "CREATE INDEX events_codex_phase_turn ON events (thread)
                 WHERE kind = 'turn.started';",
            )
            .unwrap();
            assert!(conn.prepare(TURN_HAS_PHASE).is_err());
            assert_phases();
            build_phase_index(path).unwrap();
            // A reader can still have the old schema cached until it steps a query.
            assert_phases();
            assert!(conn.prepare(TURN_HAS_PHASE).is_ok());
        }
    }

    #[test]
    fn optional_index_retries_a_busy_writer_without_persistent_backoff() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("twr.db");
        let store = Store::open(&db).unwrap();
        let conn = store.conn();
        conn.execute_batch("DROP INDEX IF EXISTS events_kind_turn; BEGIN IMMEDIATE")
            .unwrap();
        let marker = dir.path().join("twr.db.events_kind_turn.retry");
        let error = try_build_optional_index(
            &db,
            "events_kind_turn",
            KIND_TURN_INDEX,
            None,
            INDEX_BUILD_BUDGET,
        )
        .unwrap_err();
        assert_eq!(
            error
                .downcast_ref::<rusqlite::Error>()
                .unwrap()
                .sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy)
        );
        assert!(!marker.exists());
        let result = std::thread::scope(|scope| {
            let build = scope.spawn(|| build_archive_kind_turn_index(&db));
            std::thread::sleep(Duration::from_millis(175));
            conn.execute_batch("ROLLBACK").unwrap();
            build.join().unwrap()
        });
        result.unwrap();
        assert!(!marker.exists());
        assert_eq!(
            conn.query_row(
                "SELECT name FROM sqlite_schema WHERE name = 'events_kind_turn'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
            "events_kind_turn"
        );
    }

    #[test]
    fn optional_index_cannot_commit_during_an_account_append() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        use twr_core::event::AccountRemoved;

        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("twr.db");
        let mut store = Store::open(&db).unwrap();
        store.fence_accounts().unwrap();
        store
            .conn()
            .execute_batch("DROP INDEX IF EXISTS events_codex_phase_turn")
            .unwrap();

        let (send, received) = std::sync::mpsc::channel();
        let mut send = Some(send);
        let build_path = db.clone();
        store
            .conn
            .authorizer(Some(move |ctx: AuthContext<'_>| {
                // The account fence has already read user_version when this INSERT
                // is prepared. Force the index build into the gap before it runs.
                let AuthAction::Insert {
                    table_name: "events",
                } = ctx.action
                else {
                    return Authorization::Allow;
                };
                if let Some(send) = send.take() {
                    send.send(try_build_optional_index(
                        &build_path,
                        "events_codex_phase_turn",
                        PHASE_INDEX,
                        Some(codex_phase_row!()),
                        INDEX_BUILD_BUDGET,
                    ))
                    .unwrap();
                }
                Authorization::Allow
            }))
            .unwrap();

        let removed = ev(
            "hub",
            1,
            EventBody::AccountRemoved(AccountRemoved {
                runtime: "codex".into(),
                account: "home".into(),
                native: true,
                ..Default::default()
            }),
        );
        store.append(&removed, true, Default::default()).unwrap();
        let error = received.try_recv().unwrap().unwrap_err();
        assert!(matches!(
            error.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::DatabaseBusy
        ));
        build_phase_index(&db).unwrap();
        assert!(connect_as_is(&db).unwrap().prepare(TURN_HAS_PHASE).is_ok());
    }

    #[test]
    fn interrupted_index_replacement_keeps_the_old_index_and_backs_off() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("twr.db");
        let store = Store::open(&db).unwrap();
        let conn = store.conn();
        conn.execute_batch(
            "DROP INDEX IF EXISTS events_codex_phase_turn;
             CREATE INDEX events_codex_phase_turn ON events (thread) WHERE kind = 'turn.started';
             WITH RECURSIVE rows(seq) AS (
                 SELECT 1 UNION ALL SELECT seq + 1 FROM rows WHERE seq < 1000
             ) INSERT INTO events (thread, seq, id, v, ts, turn, source, kind, data)
                 SELECT 't1', seq, seq, 1, '', 1, '', 'agent.text',
                        '{\"ext\":{\"codex\":{\"phase\":\"final_answer\"}}}' FROM rows;",
        )
        .unwrap();
        let name = "events_codex_phase_turn";
        let error = build_optional_index(
            &db,
            name,
            PHASE_INDEX,
            Some(codex_phase_row!()),
            Duration::ZERO,
        )
        .unwrap_err();
        assert!(matches!(
            error.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::OperationInterrupted
        ));
        let index_sql = || {
            conn.query_row::<String, _, _>(
                "SELECT sql FROM sqlite_schema WHERE name = ?1",
                [name],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert!(index_sql().contains("kind = 'turn.started'"));
        assert!(turn_has_phase(conn, "t1", 1).unwrap());

        let marker = dir.path().join(format!("twr.db.{name}.retry"));
        assert!(marker.exists());
        build_phase_index(&db).unwrap();
        assert!(index_sql().contains("kind = 'turn.started'"));

        std::fs::File::options()
            .write(true)
            .open(&marker)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - INDEX_BUILD_RETRY - Duration::from_secs(1))
            .unwrap();
        build_phase_index(&db).unwrap();
        assert!(index_sql().contains(codex_phase_row!()));
        assert!(!marker.exists());
    }

    /// The lines a replay writes, with their `data` as stored, read back as exactly the items
    /// serializing their events gives: for events of several kinds, control or not, and for
    /// rows written otherwise (`data` over several lines, which goes through its type and
    /// comes out on one; another offset and more digits in `ts`; a kind this build does not
    /// know).
    #[test]
    fn stream_lines_read_as_the_items_they_stand_for() {
        use twr_core::event::{AttentionRaised, TaskUpdated};
        use twr_core::proto::{ServerMessage, StreamItem, StreamKind};
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("twr.db")).unwrap();
        let bodies = vec![
            EventBody::ThreadStarted(SessionPayload::default()),
            text("hi \u{1F600} \"quoted\"\n\ttab"),
            EventBody::TaskUpdated(TaskUpdated {
                task_id: "b1".into(),
                running: true,
                description: "tests".into(),
                ext: serde_json::json!({"claude": {"n": 1.5}})
                    .as_object()
                    .cloned(),
                ..Default::default()
            }),
            EventBody::AttentionRaised(AttentionRaised {
                attn_id: "a1".into(),
                summary: "rm -rf target?".into(),
                options: vec!["yes".into(), "no".into()],
                ..Default::default()
            }),
            EventBody::ThreadStopped(SessionPayload::default()),
        ];
        let mut seq = 0;
        for body in bodies {
            seq += 1;
            let control = body.is_control();
            let mut e = ev("t1", seq, body);
            e.turn = (seq % 2 == 0).then_some(seq);
            e.raw = (seq == 2).then(|| "sha256:00".to_string());
            s.append(&e, control, AppendExtras::default()).unwrap();
        }
        for (data, ts, kind) in [
            (
                "{\n  \"task_id\": \"b2\",\n  \"running\": false\n}",
                "2026-10-20T03:04:05.123Z",
                "task.updated",
            ),
            (
                r#"{"session_id":"s9"}"#,
                "2026-10-20T05:04:05.123456+02:00",
                "thread.stopped",
            ),
            (
                r#"{"later":[1,{"x":null}]}"#,
                "2026-10-20T03:04:05Z",
                "thread.from_later",
            ),
        ] {
            seq += 1;
            s.conn
                .execute(
                    "INSERT INTO events (thread, seq, id, v, ts, turn, source, kind, data, raw)
                     VALUES ('t1', ?1, ?2, 1, ?3, NULL, 'user:tui', ?4, ?5, NULL)",
                    params![seq as i64, format!("id-{seq}"), ts, kind, data],
                )
                .unwrap();
            s.conn
                .execute(
                    "INSERT INTO control (thread, seq) VALUES ('t1', ?1)",
                    params![seq as i64],
                )
                .unwrap();
        }
        let read = |line: &[u8]| -> StreamItem {
            assert_eq!(line.last(), Some(&b'\n'));
            assert!(!line[..line.len() - 1].contains(&b'\n'), "one line");
            match serde_json::from_slice(line).unwrap() {
                ServerMessage::Stream(item) => *item,
                ServerMessage::Response(r) => panic!("{r:?}"),
            }
        };
        let through_type = |item: StreamItem| -> StreamItem {
            serde_json::from_str(&serde_json::to_string(&item).unwrap()).unwrap()
        };
        let items = read_control(&s.conn, 0, 100).unwrap();
        let lines = read_control_lines(&s.conn, 0, 100).unwrap();
        assert_eq!(lines.len(), items.len());
        assert!(items.len() >= 5, "{items:?}");
        for ((g, event), (lg, line)) in items.into_iter().zip(&lines) {
            assert_eq!(g, *lg);
            let item = StreamItem {
                stream: StreamKind::Control,
                gseq: Some(g),
                event,
            };
            assert_eq!(read(line), through_type(item));
        }
        let events = read_thread_events(&s.conn, "t1", 0, 100).unwrap();
        let lines = read_thread_lines(&s.conn, "t1", 0, 100).unwrap();
        assert_eq!(lines.len(), seq as usize);
        assert_eq!(events.len(), lines.len());
        for (event, (lseq, line)) in events.into_iter().zip(&lines) {
            assert_eq!(event.seq, *lseq);
            let item = StreamItem {
                stream: StreamKind::Thread,
                gseq: None,
                event,
            };
            assert_eq!(read(line), through_type(item));
        }
        // From a seq on, at most a limit.
        let some = read_thread_lines(&s.conn, "t1", 2, 3).unwrap();
        assert_eq!(some.iter().map(|(q, _)| *q).collect::<Vec<_>>(), [3, 4, 5]);
    }

    #[test]
    fn append_load_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        let mut s = Store::open(&path).unwrap();
        let a = ev("t1", 1, EventBody::ThreadStarted(SessionPayload::default()));
        let b = ev("t1", 2, text("hi"));
        let c = ev("t2", 1, EventBody::ThreadStopped(SessionPayload::default()));
        assert_eq!(
            s.append(&a, true, AppendExtras::default()).unwrap(),
            Some(1)
        );
        assert_eq!(s.append(&b, false, AppendExtras::default()).unwrap(), None);
        assert_eq!(
            s.append(&c, true, AppendExtras::default()).unwrap(),
            Some(2)
        );
        assert_eq!(s.load_all().unwrap(), vec![a.clone(), b.clone(), c.clone()]);
        assert_eq!(
            s.load_all_with_gseq().unwrap(),
            vec![
                (a.clone(), Some(1)),
                (b.clone(), None),
                (c.clone(), Some(2))
            ]
        );
        assert_eq!(
            read_thread_events(s.conn(), "t1", 1, 10).unwrap(),
            vec![b.clone()]
        );
        assert_eq!(read_control(s.conn(), 0, 10).unwrap(), vec![(1, a), (2, c)]);
        assert_eq!(control_head(s.conn()).unwrap(), 2);
        assert_eq!(thread_head(s.conn(), "t1").unwrap(), 2);
        // Duplicate seq is rejected and leaves nothing behind.
        let dup = ev("t1", 2, text("again"));
        assert!(s.append(&dup, true, AppendExtras::default()).is_err());
        assert_eq!(control_head(s.conn()).unwrap(), 2);
        drop(s);
        // Reopening keeps the schema and data.
        let s = Store::open(&path).unwrap();
        assert_eq!(s.load_all().unwrap().len(), 3);
        let v: i32 = s
            .conn()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION);
        let mode: String = s
            .conn()
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }

    #[test]
    fn search_sql_filters_stream_deltas_before_the_page_limit() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("twr.db")).unwrap();
        let at = |seq, text: &str, delta, is_final| {
            Event::new(
                "thread",
                seq,
                None,
                Source::Hub,
                EventBody::AgentText(AgentText {
                    text: text.into(),
                    delta,
                    is_final,
                    ..Default::default()
                }),
            )
        };
        let standalone = at(1, "standalone message", false, false);
        let final_message = at(2, "complete message", true, true);
        for event in [&standalone, &final_message] {
            store.append(event, false, AppendExtras::default()).unwrap();
        }
        // More than one scan of newer token deltas must not hide complete messages.
        for seq in 3..=620 {
            store
                .append(
                    &at(seq, "streaming token", true, false),
                    false,
                    AppendExtras::default(),
                )
                .unwrap();
        }
        let found = search_candidates(store.conn(), Some("thread"), "~", 2).unwrap();
        assert_eq!(
            found
                .iter()
                .map(|event| event.id.as_str())
                .collect::<Vec<_>>(),
            [final_message.id.as_str(), standalone.id.as_str()]
        );
        assert_eq!(
            search_candidates(store.conn(), None, "~", 1).unwrap()[0].id,
            final_message.id
        );
        assert_eq!(
            search_candidates(store.conn(), Some("thread"), &final_message.id, 1).unwrap()[0].id,
            standalone.id
        );
    }

    /// A transcript page holds a turn's `turn.withdrawn` and `turn.interrupted`: a client that
    /// rebuilds the turn from it (a gap in its live stream) sees its message taken back, or
    /// the turn cut short for the next one, where they came.
    #[test]
    fn transcript_reads_a_withdrawn_or_interrupted_turn() {
        use twr_core::event::{TurnInterrupted, TurnWithdrawn};
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("twr.db")).unwrap();
        let reply = ev("t", 1, text("partial answer"));
        let withdrawn = ev(
            "t",
            2,
            EventBody::TurnWithdrawn(TurnWithdrawn {
                msg_ref: 7,
                turn: 1,
                ..Default::default()
            }),
        );
        let interrupted = ev(
            "t",
            3,
            EventBody::TurnInterrupted(TurnInterrupted {
                msg_ref: 8,
                turn: 1,
                ..Default::default()
            }),
        );
        for event in [&reply, &withdrawn, &interrupted] {
            store.append(event, false, AppendExtras::default()).unwrap();
        }
        let read = read_transcript_events(store.conn(), "t", 0, i64::MAX as u64, 10).unwrap();
        assert_eq!(
            read.iter().map(|e| e.kind()).collect::<Vec<_>>(),
            ["agent.text", "turn.withdrawn", "turn.interrupted"]
        );
    }

    /// A transcript page holds the thinking and final texts, never the streamed deltas.
    #[test]
    fn transcript_reads_thinking_but_not_deltas() {
        use twr_core::event::AgentThinking;
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("twr.db")).unwrap();
        let thinking = ev(
            "t",
            1,
            EventBody::AgentThinking(AgentThinking {
                text: "weighing it".into(),
                ..Default::default()
            }),
        );
        let delta = ev(
            "t",
            2,
            EventBody::AgentText(AgentText {
                text: "part".into(),
                delta: true,
                ..Default::default()
            }),
        );
        let reply = ev("t", 3, text("done"));
        for event in [&thinking, &delta, &reply] {
            store.append(event, false, AppendExtras::default()).unwrap();
        }
        let read = read_transcript_events(store.conn(), "t", 0, i64::MAX as u64, 10).unwrap();
        assert_eq!(
            read.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            [thinking.id.as_str(), reply.id.as_str()]
        );
    }

    /// The per-kind lookups find the newest (or first) match, also when a later turn or
    /// another thread has events of the kind, and only final texts count as replies.
    #[test]
    fn kind_lookups_read_the_matching_events() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("twr.db")).unwrap();
        let at = |thread: &str, seq: u64, turn: u64, body: EventBody| {
            Event::new(thread, seq, Some(turn), Source::Hub, body)
        };
        let partial = |t: &str| {
            EventBody::AgentText(AgentText {
                text: t.into(),
                ..Default::default()
            })
        };
        let started = || EventBody::ThreadStarted(SessionPayload::default());
        let log = [
            at("t1", 1, 1, started()),
            at("t1", 2, 1, text("one")),
            at("t1", 3, 1, partial("one, more")),
            at("t1", 4, 2, started()),
            at("t1", 5, 2, partial("two")),
            at("t2", 1, 1, text("other")),
            at("t1", 6, 3, started()),
            at("t1", 7, 3, text("three")),
            at("t1", 8, 3, text("three, again")),
            at("t1", 9, 3, text("")),
            at("t1", 10, 3, text(" \t\n\u{2003}")),
            at("t1", 11, 4, text(" \t\n\u{a0}")),
        ];
        for e in &log {
            s.append(e, false, AppendExtras::default()).unwrap();
        }
        let c = s.conn();
        let seq = |e: Option<Event>| e.map(|e| e.seq);
        let seqs = |es: Vec<Event>| es.into_iter().map(|e| e.seq).collect::<Vec<_>>();
        let kind = "thread.started";
        assert_eq!(seq(last_of_kind(c, "t1", None, kind).unwrap()), Some(6));
        assert_eq!(seq(last_of_kind(c, "t1", Some(2), kind).unwrap()), Some(4));
        assert_eq!(seq(last_of_kind(c, "t1", Some(9), kind).unwrap()), None);
        assert_eq!(seq(last_of_kind(c, "t3", None, kind).unwrap()), None);
        assert_eq!(seq(first_of_kind(c, "t1", kind).unwrap()), Some(1));
        assert_eq!(seq(first_of_kind(c, "t2", kind).unwrap()), None);
        assert_eq!(seq(last_final_text(c, "t1", 1).unwrap()), Some(2));
        assert_eq!(seq(last_final_text(c, "t1", 2).unwrap()), None);
        assert_eq!(seq(last_final_text(c, "t1", 3).unwrap()), Some(8));
        assert_eq!(seq(last_final_text(c, "t1", 4).unwrap()), None);
        assert_eq!(seq(latest_final_text(c, "t1").unwrap()), Some(8));
        assert_eq!(
            seqs(turn_final_page(c, "t1", 3, 1..=i64::MAX as u64, false, 9).unwrap()),
            [8, 7]
        );
        assert_eq!(seqs(speakable_finals(c, "t1", None, 9).unwrap()), [8, 7, 2]);
        assert_eq!(seq(latest_final_text(c, "t2").unwrap()), Some(1));
        assert_eq!(seq(latest_final_text(c, "t3").unwrap()), None);
        assert_eq!(seqs(latest_of_kind(c, "t1", kind, 2).unwrap()), [6, 4]);
        assert_eq!(
            seqs(latest_of_kind(c, "t1", "agent.text", 9).unwrap()),
            [11, 10, 9, 8, 7, 5, 3, 2]
        );
        assert_eq!(seqs_of_kind(c, "t1", kind).unwrap(), [6, 4, 1]);
        assert_eq!(event_at(c, "t1", 7).unwrap(), Some(log[7].clone()));
        assert_eq!(event_at(c, "t1", 12).unwrap(), None);
    }

    /// `decision.made` items, newest first, before a control position, at most so many; read
    /// off the kind's rows of `events_kind_turn`, never a walk of the control stream.
    #[test]
    fn decisions_are_read_newest_first_from_the_kind_index() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("twr.db")).unwrap();
        let decision = |chosen: &str| {
            EventBody::DecisionMade(twr_core::event::DecisionMade {
                chosen: chosen.into(),
                ..Default::default()
            })
        };
        let mut seqs: std::collections::HashMap<&str, u64> = Default::default();
        let mut put = |s: &mut Store, thread: &'static str, body: EventBody| {
            let seq = seqs.entry(thread).or_default();
            *seq += 1;
            let e = ev(thread, *seq, body);
            let control = e.is_control();
            s.append(&e, control, AppendExtras::default()).unwrap()
        };
        let mut decided = Vec::new();
        for i in 0..10 {
            let thread = if i % 2 == 0 { "t1" } else { "t2" };
            put(&mut s, thread, text("noise"));
            put(&mut s, thread, EventBody::TurnEnded(Default::default()));
            let g = put(&mut s, thread, decision(&format!("d{i}"))).unwrap();
            decided.push((g, format!("d{i}")));
        }
        let read = |before: u64, limit: usize| -> Vec<(u64, String)> {
            read_decisions(s.conn(), before, limit)
                .unwrap()
                .into_iter()
                .map(|(g, e)| match e.body {
                    EventBody::DecisionMade(d) => (g, d.chosen),
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        let newest: Vec<(u64, String)> = decided.iter().rev().cloned().collect();
        assert_eq!(read(u64::MAX, 100), newest);
        assert_eq!(read(u64::MAX, 3), newest[..3]);
        // Strictly before: the decision at `before` is not read.
        let at = decided[6].0;
        assert_eq!(read(at, 2), [decided[5].clone(), decided[4].clone()]);
        assert_eq!(read(decided[0].0, 5), []);
        let mut st = s
            .conn()
            .prepare(&format!("EXPLAIN QUERY PLAN {}", decisions_sql("e.id")))
            .unwrap();
        let plan: Vec<String> = st
            .query_map(params![1, 1], |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let plan = plan.join("\n");
        assert!(
            plan.contains("USING INDEX events_kind_turn (kind=?)"),
            "{plan}"
        );
        assert!(!plan.contains("SCAN "), "{plan}");
    }

    /// Every per-kind lookup of one thread goes through `events_kind_turn` (then reads the
    /// events it picked by primary key), never through a walk of the thread's events.
    #[test]
    fn kind_lookups_use_the_kind_index() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("twr.db")).unwrap();
        for sql in [
            LAST_OF_KIND_IN_TURN,
            LAST_OF_KIND,
            FIRST_OF_KIND,
            LAST_FINAL_TEXT,
            LATEST_FINAL_TEXT,
            LATEST_OF_KIND,
            SEQS_OF_KIND,
            TURN_REACTIONS,
            TURN_START,
        ] {
            let mut st = s
                .conn()
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap();
            let args = ["k", "t", "1"].into_iter().take(st.parameter_count());
            let plan: Vec<String> = st
                .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let plan = plan.join("\n");
            assert!(
                plan.contains("USING INDEX events_kind_turn (kind=? AND thread=?"),
                "{sql}:\n{plan}"
            );
            assert!(
                !plan
                    .lines()
                    .any(|line| line.starts_with("SCAN ")
                        && !line.contains("json_each VIRTUAL TABLE")),
                "{sql}:\n{plan}"
            );
            assert!(!plan.contains("(thread=?)"), "{sql}:\n{plan}");
            // The latest reply in any turn is read off the index's turn order: only the
            // texts of the newest turns are read and sorted (by `seq`, within a turn), never
            // all of the thread's.
            if sql == LATEST_FINAL_TEXT {
                assert!(plan.contains("USE TEMP B-TREE FOR "), "{sql}:\n{plan}");
                assert!(
                    !plan.contains("USE TEMP B-TREE FOR ORDER BY"),
                    "{sql}:\n{plan}"
                );
            }
        }
    }

    fn query_plan(conn: &Connection, sql: &str, args: &[&dyn rusqlite::ToSql]) -> String {
        let mut st = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let plan: Vec<String> = st
            .query_map(args, |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        plan.join("\n")
    }

    /// A search across threads walks the id index backwards from its cursor and stops at its
    /// limit; one in a thread walks `events_thread_id`. Neither reads every event of the
    /// searched kinds and sorts them, as a plan through `events_kind_turn` would.
    #[test]
    fn search_walks_the_id_order() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("twr.db")).unwrap();
        let none: Option<&str> = None;
        let all = query_plan(s.conn(), SEARCH_ALL, &[&"z", &none, &513]);
        assert!(
            all.contains("USING INDEX sqlite_autoindex_events_1 (id<?)"),
            "{all}"
        );
        assert!(!all.contains("TEMP B-TREE"), "{all}");
        assert!(!all.contains("events_kind_turn"), "{all}");
        let one = query_plan(s.conn(), SEARCH_THREAD, &[&"z", &"t", &513]);
        assert!(
            one.contains("USING INDEX events_thread_id (thread=? AND id<?)"),
            "{one}"
        );
        assert!(!one.contains("TEMP B-TREE"), "{one}");
    }

    /// A thread's latest name and the turn a message started are read off
    /// `events_kind_turn`, never by walking the thread's whole primary key backwards.
    #[test]
    fn name_and_message_turn_use_the_kind_index() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("twr.db")).unwrap();
        for (sql, args) in [
            (LATEST_THREAD_NAME, &[&"t" as &dyn rusqlite::ToSql][..]),
            (TURN_OF_MESSAGE, &[&"t" as &dyn rusqlite::ToSql, &1][..]),
        ] {
            let plan = query_plan(s.conn(), sql, args);
            assert!(
                plan.contains("USING INDEX events_kind_turn (kind=? AND thread=?)"),
                "{sql}:\n{plan}"
            );
            assert!(!plan.contains("PRIMARY KEY"), "{sql}:\n{plan}");
            assert!(!plan.contains("SCAN "), "{sql}:\n{plan}");
        }
    }

    /// [`latest_final_text`] reads the texts of the newest turns only: on a thread of 5000
    /// replies whose last turn has a partial text alone, it takes about as many steps as on
    /// a thread of one.
    #[test]
    fn latest_final_text_reads_the_newest_turns_only() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("twr.db")).unwrap();
        let fill = |thread: &str, turns: u32| {
            s.conn()
                .execute(
                    "INSERT INTO events (thread, seq, id, v, ts, turn, source, kind, data)
                     WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?2)
                     SELECT ?1, i, ?1 || '-' || i, 1, '2026-10-21T00:00:00Z', i, 'adapter:fake',
                     'agent.text', json_object('text', 'reply ' || i, 'final', json(i < ?2))
                     FROM n",
                    params![thread, turns + 1],
                )
                .unwrap();
        };
        fill("big", 5000);
        fill("small", 1);
        let steps = |thread: &str| {
            let mut st = s.conn().prepare(LATEST_FINAL_TEXT).unwrap();
            let seq: i64 = st.query_row(params![thread], |r| r.get(1)).unwrap();
            (seq, st.get_status(rusqlite::StatementStatus::VmStep))
        };
        let (big, small) = (steps("big"), steps("small"));
        assert_eq!((big.0, small.0), (5000, 1));
        assert!(big.1 < 2 * small.1 + 100, "{big:?} {small:?}");
    }

    #[test]
    fn triggers_reject_update_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        let mut s = Store::open(&path).unwrap();
        s.append(&ev("t1", 1, text("x")), true, AppendExtras::default())
            .unwrap();
        let conn = connect(&path).unwrap();
        for sql in [
            "UPDATE events SET data = '{}'",
            "DELETE FROM events",
            "UPDATE control SET seq = 9",
            "DELETE FROM control",
        ] {
            let err = conn.execute(sql, []).unwrap_err().to_string();
            assert!(err.contains("append-only"), "{sql}: {err}");
        }
        assert_eq!(s.load_all().unwrap().len(), 1);
    }

    /// Of the events, only agent ones may be deleted (`hub::prune` archives them): a control
    /// event, or another kind that is not on the control stream, never; an agent event stored
    /// as a control item (which the hub never does) neither.
    #[test]
    fn only_agent_events_may_be_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        let mut s = Store::open(&path).unwrap();
        let started = EventBody::TurnStarted(Default::default());
        s.append(&ev("t1", 1, started), true, AppendExtras::default())
            .unwrap();
        s.append(&ev("t1", 2, text("a")), false, AppendExtras::default())
            .unwrap();
        s.append(&ev("t1", 3, text("b")), true, AppendExtras::default())
            .unwrap();
        let limits = EventBody::RuntimeLimits(Default::default());
        s.append(&ev("t1", 4, limits), false, AppendExtras::default())
            .unwrap();
        let conn = connect(&path).unwrap();
        for seq in [1, 3, 4] {
            let err = conn
                .execute("DELETE FROM events WHERE seq = ?1", [seq])
                .unwrap_err()
                .to_string();
            assert!(err.contains("append-only"), "{seq}: {err}");
        }
        assert_eq!(
            conn.execute("DELETE FROM events WHERE seq = 2", [])
                .unwrap(),
            1
        );
        let seqs: Vec<u64> = s.load_all().unwrap().iter().map(|e| e.seq).collect();
        assert_eq!(seqs, [1, 3, 4]);
    }

    /// A database a development build of accounts marked with 9 when 9 meant account data
    /// (schema 8's tables, no `checkpoints`) gets 9's tables when it is opened, and stays at
    /// 9 until its replay finds the account data (`Store::fence_accounts`).
    #[test]
    fn an_early_accounts_database_at_9_gets_the_checkpoints() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        {
            let conn = connect(&path).unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            for schema in [REMOTE_OUTBOX, SCHEMA_4, SCHEMA_5, SCHEMA_6] {
                conn.execute_batch(schema).unwrap();
            }
            conn.pragma_update(None, "user_version", 9).unwrap();
        }
        let mut s = Store::open(&path).unwrap();
        assert!(checkpoints(s.conn()).unwrap().is_empty());
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        s.append(&ev("t1", 1, text("a")), false, AppendExtras::default())
            .unwrap();
        assert_eq!(s.conn().execute("DELETE FROM events", []).unwrap(), 1);
        s.fence_accounts().unwrap();
        drop(s);
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), ACCOUNTS_SCHEMA_VERSION);
        assert!(checkpoints(s.conn()).unwrap().is_empty());
        assert!(is_own_schema(SCHEMA_VERSION) && is_own_schema(ACCOUNTS_SCHEMA_VERSION));
        assert!(!is_own_schema(SCHEMA_VERSION - 1) && !is_own_schema(ACCOUNTS_SCHEMA_VERSION + 1));
    }

    /// A schema 9 database made before agent events could be deleted gets the new trigger
    /// when it is opened.
    #[test]
    fn an_early_schema_9_database_gets_the_prune_trigger() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        {
            let conn = connect(&path).unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            for schema in [REMOTE_OUTBOX, SCHEMA_4, SCHEMA_5, SCHEMA_6, SCHEMA_9] {
                conn.execute_batch(schema).unwrap();
            }
            conn.pragma_update(None, "user_version", 9).unwrap();
        }
        let mut s = Store::open(&path).unwrap();
        s.append(&ev("t1", 1, text("a")), false, AppendExtras::default())
            .unwrap();
        assert_eq!(s.conn().execute("DELETE FROM events", []).unwrap(), 1);
    }

    #[test]
    fn blobs_and_dequeue_commit_with_the_event() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        let mut s = Store::open(&path).unwrap();
        let id = s
            .enqueue_prompt("t1", "hello", TurnFrom::User, None, &Source::Hub, 0)
            .unwrap();
        assert_eq!(s.pending_count("t1").unwrap(), 1);
        assert_eq!(s.threads_with_pending().unwrap(), vec!["t1".to_string()]);
        let staged = StagedBlobs::default();
        let r = staged.put(b"big").unwrap();
        let blobs = staged.take();
        s.append(
            &ev("t1", 1, text("x")),
            true,
            AppendExtras {
                blobs: &blobs,
                dequeue: Some(id),
            },
        )
        .unwrap();
        assert_eq!(s.pending_count("t1").unwrap(), 0);
        let bs = SqliteBlobStore::open(&path).unwrap();
        assert_eq!(bs.get(&r).unwrap(), Some(b"big".to_vec()));
        // Ranged reads.
        let conn = s.conn();
        assert_eq!(
            get_blob_chunk(conn, &r, 0, 2).unwrap(),
            Some((3, b"bi".to_vec()))
        );
        assert_eq!(
            get_blob_chunk(conn, &r, 2, 10).unwrap(),
            Some((3, b"g".to_vec()))
        );
        assert_eq!(
            get_blob_chunk(conn, &r, 3, 10).unwrap(),
            Some((3, Vec::new()))
        );
        assert_eq!(get_blob_chunk(conn, "sha256:none", 0, 1).unwrap(), None);
        // A failed append rolls back its dequeue and blobs.
        let id2 = s
            .enqueue_prompt("t1", "again", TurnFrom::User, None, &Source::Hub, 7)
            .unwrap();
        let staged = StagedBlobs::default();
        let r2 = staged.put(b"other").unwrap();
        let blobs = staged.take();
        let dup = ev("t1", 1, text("dup"));
        assert!(s
            .append(
                &dup,
                true,
                AppendExtras {
                    blobs: &blobs,
                    dequeue: Some(id2),
                },
            )
            .is_err());
        assert_eq!(s.pending_count("t1").unwrap(), 1);
        assert_eq!(bs.get(&r2).unwrap(), None);
        let p = s.next_pending("t1").unwrap().unwrap();
        assert_eq!((p.id, p.prompt.as_str()), (id2, "again"));
        assert_eq!(p.said_after, Some(7));
        assert_eq!(s.clear_pending("t1").unwrap(), 1);
        assert!(s.next_pending("t1").unwrap().is_none());
    }

    #[test]
    fn batches_commit_all_or_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        let mut s = Store::open(&path).unwrap();
        s.append(&ev("t1", 1, text("x")), true, AppendExtras::default())
            .unwrap();
        let prompt = |said_after| NewPrompt {
            thread: "t2".into(),
            prompt: "go".into(),
            from: TurnFrom::User,
            routed_by: Some("d1".into()),
            source: Source::Hub,
            said_after,
            user_send: false,
        };
        let a = ev("hub", 1, text("a"));
        let b = ev("hub", 2, text("b"));
        let committed = s
            .append_batch(AppendBatch {
                events: vec![(&a, true), (&b, false)],
                data: &[],
                blobs: &[],
                dequeue: None,
                withdraw: &[],
                enqueue: vec![prompt(None), prompt(Some(1))],
                runner_ack: None,
                defer_sync: false,
                remote_cmds: &[],
                remote_done: &[],
                stop_requests: &[],
                drop_queues: &[],
            })
            .unwrap();
        assert_eq!(committed.gseqs, vec![Some(2), None]);
        assert_eq!(committed.queued.len(), 2);
        // `said_after: None` is the head after the batch's events.
        let p = s.next_pending("t2").unwrap().unwrap();
        assert_eq!(
            (p.said_after, p.routed_by.as_deref()),
            (Some(2), Some("d1"))
        );
        // A failing event (duplicate seq) rolls back the events before it, the dequeue and the
        // queued prompts.
        let c = ev("hub", 3, text("c"));
        let dup = ev("t1", 1, text("dup"));
        assert!(s
            .append_batch(AppendBatch {
                events: vec![(&c, true), (&dup, true)],
                data: &[],
                blobs: &[],
                dequeue: Some(p.id),
                withdraw: &[],
                enqueue: vec![prompt(None)],
                runner_ack: None,
                defer_sync: false,
                remote_cmds: &[],
                remote_done: &[],
                stop_requests: &[],
                drop_queues: &[],
            })
            .is_err());
        assert_eq!(s.load_all().unwrap().len(), 3);
        assert_eq!(s.control_head().unwrap(), 2);
        assert_eq!(s.pending_count("t2").unwrap(), 2);
    }

    #[test]
    fn runner_acks_commit_with_their_events() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("twr.db")).unwrap();
        let ack = |rseq| RunnerAck {
            box_name: "gpu".into(),
            thread: "t1".into(),
            rseq,
        };
        assert_eq!(s.runner_ack("gpu", "t1").unwrap(), 0);
        let a = Event::new(
            "t1",
            1,
            None,
            Source::Hub,
            EventBody::AgentText(Default::default()),
        );
        let a1 = ack(1);
        s.append_batch(AppendBatch {
            events: vec![(&a, false)],
            runner_ack: Some(&a1),
            defer_sync: false,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(s.runner_ack("gpu", "t1").unwrap(), 1);
        // A failing batch (duplicate seq) leaves the watermark alone.
        let a2 = ack(2);
        assert!(s
            .append_batch(AppendBatch {
                events: vec![(&a, false)],
                runner_ack: Some(&a2),
                defer_sync: false,
                ..Default::default()
            })
            .is_err());
        assert_eq!(s.runner_ack("gpu", "t1").unwrap(), 1);
        // An ack alone (a frame that adds no event); watermarks never go back.
        s.append_batch(AppendBatch {
            runner_ack: Some(&a2),
            defer_sync: false,
            ..Default::default()
        })
        .unwrap();
        let a0 = ack(0);
        s.append_batch(AppendBatch {
            runner_ack: Some(&a0),
            defer_sync: false,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            s.runner_watermarks("gpu")
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            vec![("t1".to_string(), 2)]
        );
        assert!(s.runner_watermarks("other").unwrap().is_empty());
    }

    /// A box's generation is made once, on first use; forgetting the box deletes its
    /// watermarks (only its own) and gives it a new generation, marked forgotten, in one
    /// transaction; only a runner's taking that very generation clears the mark. A database
    /// from before the table (schema 9 as an older twr leaves it) gets it when it opens.
    #[test]
    fn a_forgotten_box_loses_its_watermarks_with_a_new_generation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        let s = Store::open(&path).unwrap();
        // As an older twr leaves it: no `runner_boxes`.
        s.conn.execute_batch("DROP TABLE runner_boxes").unwrap();
        drop(s);
        let mut s = Store::open(&path).unwrap();
        assert!(s.runner_boxes().unwrap().is_empty());
        for (b, t) in [("gpu", "t1"), ("gpu", "t2"), ("cpu", "t1")] {
            let a = RunnerAck {
                box_name: b.into(),
                thread: t.into(),
                rseq: 3,
            };
            s.append_batch(AppendBatch {
                runner_ack: Some(&a),
                defer_sync: false,
                ..Default::default()
            })
            .unwrap();
        }
        let fresh = |g: &'static str| move || Ok(g.to_string());
        let g1 = s.runner_box("gpu", fresh("g1")).unwrap();
        assert_eq!(
            g1,
            RunnerBox {
                generation: "g1".into(),
                forgotten: false
            }
        );
        assert_eq!(s.runner_box("gpu", fresh("other")).unwrap(), g1);
        assert_eq!(s.forget_runner_box("gpu", "g2").unwrap(), 2);
        assert!(s.runner_watermarks("gpu").unwrap().is_empty());
        assert_eq!(s.runner_watermarks("cpu").unwrap().len(), 1);
        let g2 = RunnerBox {
            generation: "g2".into(),
            forgotten: true,
        };
        assert_eq!(s.runner_box_of("gpu").unwrap(), Some(g2.clone()));
        assert!(!s.confirm_runner_box("gpu", "g1").unwrap());
        assert_eq!(s.runner_box_of("gpu").unwrap(), Some(g2));
        assert!(s.confirm_runner_box("gpu", "g2").unwrap());
        assert!(!s.confirm_runner_box("gpu", "g2").unwrap());
        assert_eq!(
            s.runner_box("gpu", fresh("other")).unwrap(),
            RunnerBox {
                generation: "g2".into(),
                forgotten: false
            }
        );
        // A box never seen, forgotten (removed before it was ever welcomed): a row of its own.
        assert_eq!(s.forget_runner_box("old", "g3").unwrap(), 0);
        assert_eq!(
            s.runner_boxes()
                .unwrap()
                .into_iter()
                .map(|(b, g)| (b, g.forgotten))
                .collect::<Vec<_>>(),
            [("gpu".to_string(), false), ("old".to_string(), true)]
        );
    }

    /// Only a row the user sent counts as a send after a crash, by the head it was queued
    /// at, not by its `said_after` (which `say` caps at what the user had seen).
    #[test]
    fn only_the_users_own_sends_count_as_sent_since() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("twr.db")).unwrap();
        for seq in 1..=3 {
            s.append(&ev("t1", seq, text("x")), true, AppendExtras::default())
                .unwrap();
        }
        let prompt = |from, user_send| NewPrompt {
            thread: "t1".into(),
            prompt: "go".into(),
            from,
            routed_by: None,
            source: Source::User("tui".into()),
            said_after: Some(0),
            user_send,
        };
        let batch = |enqueue| AppendBatch {
            events: vec![],
            data: &[],
            blobs: &[],
            dequeue: None,
            withdraw: &[],
            enqueue,
            runner_ack: None,
            defer_sync: false,
            remote_cmds: &[],
            remote_done: &[],
            stop_requests: &[],
            drop_queues: &[],
        };
        // A job's wake, the orchestrator's send, a user's prompt that waited for other
        // threads: queued after the crash at gseq 2, none of them the user's send.
        let others = s
            .append_batch(batch(vec![
                prompt(TurnFrom::Runtime, false),
                prompt(TurnFrom::Orchestrator, false),
                prompt(TurnFrom::User, false),
            ]))
            .unwrap();
        assert!(!s.user_sent_since("t1", 2).unwrap());
        assert!(!s.is_user_send(others.queued[2]).unwrap());
        // The user's send, its `said_after` capped before the crash.
        let sent = s
            .append_batch(batch(vec![prompt(TurnFrom::User, true)]))
            .unwrap();
        assert!(s.is_user_send(sent.queued[0]).unwrap());
        assert!(s.user_sent_since("t1", 2).unwrap());
        assert!(s.user_sent_since("t1", 3).unwrap());
        assert!(!s.user_sent_since("t1", 4).unwrap());
        assert!(!s.user_sent_since("t2", 0).unwrap());
        // Sent now after another crash: the user's earlier mark moves up, never back.
        assert!(s.mark_user_sent(sent.queued[0], 9).unwrap());
        assert!(s.user_sent_since("t1", 9).unwrap());
        assert!(!s.mark_user_sent(sent.queued[0], 5).unwrap());
        assert!(s.user_sent_since("t1", 9).unwrap());
    }

    fn user_version(s: &Store) -> i32 {
        s.schema_version().unwrap()
    }

    fn created(account: Option<&str>) -> EventBody {
        let twr = match account {
            Some(a) => serde_json::json!({ "role": "worker", "account": a }),
            None => serde_json::json!({ "role": "worker" }),
        };
        let mut ext = serde_json::Map::new();
        ext.insert("twr".into(), twr);
        EventBody::ThreadCreated(twr_core::event::ThreadCreated {
            name: "w".into(),
            box_name: "local".into(),
            runtime: "claude-code".into(),
            ext: Some(ext),
            ..Default::default()
        })
    }

    /// A database without account data keeps schema 9 (an older twr still opens it); the
    /// first event with account data raises it to 10 in its own transaction, which a twr that
    /// knows only 9 refuses. A failed append raises nothing.
    #[test]
    fn account_data_raises_the_schema_version() {
        use twr_core::event::{AccountAdded, AccountRemoved, AccountStatus, ThreadModelChanged};
        // What raises it, and what does not.
        let at = |body: EventBody| ev("t1", 1, body);
        for body in [
            EventBody::AccountAdded(AccountAdded {
                runtime: "claude-code".into(),
                account: "work".into(),
                ..Default::default()
            }),
            EventBody::AccountRemoved(AccountRemoved {
                runtime: "claude-code".into(),
                account: "work".into(),
                ..Default::default()
            }),
            EventBody::AccountStatus(AccountStatus {
                runtime: "claude-code".into(),
                account: "work".into(),
                ..Default::default()
            }),
            created(Some("work")),
            EventBody::ThreadModelChanged(ThreadModelChanged {
                account_changed: true,
                account: None,
                previous_account: Some("work".into()),
                ..Default::default()
            }),
        ] {
            assert!(account_dependent(&at(body.clone())), "{body:?}");
        }
        for body in [
            created(None),
            EventBody::ThreadModelChanged(ThreadModelChanged {
                model: Some("opus".into()),
                ..Default::default()
            }),
            EventBody::ThreadStarted(SessionPayload::default()),
            text("account"),
        ] {
            assert!(!account_dependent(&at(body.clone())), "{body:?}");
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        let mut s = Store::open(&path).unwrap();
        assert_eq!(user_version(&s), SCHEMA_VERSION);
        // A native-only log: still 9.
        s.append(&ev("t1", 1, created(None)), true, Default::default())
            .unwrap();
        s.append(&ev("t1", 2, text("hi")), false, Default::default())
            .unwrap();
        assert_eq!(user_version(&s), SCHEMA_VERSION);
        drop(s);
        let mut s = Store::open(&path).unwrap();
        assert_eq!(user_version(&s), SCHEMA_VERSION);
        // A batch whose account event fails to commit (a duplicate seq after it) leaves the
        // version alone with the rest of the batch.
        let dup = ev("t1", 2, text("again"));
        let named = ev("t2", 1, created(Some("work")));
        assert!(s
            .append_batch(AppendBatch {
                events: vec![(&named, true), (&dup, false)],
                ..Default::default()
            })
            .is_err());
        assert_eq!(user_version(&s), SCHEMA_VERSION);
        // A thread on a named account raises it, with the event.
        s.append(&named, true, Default::default()).unwrap();
        assert_eq!(user_version(&s), ACCOUNTS_SCHEMA_VERSION);
        drop(s);
        // This twr opens it again; one that knows only 9 refuses it.
        let s = Store::open(&path).unwrap();
        assert_eq!(user_version(&s), ACCOUNTS_SCHEMA_VERSION);
        assert_eq!(s.load_all().unwrap().len(), 3);
        drop(s);
        let e = check_version(ACCOUNTS_SCHEMA_VERSION, SCHEMA_VERSION).unwrap_err();
        assert_eq!(
            e.to_string(),
            "database schema version 10 is newer than this twr (9)"
        );
        assert!(check_version(SCHEMA_VERSION, SCHEMA_VERSION).is_ok());
        // ...as a 9-only twr's `migrate` does on the real file.
        let v: i32 = connect(&path)
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert!(check_version(v, SCHEMA_VERSION).is_err());
        // A version newer than this twr knows is refused at open.
        connect(&path)
            .unwrap()
            .pragma_update(None, "user_version", ACCOUNTS_SCHEMA_VERSION + 1)
            .unwrap();
        let e = Store::open(&path).unwrap_err();
        assert!(
            e.to_string()
                .contains("database schema version 11 is newer than this twr (10)"),
            "{e:#}"
        );

        // An account event alone raises it too, and so does an explicit fence (the hub's
        // replay of account data recorded before the fence); both only ever raise it.
        let path = dir.path().join("b.db");
        let mut s = Store::open(&path).unwrap();
        let added = ev(
            "hub",
            1,
            EventBody::AccountAdded(AccountAdded {
                runtime: "codex".into(),
                account: "side".into(),
                dir: Some("/acc/side".into()),
                ..Default::default()
            }),
        );
        s.append(&added, true, Default::default()).unwrap();
        assert_eq!(user_version(&s), ACCOUNTS_SCHEMA_VERSION);
        s.fence_accounts().unwrap();
        assert_eq!(user_version(&s), ACCOUNTS_SCHEMA_VERSION);
        let path = dir.path().join("c.db");
        let mut s = Store::open(&path).unwrap();
        s.fence_accounts().unwrap();
        assert_eq!(user_version(&s), ACCOUNTS_SCHEMA_VERSION);
    }

    #[test]
    fn schema_1_databases_migrate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        {
            // A schema-1 database with a queued prompt.
            let conn = connect(&path).unwrap();
            let v1 = SCHEMA.replace(",\n    said_after INTEGER,\n    user_sent INTEGER", "");
            assert_ne!(v1, SCHEMA);
            conn.execute_batch(&v1).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute(
                "INSERT INTO pending_prompts (thread, prompt, from_, routed_by, source, queued_at)
                 VALUES ('t1', 'old', 'user', NULL, 'hub', '2026-01-01T00:00:00.000Z')",
                [],
            )
            .unwrap();
        }
        let mut s = Store::open(&path).unwrap();
        let v: i32 = s
            .conn()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION);
        // The old row has no arrival point (the relay guard treats it as unknown).
        let p = s.next_pending("t1").unwrap().unwrap();
        assert_eq!((p.prompt.as_str(), p.said_after), ("old", None));
        s.enqueue_prompt("t1", "new", TurnFrom::User, None, &Source::Hub, 3)
            .unwrap();
        s.clear_pending("t1").unwrap();
        drop(s);
        // Reopening a migrated database is a no-op.
        Store::open(&path).unwrap();
    }

    /// A schema-7 database gains `user_sent`; its queued rows count as no user's send (a crash
    /// hold they would have released stays until the user sends again).
    #[test]
    fn schema_7_databases_migrate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        {
            let conn = connect(&path).unwrap();
            let v7 = SCHEMA.replace(",\n    user_sent INTEGER", "");
            assert_ne!(v7, SCHEMA);
            conn.execute_batch(&v7).unwrap();
            for schema in [REMOTE_OUTBOX, SCHEMA_4, SCHEMA_5, SCHEMA_6] {
                conn.execute_batch(schema).unwrap();
            }
            conn.pragma_update(None, "user_version", 7).unwrap();
            conn.execute(
                "INSERT INTO pending_prompts
                     (thread, prompt, from_, routed_by, source, queued_at, said_after)
                 VALUES ('t1', 'old', 'user', NULL, 'user:tui', '2026-01-01T00:00:00.000Z', 5)",
                [],
            )
            .unwrap();
        }
        let s = Store::open(&path).unwrap();
        let p = s.next_pending("t1").unwrap().unwrap();
        assert_eq!((p.prompt.as_str(), p.said_after), ("old", Some(5)));
        assert!(!s.is_user_send(p.id).unwrap());
        assert!(!s.user_sent_since("t1", 0).unwrap());
        drop(s);
        Store::open(&path).unwrap();
    }

    /// A schema 8 database gets `checkpoints` (and keeps `pending_prompts.user_sent`, which it
    /// had already); a new one has it from the start.
    #[test]
    fn schema_8_databases_migrate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        {
            let conn = connect(&path).unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            for schema in [REMOTE_OUTBOX, SCHEMA_4, SCHEMA_5, SCHEMA_6] {
                conn.execute_batch(schema).unwrap();
            }
            conn.pragma_update(None, "user_version", 8).unwrap();
        }
        for path in [path, dir.path().join("new.db")] {
            let s = Store::open(&path).unwrap();
            let v: i32 = s
                .conn()
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap();
            assert_eq!(v, SCHEMA_VERSION);
            assert!(checkpoints(s.conn()).unwrap().is_empty());
            drop(s);
            Store::open(&path).unwrap();
        }
    }

    /// Checkpoints: listed newest first without their state, the newest
    /// [`CHECKPOINTS_KEPT`] of each of the [`CHECKPOINT_BUILDS_KEPT`] newest builds kept,
    /// dropped all at once; an event's place found by its id.
    #[test]
    fn checkpoints_keep_the_newest_two_of_each_recent_build() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("twr.db")).unwrap();
        let control = ev("t", 1, text("hi"));
        let agent = ev("t", 2, text("there"));
        s.append(&control, true, AppendExtras::default()).unwrap();
        s.append(&agent, false, AppendExtras::default()).unwrap();
        assert_eq!(
            event_position(s.conn(), &control.id).unwrap(),
            Some((1, Some(1)))
        );
        assert_eq!(
            event_position(s.conn(), &agent.id).unwrap(),
            Some((2, None))
        );
        assert_eq!(event_position(s.conn(), "nope").unwrap(), None);
        assert_eq!(events_after(s.conn(), None).unwrap(), 2);
        assert_eq!(events_after(s.conn(), Some(1)).unwrap(), 1);
        assert_eq!(load_with_gseq(s.conn(), Some(1)).unwrap().len(), 1);
        let ids: Vec<i64> = (0..3u8)
            .map(|i| {
                insert_checkpoint(
                    s.conn(),
                    &NewCheckpoint {
                        format: 1,
                        build: "b",
                        config: "c",
                        gseq: 1,
                        last_event: &control.id,
                        checksum: "x",
                        state: &[i],
                    },
                )
                .unwrap()
            })
            .collect();
        let kept = checkpoints(s.conn()).unwrap();
        assert_eq!(kept.len(), CHECKPOINTS_KEPT);
        assert_eq!(
            kept.iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![ids[2], ids[1]]
        );
        assert_eq!((kept[0].bytes, kept[0].gseq), (1, 1));
        assert_eq!(checkpoint_state(s.conn(), ids[2]).unwrap(), Some(vec![2]));
        assert_eq!(checkpoint_state(s.conn(), ids[0]).unwrap(), None);
        // Per build: another build's checkpoint (one written for a build installed next to a
        // running hub) outlives the running build's next ones; the build whose newest is
        // oldest goes once more builds than kept have one.
        let put = |build: &str| {
            insert_checkpoint(
                s.conn(),
                &NewCheckpoint {
                    format: 1,
                    build,
                    config: "c",
                    gseq: 1,
                    last_event: &control.id,
                    checksum: "x",
                    state: &[9],
                },
            )
            .unwrap()
        };
        let new = put("new");
        let b3 = put("b");
        let b4 = put("b");
        let ids_of = |s: &Store| {
            checkpoints(s.conn())
                .unwrap()
                .iter()
                .map(|m| m.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids_of(&s), vec![b4, b3, new]);
        let x = put("x");
        let y = put("y");
        // Builds by newest checkpoint: y, x, b, new: "new" goes.
        assert_eq!(ids_of(&s), vec![y, x, b4, b3]);
        assert_eq!(drop_checkpoints(s.conn()).unwrap(), 4);
        assert!(checkpoints(s.conn()).unwrap().is_empty());
    }

    #[test]
    fn stop_requests_and_spawn_intents_end_with_the_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("twr.db")).unwrap();
        s.enqueue_prompt("t1", "later", TurnFrom::User, None, &Source::Hub, 0)
            .unwrap();
        let stop = RemoteCmd {
            box_name: "gpu".into(),
            cmd_id: "stop:t1:1".into(),
            thread: "t1".into(),
            turn: None,
            op: r#"{"type":"stop"}"#.into(),
        };
        let batch = AppendBatch {
            events: vec![],
            data: &[],
            blobs: &[],
            dequeue: None,
            withdraw: &[],
            enqueue: vec![],
            runner_ack: None,
            defer_sync: false,
            remote_cmds: std::slice::from_ref(&stop),
            remote_done: &[],
            stop_requests: &["t1".to_string()],
            drop_queues: &["t1".to_string(), "t2".to_string()],
        };
        assert_eq!(s.append_batch(batch).unwrap().dropped, 1);
        s.add_spawn_intent("t1", 42).unwrap();
        s.add_spawn_intent("t2", 43).unwrap();
        assert_eq!(s.stop_requests().unwrap(), vec!["t1".to_string()]);
        assert_eq!(s.remote_cmds("gpu").unwrap(), vec![stop]);
        // Another thread's closing event leaves them; the thread's own retires both.
        let other = Event::new(
            "t2",
            1,
            None,
            Source::Hub,
            EventBody::ThreadStopped(Default::default()),
        );
        s.append(&other, true, AppendExtras::default()).unwrap();
        assert_eq!(s.stop_requests().unwrap(), vec!["t1".to_string()]);
        assert_eq!(s.spawn_intents().unwrap(), vec![("t1".to_string(), 42)]);
        let closed = Event::new(
            "t1",
            1,
            None,
            Source::Hub,
            EventBody::ThreadCrashed(Default::default()),
        );
        s.append(&closed, true, AppendExtras::default()).unwrap();
        assert!(s.stop_requests().unwrap().is_empty());
        assert!(s.spawn_intents().unwrap().is_empty());
    }

    #[test]
    fn an_attach_process_lasts_until_the_detach() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("twr.db")).unwrap();
        let p = AttachProcess {
            pid: 4242,
            start_time: 987654,
            marker: "t1:3".into(),
            dir: Some("/w/t1".into()),
        };
        s.set_attach_process("t1", &p).unwrap();
        s.set_attach_process("t2", &p).unwrap();
        assert_eq!(s.attach_process("t1").unwrap(), Some(p.clone()));
        let ev = |thread: &str, seq: u64, body: EventBody| {
            Event::new(thread, seq, None, Source::Hub, body)
        };
        // Other events and other threads' detaches leave it.
        s.append(
            &ev("t1", 1, EventBody::ThreadStopped(Default::default())),
            true,
            AppendExtras::default(),
        )
        .unwrap();
        s.append(
            &ev("t2", 1, EventBody::ThreadDetached(Default::default())),
            true,
            AppendExtras::default(),
        )
        .unwrap();
        assert_eq!(s.attach_process("t1").unwrap(), Some(p));
        assert_eq!(s.attach_process("t2").unwrap(), None);
        s.append(
            &ev("t1", 2, EventBody::ThreadDetached(Default::default())),
            true,
            AppendExtras::default(),
        )
        .unwrap();
        assert_eq!(s.attach_process("t1").unwrap(), None);
    }

    #[test]
    fn old_remote_commands_expire() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("twr.db")).unwrap();
        let cmd = |id: &str| RemoteCmd {
            box_name: "gpu".into(),
            cmd_id: id.into(),
            thread: "t1".into(),
            turn: Some(1),
            op: "{}".into(),
        };
        let a = Event::new(
            "t1",
            1,
            Some(1),
            Source::Hub,
            EventBody::AgentText(Default::default()),
        );
        let cmds = [cmd("send:t1:1"), cmd("send:t1:2")];
        s.append_batch(AppendBatch {
            events: vec![(&a, false)],
            remote_cmds: &cmds,
            ..Default::default()
        })
        .unwrap();
        s.conn()
            .execute(
                "UPDATE remote_outbox SET created = '2000-01-01T00:00:00.000Z'
                 WHERE cmd_id = 'send:t1:1'",
                [],
            )
            .unwrap();
        let cutoff = Utc::now() - chrono::Duration::hours(1);
        assert_eq!(
            s.expired_remote_cmds("gpu", cutoff).unwrap(),
            vec![cmd("send:t1:1")]
        );
        // Listing retires nothing: the expired command goes with the event it implies.
        assert_eq!(s.remote_cmds("gpu").unwrap(), cmds.to_vec());
        let b = Event::new(
            "t1",
            2,
            Some(1),
            Source::Hub,
            EventBody::AgentText(Default::default()),
        );
        let done = [("gpu".to_string(), "send:t1:1".to_string())];
        // A batch that fails retires nothing either.
        assert!(s
            .append_batch(AppendBatch {
                events: vec![(&a, false)],
                remote_done: &done,
                ..Default::default()
            })
            .is_err());
        assert_eq!(s.remote_cmds("gpu").unwrap(), cmds.to_vec());
        s.append_batch(AppendBatch {
            events: vec![(&b, false)],
            remote_done: &done,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(s.remote_cmds("gpu").unwrap(), vec![cmd("send:t1:2")]);
        assert!(s.expired_remote_cmds("gpu", cutoff).unwrap().is_empty());
    }

    #[test]
    fn remote_commands_commit_with_their_batch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("twr.db");
        {
            // A schema-2 database.
            let conn = connect(&path).unwrap();
            conn.execute_batch(&SCHEMA.replace(",\n    user_sent INTEGER", ""))
                .unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
        }
        let mut s = Store::open(&path).unwrap();
        let cmd = |id: &str| RemoteCmd {
            box_name: "gpu".into(),
            cmd_id: id.into(),
            thread: "t1".into(),
            turn: Some(2),
            op: r#"{"type":"send"}"#.into(),
        };
        let a = Event::new(
            "t1",
            1,
            Some(2),
            Source::Hub,
            EventBody::AgentText(Default::default()),
        );
        let cmds = [cmd("send:t1:2"), cmd("x")];
        s.append_batch(AppendBatch {
            events: vec![(&a, false)],
            remote_cmds: &cmds,
            ..Default::default()
        })
        .unwrap();
        // A failing batch records none of its commands.
        let failing = [cmd("y")];
        assert!(s
            .append_batch(AppendBatch {
                events: vec![(&a, false)],
                remote_cmds: &failing,
                ..Default::default()
            })
            .is_err());
        assert_eq!(s.remote_cmds("gpu").unwrap(), cmds.to_vec());
        assert!(s.remote_cmds("other").unwrap().is_empty());
        assert!(s.remote_cmd_done("gpu", "x").unwrap());
        assert!(!s.remote_cmd_done("gpu", "x").unwrap());
        assert_eq!(s.remote_cmds("gpu").unwrap(), vec![cmd("send:t1:2")]);
    }
}

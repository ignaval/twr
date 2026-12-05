//! Reading aloud (`speech.*`, `hub::speech`): what a speaker attached over the socket is sent
//! (new final texts of conversation turns, never history, maintenance, thinking or tools;
//! replies and commentary told apart by the turn or by Codex; capped texts whole; a watermark's
//! catch-up and what it missed; the orchestrator followed across switches), requests (their
//! batches whole and in order, also two at once; a delta's seq), controls and status, one
//! speaker per device, the user only, and nothing written to the log. A speaker that reads
//! `attention` also hears, live only, a fixed sentence when an attention item is raised.
//!
//! The orchestrator here is a thread whose `thread.created` says so, its events appended by
//! the test (no runtime runs): what the feed reads is exactly what the test wrote. The
//! refusals use a hub with a real orchestrator's connection (its token) and an agent's (a
//! process of the test carrying the agent marker).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::timeout;
use twr_adapters::fake::FakeAdapter;
use twr_core::adapter::{Adapter, AdapterEnd, AdapterHandle, AdapterInfo, SpawnConfig, Tier};
use twr_core::client::{Client, SpeechLink};
use twr_core::config::Config;
use twr_core::event::*;
use twr_core::paths::Paths;
use twr_core::proto::{codes, RpcError};
use twr_core::speech::*;
use twr_hub::{server, Caller, Hub, HubOptions};

const WAIT: Duration = Duration::from_secs(10);
/// The orchestrator thread.
const ORCH: &str = "o1";

struct TestHub {
    _dir: tempfile::TempDir,
    socket: PathBuf,
    db: PathBuf,
    hub: Hub,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

/// A hub serving its socket, with orchestrator thread [`ORCH`] (stopped: nothing runs).
async fn start() -> TestHub {
    start_in(None).await
}

/// A hub of the named workspace `workspace` (`None`: the root's, `default`).
async fn start_in(workspace: Option<&str>) -> TestHub {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_home(dir.path());
    let listener = server::bind(&paths.socket).await.unwrap();
    let mut o = HubOptions::new(paths.db_file(), Config::default());
    o.socket = Some(paths.socket.clone());
    o.workspace = workspace.map(str::to_string);
    o.stop_timeout = Duration::from_secs(5);
    // Nothing the hub does on its own meanwhile: no wake, no stall.
    o.wake_after = Some(Duration::ZERO);
    o.stall_after = Some(Duration::ZERO);
    let hub = Hub::open(o).await.unwrap();
    let task = tokio::spawn(server::serve(
        hub.clone(),
        listener,
        paths.socket.clone(),
        false,
    ));
    orchestrator(&hub, ORCH);
    TestHub {
        _dir: dir,
        db: paths.db_file(),
        socket: paths.socket,
        hub,
        task,
    }
}

impl TestHub {
    async fn client(&self) -> Client {
        let mut c = Client::connect(&self.socket).await.unwrap();
        c.hello(json!({"client": "tui"})).await.unwrap();
        c
    }

    async fn call(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        self.client().await.call(method, params).await
    }

    async fn stop(self) {
        self.call("hub.shutdown", Value::Null).await.unwrap();
        self.task.await.unwrap().unwrap();
    }

    /// Events in the log.
    fn events(&self) -> i64 {
        let c = rusqlite::Connection::open(&self.db).unwrap();
        c.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))
            .unwrap()
    }

    /// Removes blob `r` from the hub's store, as if it had been lost.
    fn lose_blob(&self, r: &str) {
        let c = rusqlite::Connection::open(&self.db).unwrap();
        let n = c.execute("DELETE FROM blobs WHERE hash = ?1", [r]).unwrap();
        assert_eq!(n, 1, "{r}");
    }

    /// Waits until no speaker of `device` is attached.
    async fn detached(&self, device: &str) {
        let deadline = Instant::now() + WAIT;
        loop {
            let s = status(self).await;
            if s.speakers.iter().all(|s| s.device != device) {
                return;
            }
            assert!(Instant::now() < deadline, "{device} stays attached");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// An orchestrator thread `id` (a switch to it, once there was one before).
fn orchestrator(hub: &Hub, id: &str) {
    let mut ext = JsonMap::new();
    ext.insert("twr".into(), json!({"role": "orchestrator"}));
    hub.append(
        id,
        None,
        Source::Hub,
        EventBody::ThreadCreated(ThreadCreated {
            name: id.into(),
            box_name: "local".into(),
            runtime: "fake".into(),
            ext: Some(ext),
            ..Default::default()
        }),
        None,
    )
    .unwrap();
    hub.append(
        id,
        None,
        Source::Hub,
        EventBody::ThreadStopped(Default::default()),
        None,
    )
    .unwrap();
}

fn on(hub: &Hub, thread: &str, turn: u64, body: EventBody) -> Event {
    hub.append(thread, Some(turn), Source::Hub, body, None)
        .unwrap()
}

/// Turn `n` of `thread` starts, from `from`, with `twr` as its `ext.twr`.
fn turn(hub: &Hub, thread: &str, n: u64, from: TurnFrom, twr: Option<Value>) -> Event {
    turn_ext(hub, thread, n, from, twr.map(|t| json!({ "twr": t })))
}

/// [`turn`] with `ext` as its `ext`.
fn turn_ext(hub: &Hub, thread: &str, n: u64, from: TurnFrom, ext: Option<Value>) -> Event {
    let ext = ext.map(|e| e.as_object().unwrap().clone());
    on(
        hub,
        thread,
        n,
        EventBody::TurnStarted(TurnStarted {
            prompt: format!("prompt {n}"),
            from,
            ext,
            ..Default::default()
        }),
    )
}

/// A final text of turn `n`, with Codex's `phase` when given.
fn say(hub: &Hub, thread: &str, n: u64, text: &str, phase: Option<&str>) -> Event {
    let ext = phase.map(|p| {
        let mut ext = JsonMap::new();
        ext.insert("codex".into(), json!({"phase": p}));
        ext
    });
    on(
        hub,
        thread,
        n,
        EventBody::AgentText(AgentText {
            text: text.into(),
            is_final: true,
            ext,
            ..Default::default()
        }),
    )
}

fn delta(hub: &Hub, thread: &str, n: u64, text: &str) -> Event {
    on(
        hub,
        thread,
        n,
        EventBody::AgentText(AgentText {
            text: text.into(),
            delta: true,
            ..Default::default()
        }),
    )
}

/// The seq of `thread`'s last event.
fn head(hub: &Hub, thread: &str) -> u64 {
    let (_, events) = hub.thread_events(thread, 0, 100_000).unwrap();
    events.last().map_or(0, |e| e.seq)
}

fn end(hub: &Hub, thread: &str, n: u64) {
    on(hub, thread, n, EventBody::TurnEnded(TurnEnded::default()));
}

/// A user's turn `n` answered with `text`, ended.
fn exchange(hub: &Hub, thread: &str, n: u64, text: &str) -> Event {
    turn(hub, thread, n, TurnFrom::User, None);
    let e = say(hub, thread, n, text, None);
    end(hub, thread, n);
    e
}

/// A speaker of `device` reading everything, live.
fn speaker(device: &str) -> SpeechAttachParams {
    SpeechAttachParams {
        device: device.into(),
        name: format!("{device} speaker"),
        engine: "text".into(),
        voice: None,
        live: true,
        read: default_read(),
        turn_from: TurnsRead::All,
        watermarks: BTreeMap::new(),
        catchup_secs: 120,
        request_only: false,
    }
}

async fn attach(
    th: &TestHub,
    p: &SpeechAttachParams,
) -> anyhow::Result<(SpeechAttachAck, SpeechLink)> {
    let mut c = Client::connect(&th.socket).await?;
    c.hello(json!({"client": "speak"})).await?;
    SpeechLink::attach(c, p).await
}

async fn next(link: &mut SpeechLink) -> SpeechItem {
    timeout(WAIT, link.next())
        .await
        .expect("timed out waiting for a speech item")
        .expect("the speech stream ended")
        .unwrap()
}

/// The next item, a message saying `text` as `kind` sent for `origin`.
async fn said(link: &mut SpeechLink, text: &str, kind: MsgKind, origin: Origin) -> SpeechItem {
    let item = next(link).await;
    match &item {
        SpeechItem::Msg {
            text: t,
            kind: k,
            origin: o,
            ..
        } => assert_eq!((t.as_str(), *k, *o), (text, kind, origin), "{item:?}"),
        _ => panic!("expected {text:?}, got {item:?}"),
    }
    item
}

/// The `msg` fields a test looks at: thread, seq, text, kind, origin, batch.
fn msg(item: &SpeechItem) -> (&str, u64, &str, MsgKind, Origin, Option<u64>) {
    match item {
        SpeechItem::Msg {
            thread,
            seq,
            text,
            kind,
            origin,
            batch,
            ..
        } => (thread, *seq, text, *kind, *origin, *batch),
        _ => panic!("not a message: {item:?}"),
    }
}

async fn status(th: &TestHub) -> SpeechStatus {
    serde_json::from_value(th.call("speech.status", Value::Null).await.unwrap()).unwrap()
}

fn code(e: &anyhow::Error) -> String {
    e.downcast_ref::<RpcError>()
        .map(|r| r.code.clone())
        .unwrap_or_else(|| format!("{e:#}"))
}

/// Every blob pointer in `v`.
fn refs(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, c) in m {
                match c {
                    Value::String(s) if k.ends_with("_ref") => out.push(s.clone()),
                    c => refs(c, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|c| refs(c, out)),
        _ => {}
    }
}

fn blobs_of(ev: &Event) -> Vec<String> {
    let mut out = Vec::new();
    refs(&ev.body.data().unwrap(), &mut out);
    out
}

/// A speaker without a watermark gets nothing said before it attached, then each final text
/// as it is said, at once, as `message` (the default reads both kinds): the commentary before
/// a tool call and the reply after it, never a delta, thinking, a tool call or its result.
#[tokio::test]
async fn a_speaker_gets_what_is_said_from_now_on() {
    let th = start().await;
    let h = &th.hub;
    exchange(h, ORCH, 1, "said before");
    let (ack, mut link) = attach(&th, &speaker("mac")).await.unwrap();
    assert_eq!(ack.orchestrator.as_deref(), Some(ORCH));
    assert_eq!(ack.head, head(h, ORCH));

    turn(h, ORCH, 2, TurnFrom::User, None);
    delta(h, ORCH, 2, "Let me ");
    delta(h, ORCH, 2, "look.");
    let first = say(h, ORCH, 2, "Let me look.", None);
    on(
        h,
        ORCH,
        2,
        EventBody::AgentThinking(AgentThinking {
            text: "thinking SECRET".into(),
            ..Default::default()
        }),
    );
    on(
        h,
        ORCH,
        2,
        EventBody::AgentToolCall(AgentToolCall {
            call_id: "c1".into(),
            tool: "Bash".into(),
            input_summary: "ls TOOL".into(),
            ..Default::default()
        }),
    );
    on(
        h,
        ORCH,
        2,
        EventBody::AgentToolResult(AgentToolResult {
            call_id: "c1".into(),
            ok: true,
            output_summary: "files OUTPUT".into(),
            ..Default::default()
        }),
    );
    let second = say(h, ORCH, 2, "Two files.", None);
    end(h, ORCH, 2);

    let item = said(&mut link, "Let me look.", MsgKind::Message, Origin::Live).await;
    assert_eq!(msg(&item).1, first.seq);
    let SpeechItem::Msg {
        turn,
        truncated,
        ts,
        batch,
        thread,
        ..
    } = &item
    else {
        unreachable!()
    };
    assert_eq!(
        (thread.as_str(), *turn, *truncated, *batch),
        (ORCH, Some(2), false, None)
    );
    assert!(
        ts.starts_with(&first.ts.format("%Y-%m-%dT%H:%M").to_string()),
        "{ts}"
    );
    let item = said(&mut link, "Two files.", MsgKind::Message, Origin::Live).await;
    assert_eq!(msg(&item).1, second.seq);
    // Nothing else came between: the next item is the next thing said.
    exchange(h, ORCH, 3, "Next.");
    said(&mut link, "Next.", MsgKind::Message, Origin::Live).await;
    drop(link);
    th.stop().await;
}

/// Maintenance is never read: a handoff and its summary turn, a handoff prompt, a compaction
/// (the user's, an offer's, the hub's idle one; a marker set to anything but `null` or
/// `false`); nor a turn whose
/// `turn.started` is not in the log, a turn the user took back, or an empty text. A notice
/// turn of the orchestrator's and a runtime's follow-up are; with `turn_from = mine`, only the
/// user's own turns are.
#[tokio::test]
async fn maintenance_and_taken_back_turns_are_silent() {
    let th = start().await;
    let h = &th.hub;
    let (_, mut all) = attach(&th, &speaker("all")).await.unwrap();
    let mine = SpeechAttachParams {
        turn_from: TurnsRead::Mine,
        ..speaker("mine")
    };
    let (_, mut mine) = attach(&th, &mine).await.unwrap();
    let mut n = 0;
    for twr in [
        json!({"handoff": "from o0"}),
        json!({"handoff_prompt": true}),
        json!({"compact": true}),
        json!({"compact": true, "compact_by": "idle"}),
        json!({"compact": true, "compact_by": "offer"}),
    ] {
        n += 1;
        turn(h, ORCH, n, TurnFrom::User, Some(twr.clone()));
        say(h, ORCH, n, &format!("SILENT {twr}"), None);
        end(h, ORCH, n);
    }
    // A marker set to false or null is no marker.
    n += 1;
    turn(
        h,
        ORCH,
        n,
        TurnFrom::User,
        Some(json!({"compact": false, "handoff": null})),
    );
    say(h, ORCH, n, "unmarked", None);
    end(h, ORCH, n);
    // A text in a turn that never started.
    n += 1;
    say(h, ORCH, n, "SILENT no start", None);
    // Taken back: what came before and after the withdrawal.
    n += 1;
    let t = n;
    turn(h, ORCH, t, TurnFrom::User, None);
    on(
        h,
        ORCH,
        t,
        EventBody::TurnWithdrawn(TurnWithdrawn {
            msg_ref: 7,
            turn: t,
            ..Default::default()
        }),
    );
    say(h, ORCH, t, "SILENT withdrawn", None);
    end(h, ORCH, t);
    n += 1;
    turn(h, ORCH, n, TurnFrom::User, None);
    say(h, ORCH, n, "", None);
    end(h, ORCH, n);
    n += 1;
    turn(h, ORCH, n, TurnFrom::Orchestrator, None);
    say(h, ORCH, n, "a notice", None);
    end(h, ORCH, n);
    n += 1;
    turn(h, ORCH, n, TurnFrom::Runtime, None);
    say(h, ORCH, n, "a follow-up", None);
    end(h, ORCH, n);
    // A moved thread's next message (its handoff before its prompt, maybe resuming a
    // session): a message, its reply read.
    n += 1;
    turn(
        h,
        ORCH,
        n,
        TurnFrom::User,
        Some(json!({"runtime_handoff": "<twr-handoff>…</twr-handoff>", "resumes": "s1"})),
    );
    say(h, ORCH, n, "after a move", None);
    end(h, ORCH, n);
    n += 1;
    exchange(h, ORCH, n, "mine");

    for text in [
        "unmarked",
        "a notice",
        "a follow-up",
        "after a move",
        "mine",
    ] {
        said(&mut all, text, MsgKind::Message, Origin::Live).await;
    }
    for text in ["unmarked", "after a move", "mine"] {
        said(&mut mine, text, MsgKind::Message, Origin::Live).await;
    }
    drop((all, mine));
    th.stop().await;
}

/// `read` picks the kinds. Without Codex's phase, a speaker reading replies alone gets a
/// turn's last text when the turn ends, one reading commentary alone gets each text once the
/// next one of its turn comes (never the last); with it, each gets its kind at once. A text
/// held when the user takes its turn back is dropped.
#[tokio::test]
async fn replies_and_commentary_are_told_apart() {
    let th = start().await;
    let h = &th.hub;
    let (_, mut both) = attach(&th, &speaker("both")).await.unwrap();
    let replies = SpeechAttachParams {
        read: vec![ReadKind::Replies],
        ..speaker("replies")
    };
    let (_, mut replies) = attach(&th, &replies).await.unwrap();
    let commentary = SpeechAttachParams {
        read: vec![ReadKind::Commentary],
        ..speaker("commentary")
    };
    let (_, mut commentary) = attach(&th, &commentary).await.unwrap();

    // No phase: told by the turn.
    turn(h, ORCH, 1, TurnFrom::User, None);
    say(h, ORCH, 1, "A first look.", None);
    say(h, ORCH, 1, "A second look.", None);
    say(h, ORCH, 1, "The answer.", None);
    end(h, ORCH, 1);
    // Codex says.
    turn(h, ORCH, 2, TurnFrom::User, None);
    say(h, ORCH, 2, "Codex looks.", Some("commentary"));
    say(h, ORCH, 2, "Codex answers.", Some("final_answer"));
    end(h, ORCH, 2);
    for (text, kind) in [
        ("A first look.", MsgKind::Message),
        ("A second look.", MsgKind::Message),
        ("The answer.", MsgKind::Message),
        ("Codex looks.", MsgKind::Commentary),
        ("Codex answers.", MsgKind::Reply),
    ] {
        said(&mut both, text, kind, Origin::Live).await;
    }
    // Taken back with a text held (sent at once to a speaker reading both, which has it
    // before the turn is taken back).
    turn(h, ORCH, 3, TurnFrom::User, None);
    say(h, ORCH, 3, "Held, then taken back.", None);
    said(
        &mut both,
        "Held, then taken back.",
        MsgKind::Message,
        Origin::Live,
    )
    .await;
    on(
        h,
        ORCH,
        3,
        EventBody::TurnWithdrawn(TurnWithdrawn {
            msg_ref: 3,
            turn: 3,
            ..Default::default()
        }),
    );
    end(h, ORCH, 3);
    // And a turn after it.
    turn(h, ORCH, 4, TurnFrom::User, None);
    say(h, ORCH, 4, "Last look.", None);
    say(h, ORCH, 4, "Last answer.", None);
    end(h, ORCH, 4);

    for text in ["Last look.", "Last answer."] {
        said(&mut both, text, MsgKind::Message, Origin::Live).await;
    }
    for text in ["The answer.", "Codex answers.", "Last answer."] {
        said(&mut replies, text, MsgKind::Reply, Origin::Live).await;
    }
    for text in [
        "A first look.",
        "A second look.",
        "Codex looks.",
        "Last look.",
    ] {
        said(&mut commentary, text, MsgKind::Commentary, Origin::Live).await;
    }
    drop((both, replies, commentary));
    th.stop().await;
}

/// A speaker that comes back with its watermark gets exactly what was said while it was away,
/// as catch-up, then the rest live; one already attached for a device makes another of it a
/// `conflict` until it goes. Params a speaker may not send are refused.
#[tokio::test]
async fn a_watermark_resumes_exactly() {
    let th = start().await;
    let h = &th.hub;
    let (ack, mut link) = attach(&th, &speaker("mac")).await.unwrap();
    let heard = exchange(h, ORCH, 1, "heard");
    said(&mut link, "heard", MsgKind::Message, Origin::Live).await;
    assert!(heard.seq > ack.head);
    // One speaker per device.
    let e = attach(&th, &speaker("mac")).await.unwrap_err();
    assert_eq!(code(&e), codes::CONFLICT);
    let other = SpeechAttachParams {
        name: "mac speaker".into(),
        ..speaker("linux")
    };
    let (_, other) = attach(&th, &other).await.unwrap();
    drop(other);
    drop(link);
    th.detached("mac").await;

    exchange(h, ORCH, 2, "away one");
    exchange(h, ORCH, 3, "away two");
    let p = SpeechAttachParams {
        watermarks: BTreeMap::from([(ORCH.to_string(), heard.seq)]),
        ..speaker("mac")
    };
    let (ack, mut link) = attach(&th, &p).await.unwrap();
    assert_eq!(ack.orchestrator.as_deref(), Some(ORCH));
    said(&mut link, "away one", MsgKind::Message, Origin::Catchup).await;
    said(&mut link, "away two", MsgKind::Message, Origin::Catchup).await;
    exchange(h, ORCH, 4, "back");
    said(&mut link, "back", MsgKind::Message, Origin::Live).await;

    for bad in [
        SpeechAttachParams {
            device: "a b".into(),
            ..speaker("x")
        },
        SpeechAttachParams {
            read: vec![],
            ..speaker("x")
        },
        SpeechAttachParams {
            catchup_secs: CATCHUP_MAX + 1,
            ..speaker("x")
        },
        SpeechAttachParams {
            name: "bell\u{7}".into(),
            ..speaker("x")
        },
    ] {
        let e = attach(&th, &bad).await.unwrap_err();
        assert_eq!(code(&e), codes::BAD_REQUEST, "{bad:?}");
    }
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn a_feed_reads_blank_capped_previews_in_catchup_and_live() {
    let th = start().await;
    let h = &th.hub;
    let watermark = head(h, ORCH);
    let caught_up = format!("{}An answer while away.", " ".repeat(5000));
    let stored = exchange(h, ORCH, 1, &caught_up);
    assert!(matches!(&stored.body, EventBody::AgentText(t) if t.text.trim().is_empty()));
    let p = SpeechAttachParams {
        watermarks: BTreeMap::from([(ORCH.to_string(), watermark)]),
        ..speaker("mac")
    };
    let (_, mut link) = attach(&th, &p).await.unwrap();
    said(&mut link, &caught_up, MsgKind::Message, Origin::Catchup).await;

    let live = format!("{}An answer while attached.", " ".repeat(5000));
    let stored = exchange(h, ORCH, 2, &live);
    assert!(matches!(&stored.body, EventBody::AgentText(t) if t.text.trim().is_empty()));
    said(&mut link, &live, MsgKind::Message, Origin::Live).await;
    drop(link);
    th.stop().await;
}

/// After a watermark, what was said longer than `catchup_secs` ago is counted in one
/// `missed` (with the newest one's seq), before what came since, which is read.
#[tokio::test]
async fn what_is_too_old_is_counted_as_missed() {
    let th = start().await;
    let h = &th.hub;
    let (ack, link) = attach(&th, &speaker("mac")).await.unwrap();
    drop(link);
    th.detached("mac").await;
    exchange(h, ORCH, 1, "old one");
    let old = exchange(h, ORCH, 2, "old two");
    tokio::time::sleep(Duration::from_millis(1200)).await;
    exchange(h, ORCH, 3, "recent");
    let p = SpeechAttachParams {
        watermarks: BTreeMap::from([(ORCH.to_string(), ack.head)]),
        catchup_secs: 1,
        ..speaker("mac")
    };
    let (_, mut link) = attach(&th, &p).await.unwrap();
    let item = next(&mut link).await;
    assert_eq!(
        item,
        SpeechItem::Missed {
            thread: ORCH.into(),
            count: 2,
            upto: old.seq,
        }
    );
    said(&mut link, "recent", MsgKind::Message, Origin::Catchup).await;
    // All of it missed: counted once the backlog is read, with nothing to say after it.
    drop(link);
    th.detached("mac").await;
    let p = SpeechAttachParams {
        watermarks: BTreeMap::from([(ORCH.to_string(), ack.head)]),
        catchup_secs: 0,
        ..speaker("mac")
    };
    tokio::time::sleep(Duration::from_millis(20)).await;
    let (_, mut link) = attach(&th, &p).await.unwrap();
    let SpeechItem::Missed { count, .. } = next(&mut link).await else {
        panic!("expected missed");
    };
    assert_eq!(count, 3);
    drop(link);
    th.stop().await;
}

/// A text too long for an event (capped: its blob holds the rest) is read whole; past
/// `TEXT_MAX` it is cut on a character boundary and `truncated`; one whose blob is gone is its
/// preview, `truncated`.
#[tokio::test]
async fn a_capped_text_is_read_whole() {
    let th = start().await;
    let h = &th.hub;
    let (_, mut link) = attach(&th, &speaker("mac")).await.unwrap();
    let long: String = (0..2000).map(|i| format!("word{i} ")).collect();
    turn(h, ORCH, 1, TurnFrom::User, None);
    let stored = say(h, ORCH, 1, &long, None);
    assert!(!blobs_of(&stored).is_empty(), "not capped");
    let item = next(&mut link).await;
    let SpeechItem::Msg {
        text, truncated, ..
    } = &item
    else {
        panic!("{item:?}")
    };
    assert_eq!((text.as_str(), *truncated), (long.as_str(), false));

    let huge = "é".repeat(TEXT_MAX); // twice TEXT_MAX bytes
    say(h, ORCH, 1, &huge, None);
    let SpeechItem::Msg {
        text, truncated, ..
    } = next(&mut link).await
    else {
        panic!()
    };
    assert!(truncated);
    assert!(
        text.len() <= TEXT_MAX && text.len() > TEXT_MAX - 2,
        "{}",
        text.len()
    );
    assert!(huge.starts_with(&text));

    // Its blob lost: the preview, truncated (asked for: the feed read it already).
    let lost: String = (0..2000).map(|i| format!("lost{i} ")).collect();
    let stored = say(h, ORCH, 1, &lost, None);
    end(h, ORCH, 1);
    next(&mut link).await;
    for r in blobs_of(&stored) {
        th.lose_blob(&r);
    }
    th.call("speech.request", json!({"seq": stored.seq}))
        .await
        .unwrap();
    assert!(matches!(
        next(&mut link).await,
        SpeechItem::Ctl {
            op: CtlOp::Replace,
            ..
        }
    ));
    let SpeechItem::Msg {
        text, truncated, ..
    } = next(&mut link).await
    else {
        panic!()
    };
    assert!(truncated);
    assert!(lost.starts_with(&text) && text.len() < lost.len(), "{text}");
    drop(link);
    th.stop().await;
}

/// A turn's start too big for an event is read whole before it is judged: a marker moved to
/// the blob store still silences it, and so does a part of `ext` whose blob is gone (it could
/// be a marker); one with nothing of the sort is read, also when its long prompt is lost.
#[tokio::test]
async fn a_capped_turn_start_is_judged_whole() {
    let th = start().await;
    let h = &th.hub;
    let (ack, link) = attach(&th, &speaker("mac")).await.unwrap();
    drop(link);
    th.detached("mac").await;
    let big = |tag: &str| -> String { (0..900).map(|i| format!("{tag}{i} ")).collect() };
    // Many small fields: what holds them moves whole.
    let many = |tag: &str, marker: Option<(&str, Value)>| -> Value {
        let mut m: serde_json::Map<String, Value> = (0..400)
            .map(|i| (format!("k{i}"), json!(format!("{tag}{i}"))))
            .collect();
        if let Some((k, v)) = marker {
            m.insert(k.into(), v);
        }
        Value::Object(m)
    };
    let twr = |t: Value| json!({ "twr": t });
    let handoff = || Some(("handoff", json!("from o0")));
    let starts = [
        ("read: a long note", twr(json!({"note": big("a")})), false),
        (
            "SILENT: a lost long note",
            twr(json!({"note": big("b")})),
            true,
        ),
        (
            "SILENT: a long handoff",
            twr(json!({"handoff": big("c")})),
            false,
        ),
        ("read: many fields", twr(many("d", None)), false),
        (
            "SILENT: many fields, a lost one",
            twr(many("e", None)),
            true,
        ),
        (
            "SILENT: many fields with a handoff",
            twr(many("f", handoff())),
            false,
        ),
    ];
    for (i, (text, ext, lose)) in starts.iter().enumerate() {
        let n = i as u64 + 1;
        let start = turn_ext(h, ORCH, n, TurnFrom::User, Some(ext.clone()));
        let blobs = blobs_of(&start);
        assert!(!blobs.is_empty(), "{text}: not capped");

        if *lose {
            for r in blobs {
                th.lose_blob(&r);
            }
        }
        say(h, ORCH, n, text, None);
        end(h, ORCH, n);
    }
    // A long prompt lost says nothing of the turn (`ext` itself never moves).
    let start = on(
        h,
        ORCH,
        9,
        EventBody::TurnStarted(TurnStarted {
            prompt: big("p"),
            from: TurnFrom::User,
            ..Default::default()
        }),
    );
    let blobs = blobs_of(&start);
    assert!(!blobs.is_empty(), "the prompt is not capped");
    blobs.iter().for_each(|r| th.lose_blob(r));
    say(h, ORCH, 9, "read: a lost long prompt", None);
    end(h, ORCH, 9);
    exchange(h, ORCH, 10, "read: plain");
    let p = SpeechAttachParams {
        watermarks: BTreeMap::from([(ORCH.to_string(), ack.head)]),
        ..speaker("mac")
    };
    let (_, mut link) = attach(&th, &p).await.unwrap();
    for text in [
        "read: a long note",
        "read: many fields",
        "read: a lost long prompt",
        "read: plain",
    ] {
        said(&mut link, text, MsgKind::Message, Origin::Catchup).await;
    }
    // And live, the same.
    let start = turn(
        h,
        ORCH,
        11,
        TurnFrom::User,
        Some(json!({"handoff": big("g")})),
    );
    assert!(!blobs_of(&start).is_empty());
    say(h, ORCH, 11, "SILENT: live handoff", None);
    end(h, ORCH, 11);
    exchange(h, ORCH, 12, "read: live");
    said(&mut link, "read: live", MsgKind::Message, Origin::Live).await;
    // A request skips them too.
    th.call("speech.request", json!({"last": 50}))
        .await
        .unwrap();
    let SpeechItem::Ctl { value, .. } = next(&mut link).await else {
        panic!()
    };
    assert_eq!(value.unwrap()["count"], 5);
    for text in [
        "read: a long note",
        "read: many fields",
        "read: a lost long prompt",
        "read: plain",
        "read: live",
    ] {
        said(&mut link, text, MsgKind::Message, Origin::Request).await;
    }
    drop(link);
    th.stop().await;
}

/// `speech.request last N`: a `replace` naming the batch and its count, then the last N
/// messages, oldest first, of the request's origin and batch, to every speaker attached (or
/// the one asked); `seq` reads one, by its final text's seq or a delta's. Refused: neither or
/// both of `last` and `seq`, `last` out of range, a seq that is no message, one still being
/// written, a speaker not attached. With none attached, it reaches none.
#[tokio::test]
async fn a_request_reads_the_last_messages() {
    let th = start().await;
    let h = &th.hub;
    let r = th.call("speech.request", json!({"last": 3})).await.unwrap();
    assert_eq!(r, json!({"count": 0, "speakers": 0, "thread": ORCH}));
    let mut seqs = Vec::new();
    for n in 1..=4 {
        seqs.push(exchange(h, ORCH, n, &format!("message {n}")).seq);
    }
    // A handoff's is not among them.
    turn(h, ORCH, 5, TurnFrom::User, Some(json!({"compact": true})));
    let compacted = say(h, ORCH, 5, "compacted", None).seq;
    end(h, ORCH, 5);
    let (_, mut a) = attach(&th, &speaker("a")).await.unwrap();
    let (_, mut b) = attach(&th, &speaker("b")).await.unwrap();

    let r = th.call("speech.request", json!({"last": 3})).await.unwrap();
    assert_eq!(r, json!({"count": 3, "speakers": 2, "thread": ORCH}));
    for link in [&mut a, &mut b] {
        let SpeechItem::Ctl {
            op: CtlOp::Replace,
            value: Some(v),
        } = next(link).await
        else {
            panic!()
        };
        assert_eq!(v["count"], 3);
        let batch = v["batch"].as_u64().unwrap();
        for n in 2..=4 {
            let item = said(
                link,
                &format!("message {n}"),
                MsgKind::Message,
                Origin::Request,
            )
            .await;
            assert_eq!(msg(&item).1, seqs[n - 1]);
            assert_eq!(msg(&item).5, Some(batch));
        }
    }

    // One speaker, one message: by its final's seq, or a delta's.
    turn(h, ORCH, 6, TurnFrom::User, None);
    let first_delta = delta(h, ORCH, 6, "Strea");
    delta(h, ORCH, 6, "med.");
    let streamed = say(h, ORCH, 6, "Streamed.", None);
    end(h, ORCH, 6);
    said(&mut a, "Streamed.", MsgKind::Message, Origin::Live).await;
    said(&mut b, "Streamed.", MsgKind::Message, Origin::Live).await;
    for seq in [first_delta.seq, streamed.seq] {
        let r = th
            .call("speech.request", json!({"seq": seq, "speaker": "b"}))
            .await
            .unwrap();
        assert_eq!(r["count"], 1);
        assert_eq!(r["speakers"], 1);
        next(&mut b).await;
        let item = said(&mut b, "Streamed.", MsgKind::Message, Origin::Request).await;
        assert_eq!(msg(&item).1, streamed.seq);
    }
    // By name too, and another thread's by name.
    let r = th
        .call(
            "speech.request",
            json!({"seq": seqs[0], "speaker": "a speaker", "thread": ORCH}),
        )
        .await
        .unwrap();
    assert_eq!(r["speakers"], 1);
    next(&mut a).await;
    said(&mut a, "message 1", MsgKind::Message, Origin::Request).await;

    turn(h, ORCH, 7, TurnFrom::User, None);
    let unfinished = delta(h, ORCH, 7, "still");
    for (p, want) in [
        (json!({}), codes::BAD_REQUEST),
        (json!({"last": 2, "seq": seqs[0]}), codes::BAD_REQUEST),
        (json!({"last": 0}), codes::BAD_REQUEST),
        (json!({"last": REQUEST_MAX + 1}), codes::BAD_REQUEST),
        (json!({"seq": 1}), codes::BAD_REQUEST),
        (json!({"seq": unfinished.seq}), codes::BAD_REQUEST),
        (json!({"seq": 9999}), codes::NOT_FOUND),
        (json!({"last": 1, "speaker": "nobody"}), codes::NOT_FOUND),
        (json!({"last": 1, "thread": "nothing"}), codes::NOT_FOUND),
        (json!({"last": 1, "unknown": 1}), codes::BAD_REQUEST),
    ] {
        let e = th.call("speech.request", p.clone()).await.unwrap_err();
        assert_eq!(code(&e), want, "{p}");
    }
    // The compacted turn's text (whatever its seq) is refused by seq too.
    let e = th
        .call("speech.request", json!({"seq": compacted}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), codes::BAD_REQUEST);
    drop((a, b));
    th.stop().await;
}

/// A request reads back past pages of texts that are not read aloud (here a page and more of
/// compactions' texts after the messages asked for), and no further than it needs.
#[tokio::test]
async fn a_request_pages_past_silent_texts() {
    let th = start().await;
    let h = &th.hub;
    for n in 1..=3 {
        exchange(h, ORCH, n, &format!("message {n}"));
    }
    for n in 4..=80 {
        turn(h, ORCH, n, TurnFrom::User, Some(json!({"compact": true})));
        say(h, ORCH, n, "compacted", None);
        end(h, ORCH, n);
    }
    let mut att = h
        .speech_attach(speaker("mac"), &Caller::user("speak"))
        .unwrap();
    let p = SpeechRequestParams {
        last: Some(2),
        ..Default::default()
    };
    let r = h.speech_request(&p, &Caller::user("tui")).await.unwrap();
    assert_eq!((r.count, r.speakers), (2, 1));
    taken(&mut att).await;
    for n in 2..=3 {
        assert_eq!(msg(&taken(&mut att).await).2, format!("message {n}"));
    }
    drop(att);
    th.stop().await;
}

/// Requests at once never interleave on a speaker, nor with what its feed sends meanwhile:
/// each one's `replace` is followed by its own messages only, whole and in order, also when
/// the speaker's queue is full and they wait their turn. They reach it in the order they were
/// taken: one taken before another that reached the speaker first is not sent to it (it
/// would only be dropped there), and the last one taken always is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_at_once_do_not_interleave() {
    let th = start().await;
    let h = &th.hub;
    for n in 1..=50 {
        exchange(h, ORCH, n, &format!("message {n}"));
    }
    // In memory: its queue is not read until every request is under way, so they fill it and
    // wait (more items than it holds).
    let mut att = h
        .speech_attach(speaker("mac"), &Caller::user("speak"))
        .unwrap();
    let mut asks = tokio::task::JoinSet::new();
    for i in 0..30u32 {
        let hub = th.hub.clone();
        asks.spawn(async move {
            let p = SpeechRequestParams {
                last: Some(REQUEST_MAX - i % 5),
                ..Default::default()
            };
            hub.speech_request(&p, &Caller::user("tui")).await.unwrap()
        });
    }
    for n in 51..=60 {
        exchange(h, ORCH, n, &format!("live {n}"));
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut batches: Vec<u64> = Vec::new();
    let mut live = 0;
    let mut sent = 0;
    loop {
        // Every request answered and the live ones read: what is left comes at once.
        let item = if live >= 10 && asks.is_empty() {
            match timeout(Duration::from_millis(300), att.next()).await {
                Ok(item) => item.unwrap(),
                Err(_) => break,
            }
        } else {
            // The last request may finish after its last item was read. Wake for
            // replies as well as queue items so this cannot wait for an extra item.
            tokio::select! {
                item = taken(&mut att) => item,
                Some(reply) = asks.join_next(), if !asks.is_empty() => {
                    sent += reply.unwrap().speakers as usize;
                    continue;
                }
            }
        };
        match item {
            SpeechItem::Ctl {
                op: CtlOp::Replace,
                value: Some(v),
            } => {
                let batch = v["batch"].as_u64().unwrap();
                let count = v["count"].as_u64().unwrap();
                assert!(count >= u64::from(REQUEST_MAX - 4), "{v}");
                let mut last = 0;
                for _ in 0..count {
                    let item = taken(&mut att).await;
                    let (_, seq, _, _, origin, b) = msg(&item);
                    assert_eq!((origin, b), (Origin::Request, Some(batch)), "{item:?}");
                    assert!(seq > last, "{item:?}");
                    last = seq;
                }
                assert!(
                    batches.last().is_none_or(|&b| b < batch),
                    "batch {batch} after {batches:?}"
                );
                batches.push(batch);
            }
            SpeechItem::Msg {
                origin: Origin::Live,
                batch: None,
                ..
            } => live += 1,
            item => panic!("{item:?}"),
        }
    }
    assert_eq!(sent, batches.len(), "each request that reached it says so");
    // The last one taken reached it: the next request is the next batch.
    let r = h
        .speech_request(
            &SpeechRequestParams {
                last: Some(1),
                ..Default::default()
            },
            &Caller::user("tui"),
        )
        .await
        .unwrap();
    assert_eq!(r.speakers, 1);
    match taken(&mut att).await {
        SpeechItem::Ctl {
            op: CtlOp::Replace,
            value: Some(v),
        } => assert_eq!(v["batch"], batches.last().unwrap() + 1, "{v}"),
        item => panic!("{item:?}"),
    }
    drop(att);
    th.stop().await;
}

/// The next item of an attachment made in memory.
async fn taken(att: &mut twr_hub::hub::SpeechAttachment) -> SpeechItem {
    timeout(WAIT, att.next()).await.unwrap().unwrap()
}

/// `speech.control` sends a control to every speaker attached, or the one named (by name or
/// device); a value out of range, `replace`, or a speaker not attached is refused.
/// `speech.state` on a speaker's connection is what `speech.status` shows of it (as it
/// attached until then), and on another connection a `bad_request`; a speaker that goes
/// leaves the status.
#[tokio::test]
async fn controls_state_and_status() {
    let th = start().await;
    let (_, mut a) = attach(&th, &speaker("a")).await.unwrap();
    let mut b_params = speaker("b");
    b_params.voice = Some("Samantha".into());
    b_params.live = false;
    let (_, mut b) = attach(&th, &b_params).await.unwrap();

    let r = th
        .call("speech.control", json!({"op": "stop"}))
        .await
        .unwrap();
    assert_eq!(r, json!({"speakers": 2}));
    for link in [&mut a, &mut b] {
        assert_eq!(
            next(link).await,
            SpeechItem::Ctl {
                op: CtlOp::Stop,
                value: None
            }
        );
    }
    let r = th
        .call(
            "speech.control",
            json!({"op": "rate", "value": 220, "speaker": "b"}),
        )
        .await
        .unwrap();
    assert_eq!(r, json!({"speakers": 1}));
    assert_eq!(
        next(&mut b).await,
        SpeechItem::Ctl {
            op: CtlOp::Rate,
            value: Some(json!(220))
        }
    );
    let r = th
        .call(
            "speech.control",
            json!({"op": "live", "value": true, "speaker": "a speaker"}),
        )
        .await
        .unwrap();
    assert_eq!(r, json!({"speakers": 1}));
    assert_eq!(
        next(&mut a).await,
        SpeechItem::Ctl {
            op: CtlOp::Live,
            value: Some(json!(true))
        }
    );
    for (p, want) in [
        (json!({"op": "rate", "value": 50}), codes::BAD_REQUEST),
        (json!({"op": "live"}), codes::BAD_REQUEST),
        (json!({"op": "stop", "value": 1}), codes::BAD_REQUEST),
        (
            json!({"op": "replace", "value": {"batch": 1, "count": 0}}),
            codes::BAD_REQUEST,
        ),
        (json!({"op": "louder"}), codes::BAD_REQUEST),
        (json!(null), codes::BAD_REQUEST),
        (json!({"op": "skip", "speaker": "c"}), codes::NOT_FOUND),
    ] {
        let e = th.call("speech.control", p.clone()).await.unwrap_err();
        assert_eq!(code(&e), want, "{p}");
    }

    let s = status(&th).await;
    // The TUI asks with `{}`: the same answer.
    let asked: SpeechStatus =
        serde_json::from_value(th.call("speech.status", json!({})).await.unwrap()).unwrap();
    assert_eq!(asked, s);
    // The workspace it serves, as a speaker's `attached` line names it.
    assert_eq!(s.workspace, "default");
    let shown: Vec<_> = s
        .speakers
        .iter()
        .map(|s| {
            (
                s.device.as_str(),
                s.name.as_str(),
                s.engine.as_str(),
                s.state.live,
                s.state.voice.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("a", "a speaker", "text", true, None),
            ("b", "b speaker", "text", false, Some("Samantha")),
        ]
    );
    let state = SpeechStateParams {
        playing: Some(Playing {
            thread: ORCH.into(),
            seq: 12,
            chunk: 2,
            of: 5,
            text: None,
        }),
        queued: 3,
        paused: true,
        live: true,
        voice: Some("Daniel".into()),
        rate: 200,
        error: Some("spd-say\u{1b}[31m is gone\nfor good".into()),
        ..Default::default()
    };
    b.state(&state).await.unwrap();
    let deadline = Instant::now() + WAIT;
    let got = loop {
        let s = status(&th).await;
        if s.speakers[1].state.queued == 3 {
            break s.speakers[1].state.clone();
        }
        assert!(Instant::now() < deadline, "the state never showed");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(
        got,
        SpeechStateParams {
            error: Some("spd-say[31m is gone for good".into()),
            ..state
        }
    );
    // Not a speaker's connection.
    let e = th
        .call("speech.state", json!({"queued": 1}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), codes::BAD_REQUEST);
    drop(b);
    th.detached("b").await;
    let s = status(&th).await;
    assert_eq!(s.speakers.len(), 1);
    assert_eq!(s.speakers[0].device, "a");
    drop(a);
    th.stop().await;
}

/// A new orchestrator (a switch, a reset) is followed: `orchestrator` names it, then what it
/// says is read, and nothing more of the one before.
#[tokio::test]
async fn the_feed_follows_a_new_orchestrator() {
    let th = start().await;
    let h = &th.hub;
    let (_, mut link) = attach(&th, &speaker("mac")).await.unwrap();
    exchange(h, ORCH, 1, "from o1");
    said(&mut link, "from o1", MsgKind::Message, Origin::Live).await;
    orchestrator(h, "o2");
    exchange(h, "o2", 1, "from o2");
    assert_eq!(
        next(&mut link).await,
        SpeechItem::Orchestrator {
            thread: "o2".into()
        }
    );
    let item = next(&mut link).await;
    let (thread, _, text, _, origin, _) = msg(&item);
    assert_eq!((thread, text), ("o2", "from o2"));
    assert!(matches!(origin, Origin::Live | Origin::Catchup), "{item:?}");
    exchange(h, ORCH, 2, "o1 again");
    exchange(h, "o2", 2, "o2 again");
    let item = said(&mut link, "o2 again", MsgKind::Message, Origin::Live).await;
    assert_eq!(msg(&item).0, "o2");
    drop(link);
    th.stop().await;
}

/// A switch right after a speaker attached (before its feed ran) is seen, and so is what the
/// new orchestrator says at once; with no orchestrator at attach, the first one is followed.
#[tokio::test]
async fn a_switch_right_after_attach_is_followed() {
    let th = start().await;
    let h = &th.hub;
    let mut att = h
        .speech_attach(speaker("mac"), &Caller::user("speak"))
        .unwrap();
    assert_eq!(att.ack().orchestrator.as_deref(), Some(ORCH));
    orchestrator(h, "o2");
    exchange(h, "o2", 1, "at once");
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(
        item,
        SpeechItem::Orchestrator {
            thread: "o2".into()
        }
    );
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(msg(&item).2, "at once");
    drop(att);
    th.stop().await;

    // No orchestrator yet.
    let dir = tempfile::tempdir().unwrap();
    let mut o = HubOptions::new(dir.path().join("twr.db"), Config::default());
    o.wake_after = Some(Duration::ZERO);
    o.stall_after = Some(Duration::ZERO);
    let hub = Hub::open(o).await.unwrap();
    let mut att = hub
        .speech_attach(speaker("mac"), &Caller::user("speak"))
        .unwrap();
    assert_eq!(
        att.ack(),
        &SpeechAttachAck {
            attachment: att.ack().attachment.clone(),
            ..Default::default()
        }
    );
    assert!(att.ack().attachment.is_some());
    orchestrator(&hub, "first");
    exchange(&hub, "first", 1, "hello");
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(
        item,
        SpeechItem::Orchestrator {
            thread: "first".into()
        }
    );
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(msg(&item).2, "hello");
    drop(att);
    hub.shutdown().await;
}

/// A new orchestrator is read live, never aged by `catchup_secs` (that rule is the attach's):
/// with `catchup_secs = 0`, a reply logged before the feed saw the switch is a message, not
/// `missed`; a watermark the attach gave for the new thread is still where it starts.
#[tokio::test]
async fn a_new_orchestrator_is_not_aged() {
    let th = start().await;
    let h = &th.hub;
    // o2's thread.created and thread.stopped, then "skipped" (3 to 5): its watermark.
    let p = SpeechAttachParams {
        catchup_secs: 0,
        watermarks: BTreeMap::from([("o2".to_string(), 5)]),
        ..speaker("mac")
    };
    let mut att = h.speech_attach(p, &Caller::user("speak")).unwrap();
    // All of it before the feed runs (one thread of runtime): logged before the switch is seen.
    orchestrator(h, "o2");
    exchange(h, "o2", 1, "skipped");
    assert_eq!(head(h, "o2"), 5);
    exchange(h, "o2", 2, "right after the switch");
    // Older than `catchup_secs` by the time the feed reads it (a blocking sleep: the feed
    // does not run meanwhile).
    std::thread::sleep(Duration::from_millis(20));
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(
        item,
        SpeechItem::Orchestrator {
            thread: "o2".into()
        }
    );
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(
        msg(&item).2,
        "right after the switch",
        "{item:?} (aged into missed?)"
    );
    // And a switch the feed sees at once, with no watermark: from the start, live.
    tokio::time::sleep(Duration::from_millis(50)).await;
    orchestrator(h, "o3");
    exchange(h, "o3", 1, "from o3");
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(
        item,
        SpeechItem::Orchestrator {
            thread: "o3".into()
        }
    );
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(msg(&item).2, "from o3", "{item:?}");
    drop(att);
    th.stop().await;
}

/// A switch first handles what the thread left logged already, and a text a speaker reading
/// replies alone held is sent as its turn's reply before `orchestrator`: logged with the
/// switch (seen first, the control stream going first), or held well before it.
#[tokio::test]
async fn a_switch_sends_the_held_reply_first() {
    let th = start().await;
    let h = &th.hub;
    let p = SpeechAttachParams {
        read: vec![ReadKind::Replies],
        ..speaker("mac")
    };
    let mut att = h.speech_attach(p, &Caller::user("speak")).unwrap();
    // Before the feed runs: the text, then the switch.
    turn(h, ORCH, 1, TurnFrom::User, None);
    say(h, ORCH, 1, "The last of o1.", None);
    orchestrator(h, "o2");
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    let (thread, _, text, kind, origin, _) = msg(&item);
    assert_eq!(
        (thread, text, kind, origin),
        (ORCH, "The last of o1.", MsgKind::Reply, Origin::Live)
    );
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(
        item,
        SpeechItem::Orchestrator {
            thread: "o2".into()
        }
    );
    // Held by the feed (it ran meanwhile), then a reset.
    turn(h, "o2", 1, TurnFrom::User, None);
    say(h, "o2", 1, "The last of o2.", None);
    tokio::time::sleep(Duration::from_millis(100)).await;
    orchestrator(h, "o3");
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    let (thread, _, text, kind, _, _) = msg(&item);
    assert_eq!(
        (thread, text, kind),
        ("o2", "The last of o2.", MsgKind::Reply)
    );
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(
        item,
        SpeechItem::Orchestrator {
            thread: "o3".into()
        }
    );
    // The old turn's end, after the switch: nothing more of o2.
    end(h, "o2", 1);
    exchange(h, "o3", 1, "o3 answers");
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    let (thread, _, text, kind, origin, _) = msg(&item);
    assert_eq!(
        (thread, text, kind, origin),
        ("o3", "o3 answers", MsgKind::Reply, Origin::Live)
    );
    drop(att);
    th.stop().await;
}

/// A store read failing on the orchestrator's subscription does not silence the speaker for
/// good: the feed subscribes again after a pause, after the last event it handled, and goes
/// on (here the catch-up the failed read was for, then live).
#[tokio::test]
async fn a_failed_read_is_retried() {
    let th = start().await;
    let h = &th.hub;
    let (ack, link) = attach(&th, &speaker("mac")).await.unwrap();
    drop(link);
    th.detached("mac").await;
    exchange(h, ORCH, 1, "away");
    // The catch-up after the watermark is read from the store: make that read fail.
    let c = rusqlite::Connection::open(&th.db).unwrap();
    c.busy_timeout(Duration::from_secs(5)).unwrap();
    c.execute_batch("ALTER TABLE events RENAME TO events_hidden")
        .unwrap();
    let p = SpeechAttachParams {
        watermarks: BTreeMap::from([(ORCH.to_string(), ack.head)]),
        ..speaker("mac")
    };
    let mut att = h.speech_attach(p, &Caller::user("speak")).unwrap();
    // The feed runs (and fails its read) while this sleeps.
    assert!(timeout(Duration::from_millis(300), att.next())
        .await
        .is_err());
    c.execute_batch("ALTER TABLE events_hidden RENAME TO events")
        .unwrap();
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    let (_, _, text, _, origin, _) = msg(&item);
    assert_eq!((text, origin), ("away", Origin::Catchup), "{item:?}");
    exchange(h, ORCH, 2, "back");
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    let (_, _, text, _, origin, _) = msg(&item);
    assert_eq!((text, origin), ("back", Origin::Live), "{item:?}");
    drop(att);
    th.stop().await;
}

/// Nothing a speaker or the user does with `speech.*` is recorded: the log has as many events
/// after as before. A speaker's stream ends when the hub stops.
#[tokio::test]
async fn reading_aloud_writes_nothing_to_the_log() {
    let th = start().await;
    for n in 1..=3 {
        exchange(&th.hub, ORCH, n, &format!("message {n}"));
    }
    let before = th.events();
    let (_, mut link) = attach(&th, &speaker("mac")).await.unwrap();
    link.state(&SpeechStateParams {
        queued: 1,
        ..Default::default()
    })
    .await
    .unwrap();
    th.call("speech.request", json!({"last": 2})).await.unwrap();
    th.call("speech.control", json!({"op": "pause"}))
        .await
        .unwrap();
    status(&th).await;
    for _ in 0..4 {
        next(&mut link).await;
    }
    assert_eq!(th.events(), before);
    drop(link);
    th.detached("mac").await;
    assert_eq!(th.events(), before);

    let (_, mut link) = attach(&th, &speaker("mac")).await.unwrap();
    th.stop().await;
    let end = timeout(WAIT, link.next()).await.unwrap();
    assert!(end.is_none(), "{end:?}");
}

// ---- The user only ----

/// The `speech.*` methods.
const SPEECH: [&str; 5] = [
    "speech.attach",
    "speech.state",
    "speech.request",
    "speech.control",
    "speech.status",
];

/// An orchestrator runtime that reports the config it got (its token), and stays up.
struct OrchRt {
    cfg: SpawnConfig,
    _end: AdapterEnd,
}

struct OrchAdapter(mpsc::UnboundedSender<OrchRt>);

impl Adapter for OrchAdapter {
    fn info(&self) -> AdapterInfo {
        AdapterInfo {
            name: "claude-code",
            tier: Tier::Headless,
            description: "test orchestrator runtime",
        }
    }

    fn spawn(&self, cfg: SpawnConfig, _prompt: Option<String>) -> anyhow::Result<AdapterHandle> {
        let (h, end) = AdapterHandle::pair();
        end.emit(
            EventBody::ThreadStarted(SessionPayload {
                session_id: Some("s-orch".into()),
                ..Default::default()
            }),
            None,
        );
        let _ = self.0.send(OrchRt { cfg, _end: end });
        Ok(h)
    }
}

/// The orchestrator's token, from the MCP configuration its runtime got.
fn token_of(rt: &OrchRt) -> String {
    let path = rt.cfg.mcp_config_file.as_ref().expect("an MCP config file");
    let mcp: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    mcp["mcpServers"]["twr"]["env"]["TWR_ORCH_TOKEN"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Not a test: the agent's process of [`only_the_user_reads_aloud`] (run with
/// `TWR_TEST_SPEECH_SOCKET`): it connects, greets, calls every `speech.*` method and writes
/// the answers to `TWR_TEST_SPEECH_OUT`, one per line.
#[test]
fn speech_agent_client() {
    use std::io::{BufRead, BufReader, Write};
    let (Some(socket), Some(out)) = (
        std::env::var_os("TWR_TEST_SPEECH_SOCKET"),
        std::env::var_os("TWR_TEST_SPEECH_OUT"),
    ) else {
        return;
    };
    let mut s = std::os::unix::net::UnixStream::connect(socket).unwrap();
    s.set_read_timeout(Some(WAIT)).unwrap();
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut answers = String::new();
    let calls = std::iter::once(("hello", json!({"client": "agent"}))).chain(SPEECH.iter().map(
        |m| match *m {
            "speech.attach" => (*m, json!(speaker("agent"))),
            _ => (*m, Value::Null),
        },
    ));
    for (i, (method, params)) in calls.enumerate() {
        let line = json!({"id": i + 1, "method": method, "params": params});
        writeln!(s, "{line}").unwrap();
        let mut answer = String::new();
        r.read_line(&mut answer).unwrap();
        answers.push_str(&answer);
    }
    std::fs::write(PathBuf::from(out), answers).unwrap();
}

/// The orchestrator's connection and an agent's get `unauthorized` for every `speech.*`
/// method (none is in their lists), and the hub refuses the orchestrator itself too.
#[tokio::test]
async fn only_the_user_reads_aloud() {
    for m in SPEECH {
        assert!(server::METHODS.contains(&m), "{m}");
        assert!(!server::ORCHESTRATOR_METHODS.contains(&m), "{m}");
        assert!(!server::AGENT_METHODS.contains(&m), "{m}");
    }
    let (tx, mut spawns) = mpsc::unbounded_channel();
    let orch: Arc<dyn Adapter> = Arc::new(OrchAdapter(tx));
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_home(dir.path());
    let listener = server::bind(&paths.socket).await.unwrap();
    let mut config = Config {
        default_runtime: "fake".into(),
        ..Default::default()
    };
    config.orchestrator.runtime = Some("claude-code".into());
    let mut opts = HubOptions::new(paths.db_file(), config);
    opts.adapters = Arc::new(move |name: &str| -> Option<Arc<dyn Adapter>> {
        match name {
            "fake" => Some(Arc::new(FakeAdapter::new())),
            "claude-code" => Some(Arc::clone(&orch)),
            _ => None,
        }
    });
    opts.socket = Some(paths.socket.clone());
    // The orchestrator runtime runs in this process: its token is taken from this process's
    // connections.
    opts.orchestrator_token_unverified = true;
    let hub = Hub::open(opts).await.unwrap();
    let task = tokio::spawn(server::serve(
        hub.clone(),
        listener,
        paths.socket.clone(),
        false,
    ));
    let mut c = Client::connect(&paths.socket).await.unwrap();
    c.hello(json!({"client": "cli"})).await.unwrap();
    for name in ["api", "web"] {
        c.call(
            "thread.new",
            json!({"project": dir.path(), "runtime": "fake", "name": name}),
        )
        .await
        .unwrap();
    }
    let r = c
        .call("say", json!({"message": "coordinate the release"}))
        .await
        .unwrap();
    assert_eq!(r["action"], "delegate", "{r}");
    let rt = timeout(WAIT, spawns.recv()).await.unwrap().unwrap();

    let mut o = Client::connect(&paths.socket).await.unwrap();
    o.hello(json!({"client": "orchestrator", "token": token_of(&rt)}))
        .await
        .unwrap();
    for m in SPEECH {
        let params = if m == "speech.attach" {
            json!(speaker("orch"))
        } else {
            Value::Null
        };
        let e = o.call(m, params).await.unwrap_err();
        let e = e.downcast_ref::<RpcError>().unwrap();
        assert_eq!(e.code, codes::UNAUTHORIZED, "{m}: {e:?}");
        assert_eq!(e.message, format!("the orchestrator may not call {m}"));
    }
    // The hub refuses the orchestrator itself, whatever the server lets through.
    let orch = Caller::Orchestrator;
    let e = hub
        .speech_attach(speaker("orch"), &orch)
        .map(|_| ())
        .unwrap_err();
    assert_eq!(e.code, codes::UNAUTHORIZED);
    let e = hub
        .speech_request(
            &SpeechRequestParams {
                last: Some(1),
                ..Default::default()
            },
            &orch,
        )
        .await
        .unwrap_err();
    assert_eq!(e.code, codes::UNAUTHORIZED);
    let p = SpeechControlParams {
        op: CtlOp::Stop,
        value: None,
        speaker: None,
        attachment: None,
    };
    let e = hub.speech_control(&p, &orch).await.unwrap_err();
    assert_eq!(e.code, codes::UNAUTHORIZED);
    assert_eq!(
        hub.speech_status(&orch).unwrap_err().code,
        codes::UNAUTHORIZED
    );

    // An agent: a process carrying the agent marker.
    let out = dir.path().join("agent-answers");
    let status = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "speech_agent_client", "--test-threads=1"])
        .env("TWR_AGENT", "w1")
        .env("TWR_TEST_SPEECH_SOCKET", &paths.socket)
        .env("TWR_TEST_SPEECH_OUT", &out)
        .stdout(std::process::Stdio::null())
        .status();
    let status = timeout(WAIT * 3, status).await.unwrap().unwrap();
    assert!(status.success());
    let answers: Vec<Value> = std::fs::read_to_string(&out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(answers.len(), 1 + SPEECH.len(), "{answers:?}");
    assert!(
        answers[0]["result"]["identity"]
            .as_str()
            .is_some_and(|i| i.starts_with("agent")),
        "{answers:?}"
    );
    for (a, m) in answers[1..].iter().zip(SPEECH) {
        assert_eq!(a["error"]["code"], codes::UNAUTHORIZED, "{m}: {a}");
        assert!(
            a["error"]["message"]
                .as_str()
                .is_some_and(|e| e.contains("agent")),
            "{m}: {a}"
        );
    }
    assert!(hub
        .speech_status(&Caller::user("cli"))
        .unwrap()
        .speakers
        .is_empty());

    drop(rt);
    c.call("hub.shutdown", Value::Null).await.unwrap();
    task.await.unwrap().unwrap();
}

/// The last messages are the last said, by `seq`: a late text of an older turn (a runtime
/// reopening it) comes where it was said, also across a page of the backwards read.
#[tokio::test]
async fn the_last_messages_are_the_last_said() {
    let th = start().await;
    let h = &th.hub;
    exchange(h, ORCH, 1, "first");
    exchange(h, ORCH, 2, "second");
    // Turn 1's text, said after turn 2's.
    let late = say(h, ORCH, 1, "late in turn one", None).seq;
    let (_, mut a) = attach(&th, &speaker("a")).await.unwrap();
    let r = th.call("speech.request", json!({"last": 1})).await.unwrap();
    assert_eq!(r["count"], 1);
    let SpeechItem::Ctl {
        op: CtlOp::Replace, ..
    } = next(&mut a).await
    else {
        panic!("a replace first")
    };
    let SpeechItem::Msg { seq, text, .. } = next(&mut a).await else {
        panic!("a message")
    };
    assert_eq!((seq, text.as_str()), (late, "late in turn one"));
    let r = th.call("speech.request", json!({"last": 3})).await.unwrap();
    assert_eq!(r["count"], 3);
    let _ = next(&mut a).await;
    let mut texts = Vec::new();
    for _ in 0..3 {
        if let SpeechItem::Msg { text, .. } = next(&mut a).await {
            texts.push(text);
        }
    }
    assert_eq!(texts, ["first", "second", "late in turn one"]);
}

/// A switch reads the thread it leaves through all it said before, however much: a long turn
/// (more streamed chunks than the feed's queue) still gets its last text read.
#[tokio::test]
async fn a_switch_reads_all_the_old_thread_said() {
    let th = start().await;
    let h = &th.hub;
    let mut att = h
        .speech_attach(speaker("mac"), &Caller::user("speak"))
        .unwrap();
    // Before the feed runs: a long streamed turn, its final text, then the switch.
    turn(h, ORCH, 1, TurnFrom::User, None);
    for i in 0..1500 {
        on(
            h,
            ORCH,
            1,
            EventBody::AgentText(AgentText {
                text: format!("chunk {i} "),
                delta: true,
                ..Default::default()
            }),
        );
    }
    say(h, ORCH, 1, "The end of a long turn.", None);
    orchestrator(h, "o2");
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    let (thread, _, text, _, _, _) = msg(&item);
    assert_eq!((thread, text), (ORCH, "The end of a long turn."));
    let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
    assert_eq!(
        item,
        SpeechItem::Orchestrator {
            thread: "o2".into()
        }
    );
}

/// Several switches before the feed gets to them are followed one after the other: what the
/// orchestrator in between said is read too.
#[tokio::test]
async fn switches_are_followed_in_order() {
    let th = start().await;
    let h = &th.hub;
    let mut att = h
        .speech_attach(speaker("mac"), &Caller::user("speak"))
        .unwrap();
    // Before the feed runs: to B, B's reply, to C, C's reply.
    orchestrator(h, "ob");
    exchange(h, "ob", 1, "From B.");
    orchestrator(h, "oc");
    exchange(h, "oc", 1, "From C.");
    let mut seen = Vec::new();
    for _ in 0..4 {
        let item = timeout(WAIT, att.next()).await.unwrap().unwrap();
        seen.push(match item {
            SpeechItem::Orchestrator { thread } => format!("to {thread}"),
            SpeechItem::Msg { text, .. } => text,
            other => panic!("{other:?}"),
        });
    }
    assert_eq!(seen, ["to ob", "From B.", "to oc", "From C."]);
}

/// A worker thread `id` called so (stopped: nothing runs).
fn worker(hub: &Hub, id: &str) {
    hub.append(
        id,
        None,
        Source::Hub,
        EventBody::ThreadCreated(ThreadCreated {
            name: id.into(),
            box_name: "local".into(),
            runtime: "fake".into(),
            ..Default::default()
        }),
        None,
    )
    .unwrap();
    hub.append(
        id,
        None,
        Source::Hub,
        EventBody::ThreadStopped(Default::default()),
        None,
    )
    .unwrap();
}

/// Attention item `attn` of `thread` raised for `reason`, its summary words no announcement
/// may say.
fn raise(hub: &Hub, thread: &str, attn: &str, reason: AttentionReason) {
    hub.append(
        thread,
        None,
        Source::Hub,
        EventBody::AttentionRaised(AttentionRaised {
            attn_id: attn.into(),
            reason,
            summary: "Bash rm -rf SECRET".into(),
            options: vec!["allow".into(), "deny".into()],
            ..Default::default()
        }),
        None,
    )
    .unwrap();
}

/// Attention item `attn` of `thread` answered.
fn resolve(hub: &Hub, thread: &str, attn: &str) {
    hub.append(
        thread,
        None,
        Source::Hub,
        EventBody::AttentionResolved(AttentionResolved {
            attn_id: attn.into(),
            answer: Some(twr_core::adapter::Answer::allow()),
            ..Default::default()
        }),
        None,
    )
    .unwrap();
}

/// A speaker of `device` reading everything and announcements.
fn listener(device: &str) -> SpeechAttachParams {
    SpeechAttachParams {
        read: vec![ReadKind::Replies, ReadKind::Commentary, ReadKind::Attention],
        ..speaker(device)
    }
}

fn announce(key: &str, text: &str) -> SpeechItem {
    SpeechItem::Announce {
        key: key.into(),
        text: text.into(),
    }
}

/// Only a speaker that reads `attention` hears that something needs the user, in a fixed
/// sentence with the thread's name (never the item's words): a thread's raises close together
/// are one announcement, of the most urgent; one raised again while open is no news; one
/// answered within the hold is never said; the hub's own items are twr's; and once every item
/// an announcement said is answered, it is retracted.
#[tokio::test]
async fn attention_is_announced_to_speakers_that_ask() {
    let th = start().await;
    let h = &th.hub;
    for w in ["api", "docs", "web"] {
        worker(h, w);
    }
    let (_, mut ears) = attach(&th, &listener("ears")).await.unwrap();
    let (_, mut plain) = attach(&th, &speaker("plain")).await.unwrap();

    raise(h, "api", "api:q1", AttentionReason::Question);
    raise(h, "api", "api:p1", AttentionReason::Permission);
    let item = next(&mut ears).await;
    assert_eq!(item, announce("api", "api needs your permission"));
    // Raised again while open (new input): no news.
    raise(h, "api", "api:p1", AttentionReason::Permission);
    // Answered at once: never said, though raised before the hub's question.
    raise(h, "web", "web:p1", AttentionReason::Permission);
    resolve(h, "web", "web:p1");
    raise(
        h,
        twr_core::event::HUB_THREAD,
        "hub:route1",
        AttentionReason::Question,
    );
    assert_eq!(
        next(&mut ears).await,
        announce(twr_core::event::HUB_THREAD, "twr has a question for you")
    );
    raise(h, "docs", "docs:s1", AttentionReason::Stalled);
    assert_eq!(next(&mut ears).await, announce("docs", "docs is stalled"));

    // The plain speaker heard none of it: its next item is the next message.
    exchange(h, ORCH, 1, "Hello.");
    said(&mut plain, "Hello.", MsgKind::Message, Origin::Live).await;
    said(&mut ears, "Hello.", MsgKind::Message, Origin::Live).await;

    // One of api's two answered: still open. Both: retracted.
    resolve(h, "api", "api:p1");
    resolve(h, "api", "api:q1");
    assert_eq!(
        next(&mut ears).await,
        SpeechItem::Retract { key: "api".into() }
    );
    // A thread stopped closes its blocking items, and so its announcement.
    raise(h, "web", "web:p2", AttentionReason::Permission);
    assert_eq!(
        next(&mut ears).await,
        announce("web", "web needs your permission")
    );
    h.append(
        "web",
        None,
        Source::Hub,
        EventBody::ThreadStopped(Default::default()),
        None,
    )
    .unwrap();
    assert_eq!(
        next(&mut ears).await,
        SpeechItem::Retract { key: "web".into() }
    );
    exchange(h, ORCH, 2, "Bye.");
    said(&mut ears, "Bye.", MsgKind::Message, Origin::Live).await;
    said(&mut plain, "Bye.", MsgKind::Message, Origin::Live).await;
    drop((ears, plain));
    th.stop().await;
}

/// Announcements are live only: an item raised while the speaker was away is never said when
/// it attaches again (the messages said meanwhile are caught up, none counted for it), and
/// what comes after is.
#[tokio::test]
async fn announcements_are_never_caught_up() {
    let th = start().await;
    let h = &th.hub;
    for w in ["api", "docs", "web"] {
        worker(h, w);
    }
    let (ack, mut ears) = attach(&th, &listener("ears")).await.unwrap();
    raise(h, "api", "api:p1", AttentionReason::Permission);
    assert_eq!(
        next(&mut ears).await,
        announce("api", "api needs your permission")
    );
    drop(ears);
    th.detached("ears").await;

    exchange(h, ORCH, 1, "While away.");
    raise(h, "web", "web:p1", AttentionReason::Permission);
    let p = SpeechAttachParams {
        watermarks: BTreeMap::from([(ORCH.to_string(), ack.head)]),
        ..listener("ears")
    };
    let (_, mut ears) = attach(&th, &p).await.unwrap();
    said(&mut ears, "While away.", MsgKind::Message, Origin::Catchup).await;
    raise(h, "docs", "docs:q1", AttentionReason::Question);
    assert_eq!(
        next(&mut ears).await,
        announce("docs", "docs has a question")
    );
    exchange(h, ORCH, 2, "Back.");
    said(&mut ears, "Back.", MsgKind::Message, Origin::Live).await;
    drop(ears);
    th.stop().await;
}

// ---- Following a turn's answer as it is written (`speech.request` with `follow`) ----

/// A thread `id` of runtime `runtime` (stopped: nothing runs; the test writes its events).
fn thread_of(hub: &Hub, id: &str, runtime: &str) {
    hub.append(
        id,
        None,
        Source::Hub,
        EventBody::ThreadCreated(ThreadCreated {
            name: id.into(),
            box_name: "local".into(),
            runtime: runtime.into(),
            ..Default::default()
        }),
        None,
    )
    .unwrap();
}

/// A text of turn `n` as Codex writes it: of `item`, in `phase`, a delta or the final one.
fn codex(hub: &Hub, thread: &str, n: u64, text: &str, phase: &str, item: &str, fin: bool) -> Event {
    let mut ext = JsonMap::new();
    ext.insert("codex".into(), json!({"phase": phase, "item": item}));
    on(
        hub,
        thread,
        n,
        EventBody::AgentText(AgentText {
            text: text.into(),
            delta: !fin,
            is_final: fin,
            ext: Some(ext),
            ..Default::default()
        }),
    )
}

/// The next follow item (a live message the feed sends meanwhile is skipped).
async fn next_follow(link: &mut SpeechLink) -> SpeechItem {
    loop {
        let item = next(link).await;
        match item {
            SpeechItem::Msg {
                origin: Origin::Live,
                ..
            } => continue,
            _ => return item,
        }
    }
}

/// A part's fields: (n, text, end, truncated, drop).
fn part(item: &SpeechItem) -> (u32, &str, bool, bool, bool) {
    match item {
        SpeechItem::Part {
            n,
            text,
            end,
            truncated,
            drop,
            ..
        } => (*n, text, *end, *truncated, *drop),
        _ => panic!("not a part: {item:?}"),
    }
}

/// The next follow item is `follow_end`: the follow is over. Its batch.
async fn follow_ended(link: &mut SpeechLink) -> u64 {
    match next_follow(link).await {
        SpeechItem::FollowEnd { batch } => batch,
        item => panic!("expected the follow's end, got {item:?}"),
    }
}

/// The batch of a `follow` item.
fn follow_batch(item: &SpeechItem) -> u64 {
    match item {
        SpeechItem::Follow { batch, .. } => *batch,
        _ => panic!("not a follow: {item:?}"),
    }
}

/// Asks for message `seq` the old way, and checks that its `replace` is the next item a
/// follow would have sent before: nothing of the follow came meanwhile.
async fn nothing_more_followed(th: &TestHub, link: &mut SpeechLink, seq: u64) {
    th.call("speech.request", json!({"thread": "c1", "seq": seq}))
        .await
        .unwrap();
    let item = next_follow(link).await;
    assert!(
        matches!(
            item,
            SpeechItem::Ctl {
                op: CtlOp::Replace,
                ..
            }
        ),
        "{item:?}"
    );
    next_follow(link).await;
}

/// Codex's final answer is read as it is written, sentence by sentence, never inside an open
/// code block; commentary never; its final text adds only what was not read.
#[tokio::test]
async fn a_codex_answer_is_followed_as_it_is_written() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let r = th
        .call(
            "speech.request",
            json!({"thread": "c1", "follow": true, "speaker": "dev1"}),
        )
        .await
        .unwrap();
    assert_eq!(
        r,
        json!({"count": 0, "speakers": 1, "thread": "c1", "turn": 1, "following": true, "streaming": true})
    );
    codex(
        h,
        "c1",
        1,
        "COMMENTARY I will check. ",
        "commentary",
        "m0",
        false,
    );
    codex(
        h,
        "c1",
        1,
        "COMMENTARY I will check. Then more.",
        "commentary",
        "m0",
        true,
    );
    let first = codex(
        h,
        "c1",
        1,
        "Hola, ya revisé el módulo. ",
        "final_answer",
        "m1",
        false,
    );
    let item = next_follow(&mut link).await;
    assert_eq!(
        item,
        SpeechItem::Follow {
            thread: "c1".into(),
            turn: 1,
            batch: match &item {
                SpeechItem::Follow { batch, .. } => *batch,
                _ => 0,
            }
        }
    );
    let p = next_follow(&mut link).await;
    assert_eq!(
        part(&p),
        (0, "Hola, ya revisé el módulo. ", false, false, false)
    );
    let SpeechItem::Part { seq, .. } = p else {
        unreachable!()
    };
    assert_eq!(seq, first.seq, "the first delta's seq");
    let rest = [
        "Encontré dos ",
        "errores en la validación.\n\n```rust\nfn x() {\n\n",
        "  y.\n}\n",
        "```\n\nListo, ",
        "ya está.",
    ];
    for d in rest {
        codex(h, "c1", 1, d, "final_answer", "m1", false);
    }
    let full = format!("Hola, ya revisé el módulo. {}", rest.concat());
    let fin = codex(h, "c1", 1, &full, "final_answer", "m1", true);
    end(h, "c1", 1);
    let mut got = vec!["Hola, ya revisé el módulo. ".to_string()];
    loop {
        let p = next_follow(&mut link).await;
        let (n, text, end, truncated, _) = part(&p);
        assert_eq!(n, 0);
        assert!(!text.contains("COMMENTARY"));
        got.push(text.to_string());
        // Never a part ending inside the code block.
        assert_eq!(got.concat().matches("```").count() % 2, 0, "{got:?}");
        if end {
            assert!(!truncated);
            let SpeechItem::Part { seq, .. } = p else {
                unreachable!()
            };
            assert_eq!(seq, fin.seq, "the final text's seq at its end");
            break;
        }
    }
    assert_eq!(got.concat(), full, "each word once, none again: {got:?}");
    assert_eq!(got[1], "Encontré dos errores en la validación.\n\n");
    assert_eq!(got.last().unwrap(), "Listo, ya está.");
    assert_eq!(follow_ended(&mut link).await, follow_batch(&item));
    nothing_more_followed(&th, &mut link, fin.seq).await;
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn interleaved_codex_items_keep_their_own_spoken_prefixes_and_ends() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call(
        "speech.request",
        json!({"thread": "c1", "follow": true, "speaker": "dev1"}),
    )
    .await
    .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);
    for (item, text, final_, expected) in [
        ("A", "One. ", false, (0, "One. ", false, false, false)),
        ("B", "Two. ", false, (1, "Two. ", false, false, false)),
        (
            "A",
            "One. The tail",
            true,
            (0, "The tail", true, false, false),
        ),
        ("B", "Three. ", false, (1, "Three. ", false, false, false)),
        ("B", "A different answer.", true, (1, "", true, true, false)),
    ] {
        codex(h, "c1", 1, text, "final_answer", item, final_);
        assert_eq!(part(&next_follow(&mut link).await), expected);
    }
    codex(h, "c1", 1, "One. The tail", "final_answer", "A", true);
    codex(h, "c1", 1, "Never read this. ", "commentary", "C", false);
    codex(h, "c1", 1, "Never read this.", "commentary", "C", true);
    codex(
        h,
        "c1",
        1,
        "Three. Unfinished words",
        "final_answer",
        "D",
        false,
    );
    assert_eq!(
        part(&next_follow(&mut link).await),
        (2, "Three. ", false, false, false)
    );
    codex(h, "c1", 1, "Four.", "final_answer", "E", true);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (3, "Four.", true, false, false)
    );
    end(h, "c1", 1);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (2, "", true, true, false)
    );
    assert_eq!(follow_ended(&mut link).await, batch);
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn an_itemless_final_is_read_whole_between_two_named_drafts() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);
    for (n, id, text) in [(0, "A", "First. "), (1, "B", "Second. ")] {
        codex(h, "c1", 1, text, "final_answer", id, false);
        assert_eq!(
            part(&next_follow(&mut link).await),
            (n, text, false, false, false)
        );
    }
    say(h, "c1", 1, "Standalone.", Some("final_answer"));
    part_said(&mut link, 2, "Standalone.").await;
    codex(h, "c1", 1, "First. First tail.", "final_answer", "A", true);
    part_said(&mut link, 0, "First tail.").await;
    codex(
        h,
        "c1",
        1,
        "Second. Second tail.",
        "final_answer",
        "B",
        true,
    );
    part_said(&mut link, 1, "Second tail.").await;
    end(h, "c1", 1);
    assert_eq!(follow_ended(&mut link).await, batch);
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn blank_codex_finals_read_buffered_text_even_after_adapter_eviction() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call(
        "speech.request",
        json!({"thread": "c1", "follow": true, "speaker": "dev1"}),
    )
    .await
    .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);
    codex(
        h,
        "c1",
        1,
        "First sentence. Last words",
        "final_answer",
        "A",
        false,
    );
    assert_eq!(
        part(&next_follow(&mut link).await),
        (0, "First sentence. ", false, false, false)
    );
    codex(h, "c1", 1, "Done", "final_answer", "B", false);
    codex(h, "c1", 1, "All set", "final_answer", "C", false);
    // A lost its phase in the adapter. Only an exact item match can close it.
    on(
        h,
        "c1",
        1,
        EventBody::AgentText(AgentText {
            is_final: true,
            ext: Some(JsonMap::from_iter([(
                "codex".into(),
                json!({"item": "unknown", "truncated": true}),
            )])),
            ..Default::default()
        }),
    );
    codex(h, "c1", 1, "", "commentary", "A", true);
    for (ext, expected) in [
        (
            json!({"item": "A", "truncated": true}),
            (0, "Last words", true, false, false),
        ),
        (
            json!({"phase": "final_answer", "item": "B", "truncated": true}),
            (1, "Done", true, false, false),
        ),
        (
            json!({"phase": "final_answer", "item": "C"}),
            (2, "All set", true, false, false),
        ),
    ] {
        on(
            h,
            "c1",
            1,
            EventBody::AgentText(AgentText {
                is_final: true,
                ext: Some(JsonMap::from_iter([("codex".into(), ext)])),
                ..Default::default()
            }),
        );
        assert_eq!(part(&next_follow(&mut link).await), expected);
    }
    codex(h, "c1", 1, "Another sentence. ", "final_answer", "D", false);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (3, "Another sentence. ", false, false, false)
    );
    codex(h, "c1", 1, "Never read this.", "commentary", "E", false);
    for (id, text) in [
        ("E", "Never read this."),
        ("D", "Another sentence. Unread tail."),
    ] {
        on(
            h,
            "c1",
            1,
            EventBody::AgentText(AgentText {
                text: text.into(),
                is_final: true,
                ext: Some(JsonMap::from_iter([("codex".into(), json!({"item": id}))])),
                ..Default::default()
            }),
        );
    }
    part_said(&mut link, 3, "Unread tail.").await;
    end(h, "c1", 1);
    assert_eq!(follow_ended(&mut link).await, batch);
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn a_follow_bounds_item_state_without_forgetting_what_it_read() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call(
        "speech.request",
        json!({"thread": "c1", "follow": true, "speaker": "dev1"}),
    )
    .await
    .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);
    codex(h, "c1", 1, "One. ", "final_answer", "A", false);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (0, "One. ", false, false, false)
    );
    for n in 1..32 {
        codex(
            h,
            "c1",
            1,
            "Buffered",
            "final_answer",
            &n.to_string(),
            false,
        );
    }
    // With 32 open streams, a new item plays from its final in full.
    codex(h, "c1", 1, "At the limit. ", "final_answer", "B", false);
    on(
        h,
        "c1",
        1,
        EventBody::AgentText(AgentText {
            text: "Unphased text for B.".into(),
            is_final: true,
            ext: Some(JsonMap::from_iter([("codex".into(), json!({"item": "B"}))])),
            ..Default::default()
        }),
    );
    codex(h, "c1", 1, "Buffered.", "final_answer", "1", true);
    part_said(&mut link, 1, "Buffered.").await;
    codex(
        h,
        "c1",
        1,
        "After space freed. ",
        "final_answer",
        "B",
        false,
    );
    codex(
        h,
        "c1",
        1,
        "At the limit. After space freed.",
        "final_answer",
        "B",
        true,
    );
    assert_eq!(
        part(&next_follow(&mut link).await),
        (2, "At the limit. After space freed.", true, false, false)
    );
    for n in 2..32 {
        codex(
            h,
            "c1",
            1,
            "Buffered.",
            "final_answer",
            &n.to_string(),
            true,
        );
        assert_eq!(
            part(&next_follow(&mut link).await),
            (n + 1, "Buffered.", true, false, false)
        );
    }
    // Itemless blanks leave the completed IDs and A's offset alone.
    for _ in 0..40 {
        on(
            h,
            "c1",
            1,
            EventBody::AgentText(AgentText {
                is_final: true,
                ext: Some(JsonMap::from_iter([(
                    "codex".into(),
                    json!({"phase": "final_answer"}),
                )])),
                ..Default::default()
            }),
        );
    }
    codex(h, "c1", 1, "At the limit.", "final_answer", "B", true);
    for n in 1..32 {
        codex(
            h,
            "c1",
            1,
            "Buffered.",
            "final_answer",
            &n.to_string(),
            true,
        );
    }
    codex(h, "c1", 1, "One. Last words", "final_answer", "A", true);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (0, "Last words", true, false, false)
    );
    codex(h, "c1", 1, "One. Last words", "final_answer", "A", true);
    end(h, "c1", 1);
    assert_eq!(follow_ended(&mut link).await, batch);
    drop(link);
    th.stop().await;
}

/// Another runtime says which text is the reply only at the turn's end: its last final text
/// is sent whole then, never what came before it.
#[tokio::test]
async fn another_runtimes_reply_is_read_at_the_turns_end() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let r = th
        .call(
            "speech.request",
            json!({"thread": "c1", "turn": 1, "follow": true}),
        )
        .await
        .unwrap();
    assert_eq!(
        (r["following"].clone(), r["streaming"].clone()),
        (json!(true), json!(false))
    );
    delta(h, "c1", 1, "Let me look. ");
    say(h, "c1", 1, "Let me look.", None);
    delta(h, "c1", 1, "It works. Done.");
    let reply = say(h, "c1", 1, "It works. Done.", None);
    end(h, "c1", 1);
    assert!(matches!(
        next_follow(&mut link).await,
        SpeechItem::Follow { turn: 1, .. }
    ));
    let p = next_follow(&mut link).await;
    assert_eq!(part(&p), (0, "It works. Done.", true, false, false));
    follow_ended(&mut link).await;
    nothing_more_followed(&th, &mut link, reply.seq).await;
    drop(link);
    th.stop().await;
}

/// A turn that had ended is read as stored, its answer only; a request without `follow` is
/// as before, and `turn` alone is refused.
#[tokio::test]
async fn a_turn_that_ended_reads_its_answer_and_old_requests_are_unchanged() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    // A client tells a hub that follows from an older one by `speech.status`.
    let st = th.call("speech.status", Value::Null).await.unwrap();
    assert_eq!(
        st["features"],
        json!(["follow", "attachment", "follow-after"])
    );
    turn(h, "c1", 1, TurnFrom::User, None);
    codex(h, "c1", 1, "Checking.", "commentary", "m0", true);
    let answer = codex(h, "c1", 1, "All good.", "final_answer", "m1", true);
    end(h, "c1", 1);
    let r = th
        .call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    assert_eq!(
        r,
        json!({"count": 1, "speakers": 1, "thread": "c1", "turn": 1, "following": false, "streaming": false})
    );
    assert!(matches!(
        next_follow(&mut link).await,
        SpeechItem::Ctl {
            op: CtlOp::Replace,
            ..
        }
    ));
    let m = next_follow(&mut link).await;
    assert_eq!(msg(&m).2, "All good.");
    assert_eq!(msg(&m).3, MsgKind::Reply);
    // The old way: as before, no follow fields.
    let r = th
        .call("speech.request", json!({"thread": "c1", "seq": answer.seq}))
        .await
        .unwrap();
    assert_eq!(r, json!({"count": 1, "speakers": 1, "thread": "c1"}));
    let e = th
        .call("speech.request", json!({"thread": "c1", "turn": 1}))
        .await
        .unwrap_err();
    assert_eq!(code(&e), codes::BAD_REQUEST);
    let e = th
        .call(
            "speech.request",
            json!({"thread": "c1", "follow": true, "last": 2}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&e), codes::BAD_REQUEST);
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn commanded_turn_follow_reads_stored_answers_then_streams_while_running() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);
    end(h, "c1", 1);
    turn(h, "c1", 2, TurnFrom::User, None);
    codex(h, "c1", 2, "Checking.", "commentary", "progress", true);
    codex(h, "c1", 2, "First answer.", "final_answer", "A", true);
    codex(h, "c1", 2, "Second answer.", "final_answer", "B", true);
    codex(h, "c1", 2, "Already underway. ", "final_answer", "C", false);

    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    let response = th
        .call(
            "speech.request",
            json!({"thread": "c1", "turn": 2, "follow": true}),
        )
        .await
        .unwrap();
    assert_eq!(
        response,
        json!({"count": 0, "speakers": 1, "thread": "c1", "turn": 2, "following": true, "streaming": true})
    );
    let begin = next_follow(&mut link).await;
    assert!(matches!(begin, SpeechItem::Follow { turn: 2, .. }));
    let batch = follow_batch(&begin);
    part_said(&mut link, 0, "First answer.").await;
    part_said(&mut link, 1, "Second answer.").await;
    assert_eq!(
        part(&next_follow(&mut link).await),
        (2, "Already underway. ", false, false, false)
    );

    codex(h, "c1", 1, "Late from turn 1.", "final_answer", "C", true);
    codex(h, "c1", 2, "More progress. ", "commentary", "live", false);
    codex(h, "c1", 2, "More progress.", "commentary", "live", true);
    codex(h, "c1", 2, "First answer.", "final_answer", "A", true);
    codex(h, "c1", 2, "Live sentence. ", "final_answer", "C", false);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (2, "Live sentence. ", false, false, false)
    );
    let last = codex(
        h,
        "c1",
        2,
        "Already underway. Live sentence. Done.",
        "final_answer",
        "C",
        true,
    );
    part_said(&mut link, 2, "Done.").await;
    end(h, "c1", 2);
    assert_eq!(follow_ended(&mut link).await, batch);
    nothing_more_followed(&th, &mut link, last.seq).await;
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn commanded_turn_follow_reads_all_completed_answers_once() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);
    codex(h, "c1", 1, "Another turn.", "final_answer", "A", true);
    end(h, "c1", 1);
    turn(h, "c1", 2, TurnFrom::User, None);
    let first = codex(h, "c1", 2, "First answer.", "final_answer", "A", true);
    codex(h, "c1", 2, "Checking.", "commentary", "progress", true);
    let second = codex(h, "c1", 2, "Second answer.", "final_answer", "B", true);
    codex(h, "c1", 2, "First answer.", "final_answer", "A", true);
    end(h, "c1", 2);

    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    let response = th
        .call(
            "speech.request",
            json!({"thread": "c1", "turn": 2, "follow": true}),
        )
        .await
        .unwrap();
    assert_eq!(
        response,
        json!({"count": 2, "speakers": 1, "thread": "c1", "turn": 2, "following": false, "streaming": false})
    );
    replaced(&mut link, 2).await;
    for (answer, text) in [(first, "First answer."), (second, "Second answer.")] {
        let item = said(&mut link, text, MsgKind::Reply, Origin::Request).await;
        assert!(
            matches!(item, SpeechItem::Msg { seq, turn: Some(2), truncated: false, .. }
            if seq == answer.seq)
        );
    }
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn a_late_final_is_only_read_by_a_follow_requested_after_completion() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);

    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    let follow = || {
        th.call(
            "speech.request",
            json!({"thread": "c1", "turn": 1, "follow": true}),
        )
    };
    assert_eq!(follow().await.unwrap()["following"], true);
    let batch = follow_batch(&next_follow(&mut link).await);

    let first = codex(h, "c1", 1, "Before the end.", "final_answer", "A", true);
    part_said(&mut link, 0, "Before the end.").await;
    end(h, "c1", 1);
    let late = codex(h, "c1", 1, "After the end.", "final_answer", "B", true);
    assert_eq!(follow_ended(&mut link).await, batch);

    let response = follow().await.unwrap();
    assert_eq!(response["following"], false);
    assert_eq!(response["count"], 2);
    replaced(&mut link, 2).await;
    for (answer, text) in [(first, "Before the end."), (late, "After the end.")] {
        let item = said(&mut link, text, MsgKind::Reply, Origin::Request).await;
        assert!(matches!(item, SpeechItem::Msg { seq, turn: Some(1), .. } if seq == answer.seq));
    }
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn commanded_turn_follow_includes_late_finals_tagged_with_that_turn() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);
    let first = codex(h, "c1", 1, "Before the end.", "final_answer", "A", true);
    end(h, "c1", 1);
    turn(h, "c1", 2, TurnFrom::User, None);
    codex(h, "c1", 2, "From turn 2.", "final_answer", "B", true);
    codex(
        h,
        "c1",
        1,
        "Late commentary.",
        "commentary",
        "progress",
        true,
    );
    let late = codex(
        h,
        "c1",
        1,
        "After turn 2 started.",
        "final_answer",
        "B",
        true,
    );
    codex(h, "c1", 1, "Before the end.", "final_answer", "A", true);
    codex(h, "c1", 2, "Still turn 2.", "final_answer", "C", true);

    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    let response = th
        .call(
            "speech.request",
            json!({"thread": "c1", "turn": 1, "follow": true}),
        )
        .await
        .unwrap();
    assert_eq!(
        (response["count"].as_u64(), response["following"].as_bool()),
        (Some(2), Some(false))
    );
    replaced(&mut link, 2).await;
    for (answer, text) in [(first, "Before the end."), (late, "After turn 2 started.")] {
        let item = said(&mut link, text, MsgKind::Reply, Origin::Request).await;
        assert!(
            matches!(item, SpeechItem::Msg { seq, turn: Some(1), truncated: false, .. }
            if seq == answer.seq)
        );
    }
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn follow_after_reads_straddling_items_whole_in_running_and_ended_turns() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();

    for (n, ended) in [(1, false), (2, true)] {
        turn(h, "c1", n, TurnFrom::User, None);
        codex(h, "c1", n, "Already finished.", "final_answer", "A", true);
        let first_delta = codex(h, "c1", n, "Old prefix. ", "final_answer", "B", false);
        let cutoff = say(h, "c1", n, "At the boundary.", Some("commentary")).seq;
        assert_eq!(cutoff, first_delta.seq + 1);
        codex(h, "c1", n, "Old suffix. ", "final_answer", "B", false);
        codex(
            h,
            "c1",
            n,
            "Old prefix. Old suffix.",
            "final_answer",
            "B",
            true,
        );
        codex(h, "c1", n, "Already finished.", "final_answer", "A", true);
        codex(h, "c1", n, "Silent commentary.", "commentary", "X", true);
        codex(
            h,
            "c1",
            n,
            "New prefix. New tail",
            "final_answer",
            "C",
            false,
        );
        if ended {
            codex(
                h,
                "c1",
                n,
                "New prefix. New tail",
                "final_answer",
                "C",
                true,
            );
            codex(h, "c1", n, "New final.", "final_answer", "D", true);
            end(h, "c1", n);
            // The first delta can be archived while the final remains in the hot log.
            let archive = twr_hub::archive::open(&twr_hub::archive::path_of(&th.db)).unwrap();
            archive
                .execute("ATTACH DATABASE ?1 AS hot", [th.db.to_str().unwrap()])
                .unwrap();
            archive
                .execute(
                    "INSERT INTO events SELECT * FROM hot.events WHERE id = ?1",
                    [&first_delta.id],
                )
                .unwrap();
            archive
                .execute("DELETE FROM hot.events WHERE id = ?1", [&first_delta.id])
                .unwrap();
        }
        let response = th
            .call(
                "speech.request",
                json!({
                    "thread": "c1", "follow": true, "turn": n, "after": cutoff
                }),
            )
            .await
            .unwrap();
        assert_eq!(response["following"], !ended);
        if ended {
            assert_eq!(response["count"], 3);
            replaced(&mut link, 3).await;
            assert_eq!(
                msg(&next_follow(&mut link).await).2,
                "Old prefix. Old suffix."
            );
            assert_eq!(msg(&next_follow(&mut link).await).2, "New prefix. New tail");
            assert_eq!(msg(&next_follow(&mut link).await).2, "New final.");
            let response = th
                .call(
                    "speech.request",
                    json!({
                        "thread": "c1", "follow": true, "turn": n
                    }),
                )
                .await
                .unwrap();
            assert_eq!(response["count"], 4);
            replaced(&mut link, 4).await;
            for text in [
                "Already finished.",
                "Old prefix. Old suffix.",
                "New prefix. New tail",
                "New final.",
            ] {
                assert_eq!(msg(&next_follow(&mut link).await).2, text);
            }
        } else {
            let batch = follow_batch(&next_follow(&mut link).await);
            part_said(&mut link, 0, "Old prefix. Old suffix.").await;
            assert_eq!(
                part(&next_follow(&mut link).await),
                (1, "New prefix. ", false, false, false)
            );
            codex(
                h,
                "c1",
                n,
                "New prefix. New tail",
                "final_answer",
                "C",
                true,
            );
            part_said(&mut link, 1, "New tail").await;
            codex(h, "c1", n, "New final.", "final_answer", "D", true);
            part_said(&mut link, 2, "New final.").await;
            end(h, "c1", n);
            assert_eq!(follow_ended(&mut link).await, batch);
        }
    }

    let error = th
        .call(
            "speech.request",
            json!({"thread": "c1", "last": 1, "after": 0}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&error), codes::BAD_REQUEST);
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn follow_after_reads_an_itemless_unphased_reply_by_its_final() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "fake");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let cutoff = on(
        h,
        "c1",
        1,
        EventBody::AgentText(AgentText {
            text: "Old prefix".into(),
            delta: true,
            ..Default::default()
        }),
    )
    .seq;
    let follow = json!({"thread": "c1", "follow": true, "turn": 1, "after": cutoff});
    th.call("speech.request", follow.clone()).await.unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);
    say(h, "c1", 1, "Old prefix and tail.", None);
    end(h, "c1", 1);
    part_said(&mut link, 0, "Old prefix and tail.").await;
    assert_eq!(follow_ended(&mut link).await, batch);
    let response = th.call("speech.request", follow).await.unwrap();
    assert_eq!(response["count"], 1);
    replaced(&mut link, 1).await;
    assert_eq!(msg(&next_follow(&mut link).await).2, "Old prefix and tail.");
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn unrelated_itemless_finals_do_not_end_a_cutoff_deferred_answer() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let cutoff = codex(h, "c1", 1, "Old prefix. ", "final_answer", "", false).seq;
    say(h, "c1", 1, "Commentary.", Some("commentary"));
    say(
        h,
        "c1",
        1,
        "A phaseless final before the first suffix.",
        None,
    );
    let request = json!({"thread": "c1", "follow": true, "turn": 1, "after": cutoff});
    th.call("speech.request", request.clone()).await.unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);

    codex(h, "c1", 1, "First suffix. ", "final_answer", "", false);
    say(h, "c1", 1, "More commentary.", Some("commentary"));
    say(h, "c1", 1, "A phaseless final during the answer.", None);
    codex(h, "c1", 1, "Second suffix. ", "final_answer", "", false);
    let whole = "Old prefix. First suffix. Second suffix.";
    say(h, "c1", 1, whole, Some("final_answer"));
    part_said(&mut link, 0, whole).await;

    codex(h, "c1", 1, "Fresh answer. ", "final_answer", "", false);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (1, "Fresh answer. ", false, false, false)
    );
    say(h, "c1", 1, "Fresh answer. Tail.", Some("final_answer"));
    part_said(&mut link, 1, "Tail.").await;
    end(h, "c1", 1);
    assert_eq!(follow_ended(&mut link).await, batch);

    let response = th.call("speech.request", request).await.unwrap();
    assert_eq!(response["count"], 2);
    replaced(&mut link, 2).await;
    assert_eq!(msg(&next_follow(&mut link).await).2, whole);
    assert_eq!(msg(&next_follow(&mut link).await).2, "Fresh answer. Tail.");
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn a_named_final_closes_an_itemless_cutoff_answer() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let cutoff = codex(h, "c1", 1, "Old prefix. ", "final_answer", "", false).seq;
    th.call(
        "speech.request",
        json!({"thread": "c1", "follow": true, "after": cutoff}),
    )
    .await
    .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);

    codex(h, "c1", 1, "Old suffix. ", "final_answer", "", false);
    codex(
        h,
        "c1",
        1,
        "Old prefix. Old suffix.",
        "final_answer",
        "A",
        true,
    );
    part_said(&mut link, 0, "Old prefix. Old suffix.").await;

    codex(h, "c1", 1, "Fresh answer. ", "final_answer", "", false);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (1, "Fresh answer. ", false, false, false)
    );
    say(h, "c1", 1, "Fresh answer. Tail.", Some("final_answer"));
    part_said(&mut link, 1, "Tail.").await;
    end(h, "c1", 1);
    assert_eq!(follow_ended(&mut link).await, batch);
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn first_final_finds_a_late_readable_original_in_the_log_and_archive() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);
    codex(h, "c1", 1, "Checking.", "commentary", "A", true);
    on(
        h,
        "c1",
        1,
        EventBody::AgentText(AgentText {
            text: "Final without a phase.".into(),
            is_final: true,
            ext: Some(JsonMap::from_iter([("codex".into(), json!({"item": "A"}))])),
            ..Default::default()
        }),
    );
    codex(h, "c1", 1, "A delta.", "final_answer", "A", false);
    codex(h, "c1", 1, " \t\n\u{2003}", "final_answer", "A", true);
    end(h, "c1", 1);
    turn(h, "c1", 2, TurnFrom::User, None);
    codex(h, "c1", 2, "Different turn.", "final_answer", "A", true);
    codex(h, "c1", 1, &" ".repeat(5000), "final_answer", "A", true);
    let full = format!("{}{}", " ".repeat(600), "Late original. ".repeat(300));
    let original = codex(h, "c1", 1, &full, "final_answer", "A", true);
    assert!(matches!(&original.body, EventBody::AgentText(t) if t.text.trim().is_empty()));
    codex(h, "c1", 1, "Later copy.", "final_answer", "A", true);
    end(h, "c1", 2);

    let lookup = |item| {
        th.call(
            "thread.first_final",
            json!({"thread": "c1", "turn": 1, "item": item}),
        )
    };
    assert_eq!(lookup("A").await.unwrap(), json!({"seq": original.seq}));
    assert_eq!(lookup("missing").await.unwrap(), json!({"seq": null}));
    let max_item = "é".repeat(256);
    assert_eq!(lookup(&max_item).await.unwrap(), json!({"seq": null}));
    for params in [
        json!({"thread": "c1", "turn": 1, "item": "é".repeat(257)}),
        json!({"thread": "c1", "turn": 1, "item": ""}),
        json!({"thread": "c1", "turn": 0, "item": "A"}),
        json!({"thread": "c1", "turn": u64::MAX, "item": "A"}),
        json!({"thread": "", "turn": 1, "item": "A"}),
    ] {
        let e = th.call("thread.first_final", params).await.unwrap_err();
        assert_eq!(
            e.downcast_ref::<RpcError>().unwrap().code,
            codes::BAD_REQUEST
        );
    }

    let archive = twr_hub::archive::open(&twr_hub::archive::path_of(&th.db)).unwrap();
    archive
        .execute("ATTACH DATABASE ?1 AS hot", [th.db.to_str().unwrap()])
        .unwrap();
    archive
        .execute_batch("INSERT INTO blobs SELECT * FROM hot.blobs; DELETE FROM hot.blobs;")
        .unwrap();
    archive
        .execute(
            "INSERT INTO events SELECT * FROM hot.events WHERE id = ?1",
            [&original.id],
        )
        .unwrap();
    archive
        .execute("DELETE FROM hot.events WHERE id = ?1", [&original.id])
        .unwrap();
    drop(archive);
    assert_eq!(lookup("A").await.unwrap(), json!({"seq": original.seq}));
    th.stop().await;
}

#[tokio::test]
async fn completed_follow_windows_only_canonical_readable_answers() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);

    let start = say(h, "c1", 1, "Before the answers.", Some("commentary"));
    let first = codex(h, "c1", 1, "Original.", "final_answer", "A", true);
    let long = format!("{}{}", " ".repeat(600), "Original answer. ".repeat(300));
    let capped = codex(h, "c1", 1, &long, "final_answer", "B", true);
    assert!(matches!(&capped.body, EventBody::AgentText(t) if t.text.trim().is_empty()));
    for _ in 0..1280 {
        say(h, "c1", 1, "Commentary.", Some("commentary"));
    }
    for _ in 0..80 {
        codex(h, "c1", 1, "Duplicate A.", "final_answer", "A", true);
    }
    codex(h, "c1", 1, "Duplicate B.", "final_answer", "B", true);
    codex(h, "c1", 1, "Fresh.", "final_answer", "C", true);
    end(h, "c1", 1);

    // The originals precede a full window of commentary and later copies. Archive B.
    let archive = twr_hub::archive::open(&twr_hub::archive::path_of(&th.db)).unwrap();
    archive
        .execute("ATTACH DATABASE ?1 AS hot", [th.db.to_str().unwrap()])
        .unwrap();
    archive
        .execute(
            "INSERT INTO events SELECT * FROM hot.events WHERE id = ?1",
            [&capped.id],
        )
        .unwrap();
    archive
        .execute("DELETE FROM hot.events WHERE id = ?1", [&capped.id])
        .unwrap();
    drop(archive);

    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    let included = th
        .call(
            "speech.request",
            json!({"thread": "c1", "follow": true, "turn": 1, "after": start.seq}),
        )
        .await
        .unwrap();
    assert_eq!(included["count"], 3);
    replaced(&mut link, 3).await;
    for expected in [first.seq, capped.seq] {
        assert!(matches!(next_follow(&mut link).await,
            SpeechItem::Msg { seq, .. } if seq == expected));
    }
    assert_eq!(msg(&next_follow(&mut link).await).2, "Fresh.");

    let response = th
        .call(
            "speech.request",
            json!({"thread": "c1", "follow": true, "turn": 1, "after": capped.seq}),
        )
        .await
        .unwrap();
    assert_eq!(response["count"], 1);
    replaced(&mut link, 1).await;
    assert_eq!(msg(&next_follow(&mut link).await).2, "Fresh.");
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn completed_follow_after_skips_duplicates_beyond_the_item_cache() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);
    let ids: Vec<_> = (0..FOLLOW_BUFFER_MESSAGES + 2)
        .map(|i| format!("item-{i}"))
        .collect();
    for id in &ids {
        codex(h, "c1", 1, "Already heard.", "final_answer", id, true);
    }
    let cutoff = head(h, "c1");
    let fresh = codex(h, "c1", 1, "Fresh.", "final_answer", "fresh", true);
    // The newest copies fill the cache before the scan reaches this item's copies.
    for _ in 0..160 {
        codex(h, "c1", 1, "Duplicate.", "final_answer", &ids[0], true);
    }
    for id in &ids[1..] {
        codex(h, "c1", 1, "Duplicate.", "final_answer", id, true);
    }
    end(h, "c1", 1);

    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    let response = th
        .call(
            "speech.request",
            json!({"thread": "c1", "follow": true, "after": cutoff}),
        )
        .await
        .unwrap();
    assert_eq!(response["count"], 1);
    replaced(&mut link, 1).await;
    assert!(matches!(next_follow(&mut link).await,
        SpeechItem::Msg { seq, truncated: false, .. } if seq == fresh.seq));
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn completed_follow_marks_a_codex_final_cut_short_by_the_adapter() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);
    let stored = on(
        h,
        "c1",
        1,
        EventBody::AgentText(AgentText {
            text: "A short prefix".into(),
            is_final: true,
            ext: Some(JsonMap::from_iter([(
                "codex".into(),
                json!({"phase": "final_answer", "item": "A", "truncated": true}),
            )])),
            ..Default::default()
        }),
    );
    assert!(blobs_of(&stored).is_empty());
    end(h, "c1", 1);

    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    let response = th
        .call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    assert_eq!(response["count"], 1);
    replaced(&mut link, 1).await;
    let item = next_follow(&mut link).await;
    assert!(
        matches!(&item,
        SpeechItem::Msg { seq, text, truncated: true, .. }
            if *seq == stored.seq && text == "A short prefix"),
        "{item:?}"
    );
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn running_follow_marks_a_held_codex_final_cut_short_by_the_adapter() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    th.call(
        "speech.request",
        json!({"thread": "c1", "turn": 1, "follow": true}),
    )
    .await
    .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);
    // With no phase on the final, the follower holds it until the turn completes.
    let stored = on(
        h,
        "c1",
        1,
        EventBody::AgentText(AgentText {
            text: "A short prefix".into(),
            is_final: true,
            ext: Some(JsonMap::from_iter([(
                "codex".into(),
                json!({"item": "A", "truncated": true}),
            )])),
            ..Default::default()
        }),
    );
    end(h, "c1", 1);
    let item = next_follow(&mut link).await;
    assert_eq!(part(&item), (0, "A short prefix", true, true, false));
    assert!(matches!(item, SpeechItem::Part { seq, .. } if seq == stored.seq));
    assert_eq!(follow_ended(&mut link).await, batch);
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn running_follow_hydrates_blank_capped_finals_in_log_deduplication() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);

    // IDs too large for the in-memory cache use the prior-final lookup.
    let item = "A".repeat(257);
    let long = format!("{}{}", " ".repeat(600), "Original answer. ".repeat(300));
    let stored = codex(h, "c1", 1, &long, "final_answer", &item, true);
    assert!(matches!(&stored.body, EventBody::AgentText(t) if t.text.trim().is_empty()));
    part_said(&mut link, 0, &long).await;
    codex(h, "c1", 1, "Duplicate.", "final_answer", &item, true);

    let other = "B".repeat(257);
    codex(h, "c1", 1, &" ".repeat(5000), "final_answer", &other, true);
    codex(h, "c1", 1, "Fresh.", "final_answer", &other, true);
    part_said(&mut link, 1, "Fresh.").await;
    end(h, "c1", 1);
    assert_eq!(follow_ended(&mut link).await, batch);
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn completed_follows_deduplicate_tagged_finals_but_keep_itemless_finals() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let first = codex(h, "c1", 1, "Tagged.", "final_answer", "A", true);
    codex(h, "c1", 1, "Duplicate.", "final_answer", "A", true);
    let a = say(h, "c1", 1, "Itemless.", Some("final_answer"));
    let b = say(h, "c1", 1, "Itemless.", Some("final_answer"));
    end(h, "c1", 1);
    let response = th
        .call(
            "speech.request",
            json!({
                "thread": "c1", "follow": true, "turn": 1
            }),
        )
        .await
        .unwrap();
    assert_eq!(response["count"], 3);
    replaced(&mut link, 3).await;
    for (seq, text) in [
        (first.seq, "Tagged."),
        (a.seq, "Itemless."),
        (b.seq, "Itemless."),
    ] {
        let item = next_follow(&mut link).await;
        assert_eq!((msg(&item).1, msg(&item).2), (seq, text));
    }
    drop(link);
    th.stop().await;
}

/// A turn that is never read aloud is refused as a message of it is; one that turns out to be
/// one (a compaction followed before it started) reads nothing; one taken back drops what was
/// not said.
#[tokio::test]
async fn turns_not_read_aloud_are_never_followed() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    // A message to ask for the old way: what comes after a follow would have sent.
    turn(h, "c1", 1, TurnFrom::User, None);
    let readable = codex(h, "c1", 1, "Readable.", "final_answer", "m1", true);
    end(h, "c1", 1);
    turn(
        h,
        "c1",
        2,
        TurnFrom::Orchestrator,
        Some(json!({"compact": true})),
    );
    let e = th
        .call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("is not read aloud"), "{e:#}");
    end(h, "c1", 2);
    // Turn 3, followed before it starts: a handoff.
    let r = th
        .call(
            "speech.request",
            json!({"thread": "c1", "turn": 3, "follow": true}),
        )
        .await
        .unwrap();
    assert_eq!(r["following"], true);
    turn(
        h,
        "c1",
        3,
        TurnFrom::Orchestrator,
        Some(json!({"handoff": "o0"})),
    );
    codex(h, "c1", 3, "SILENT summary. ", "final_answer", "m3", false);
    codex(
        h,
        "c1",
        3,
        "SILENT summary. Done.",
        "final_answer",
        "m3",
        true,
    );
    end(h, "c1", 3);
    // Its follow began with the request, and ends without a word.
    assert!(matches!(
        next_follow(&mut link).await,
        SpeechItem::Follow { turn: 3, .. }
    ));
    follow_ended(&mut link).await;
    nothing_more_followed(&th, &mut link, readable.seq).await;
    // Turn 4, taken back while it streams.
    turn(h, "c1", 4, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    codex(h, "c1", 4, "First. ", "final_answer", "m4", false);
    assert!(matches!(
        next_follow(&mut link).await,
        SpeechItem::Follow { turn: 4, .. }
    ));
    assert_eq!(
        part(&next_follow(&mut link).await),
        (0, "First. ", false, false, false)
    );
    on(
        h,
        "c1",
        4,
        EventBody::TurnWithdrawn(TurnWithdrawn {
            msg_ref: 7,
            turn: 4,
            ..Default::default()
        }),
    );
    assert_eq!(
        part(&next_follow(&mut link).await),
        (0, "", true, false, true)
    );
    follow_ended(&mut link).await;
    codex(
        h,
        "c1",
        4,
        "First. SILENT after.",
        "final_answer",
        "m4",
        true,
    );
    end(h, "c1", 4);
    nothing_more_followed(&th, &mut link, readable.seq).await;
    drop(link);
    th.stop().await;
}

/// An answer whose code block never closes has no place to cut: at most `TEXT_MAX` bytes of
/// it are kept, and once that is reached the rest of them is sent as its last part,
/// `truncated`, as a final text that long is; nothing more of it after.
#[tokio::test]
async fn a_followed_answer_ends_truncated_at_text_max() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    codex(h, "c1", 1, "Here it is. ", "final_answer", "m1", false);
    codex(h, "c1", 1, "\n\n```rust\n", "final_answer", "m1", false);
    assert!(matches!(
        next_follow(&mut link).await,
        SpeechItem::Follow { .. }
    ));
    assert_eq!(
        part(&next_follow(&mut link).await),
        (0, "Here it is. ", false, false, false)
    );
    let line = format!("let x = 1; // {}. Two.\n", "a".repeat(1000));
    let mut full = "Here it is. \n\n```rust\n".to_string();
    while full.len() <= twr_core::speech::TEXT_MAX + 4096 {
        codex(h, "c1", 1, &line, "final_answer", "m1", false);
        full.push_str(&line);
    }
    let p = next_follow(&mut link).await;
    let (n, text, ended, truncated, _) = part(&p);
    assert_eq!((n, ended, truncated), (0, true, true));
    assert!(text.starts_with("```rust\n"), "{}", &text[..40]);
    assert_eq!(
        "Here it is. ".len() + "\n\n".len() + text.len(),
        twr_core::speech::TEXT_MAX
    );
    // The eventual final of the capped stream is still suppressed after many
    // other items finish, including after the completed-ID cache fills.
    for n in 1..=514 {
        codex(
            h,
            "c1",
            1,
            "Complete.",
            "final_answer",
            &n.to_string(),
            true,
        );
        assert_eq!(
            part(&next_follow(&mut link).await),
            (n, "Complete.", true, false, false)
        );
    }
    // The event-log fallback skips blank finals that had nothing to read.
    codex(
        h,
        "c1",
        1,
        " \u{2003}",
        "final_answer",
        "first-readable",
        true,
    );
    codex(
        h,
        "c1",
        1,
        "Readable.",
        "final_answer",
        "first-readable",
        true,
    );
    part_said(&mut link, 515, "Readable.").await;
    codex(
        h,
        "c1",
        1,
        "Silent duplicate.",
        "final_answer",
        "first-readable",
        true,
    );

    // A blank final that closed spoken text still suppresses subsequent copies.
    codex(
        h,
        "c1",
        1,
        "Already spoken. ",
        "final_answer",
        "blank-end",
        false,
    );
    assert_eq!(
        part(&next_follow(&mut link).await),
        (516, "Already spoken. ", false, false, false)
    );
    codex(h, "c1", 1, "", "final_answer", "blank-end", true);
    part_said(&mut link, 516, "").await;
    codex(h, "c1", 1, "", "final_answer", "blank-end", true);
    codex(
        h,
        "c1",
        1,
        "Already spoken.",
        "final_answer",
        "blank-end",
        true,
    );
    codex(
        h,
        "c1",
        1,
        "Silent duplicate.",
        "final_answer",
        "blank-end",
        true,
    );

    codex(h, "c1", 1, "Complete. ", "final_answer", "514", false);
    codex(h, "c1", 1, "Complete.", "final_answer", "514", true);
    full.push_str("```\n\nDone.");
    codex(h, "c1", 1, "```\n\nDone. ", "final_answer", "m1", false);
    let fin = codex(h, "c1", 1, &full, "final_answer", "m1", true);
    end(h, "c1", 1);
    follow_ended(&mut link).await;
    nothing_more_followed(&th, &mut link, fin.seq).await;
    drop(link);
    th.stop().await;
}

/// `stop` mid-stream ends the follow on that speaker: nothing more of the turn is sent; a
/// final that changed from what was read sends nothing more of it, said to be cut short.
#[tokio::test]
async fn stop_ends_a_follow_and_a_changed_final_is_cut_short() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    codex(h, "c1", 1, "One. ", "final_answer", "m1", false);
    next_follow(&mut link).await;
    assert_eq!(part(&next_follow(&mut link).await).1, "One. ");
    th.call("speech.control", json!({"op": "stop"}))
        .await
        .unwrap();
    assert!(matches!(
        next_follow(&mut link).await,
        SpeechItem::Ctl {
            op: CtlOp::Stop,
            ..
        }
    ));
    codex(h, "c1", 1, "SILENT two. ", "final_answer", "m1", false);
    let fin = codex(h, "c1", 1, "One. SILENT two.", "final_answer", "m1", true);
    end(h, "c1", 1);
    nothing_more_followed(&th, &mut link, fin.seq).await;

    turn(h, "c1", 2, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    codex(h, "c1", 2, "Uno. ", "final_answer", "m2", false);
    next_follow(&mut link).await;
    assert_eq!(part(&next_follow(&mut link).await).1, "Uno. ");
    codex(
        h,
        "c1",
        2,
        "Something else entirely.",
        "final_answer",
        "m2",
        true,
    );
    assert_eq!(
        part(&next_follow(&mut link).await),
        (0, "", true, true, false)
    );
    end(h, "c1", 2);
    drop(link);
    th.stop().await;
}

/// `speech.status` names the workspace its hub serves, by the id a speaker's `attached` line
/// gives (`twr speak --control stdio`), so a program knows which line to wait for.
#[tokio::test]
async fn speech_status_names_the_hubs_workspace() {
    let th = start_in(Some("ws-3f9a")).await;
    let v = th.call("speech.status", Value::Null).await.unwrap();
    assert_eq!(v["workspace"], "ws-3f9a", "{v}");
    assert_eq!(v["speakers"], json!([]));
    let s: SpeechStatus = serde_json::from_value(v).unwrap();
    assert_eq!(s.workspace, "ws-3f9a");
    th.stop().await;
    let th = start().await;
    let v = th.call("speech.status", Value::Null).await.unwrap();
    assert_eq!(v["workspace"], "default", "{v}");
    // An older hub's answer, without it.
    let old: SpeechStatus = serde_json::from_value(json!({"speakers": []})).unwrap();
    assert_eq!(old.workspace, "");
    th.stop().await;
}

/// The next follow item is a part saying `text` (its end), of message `n`.
async fn part_said(link: &mut SpeechLink, n: u32, text: &str) {
    let p = next_follow(link).await;
    assert_eq!(part(&p), (n, text, true, false, false), "{p:?}");
}

/// The next follow item is `replace` of a batch of `count`.
async fn replaced(link: &mut SpeechLink, count: u64) {
    match next_follow(link).await {
        SpeechItem::Ctl {
            op: CtlOp::Replace,
            value: Some(v),
        } => assert_eq!(v["count"], count, "{v}"),
        item => panic!("expected a replace, got {item:?}"),
    }
}

/// Another runtime's turn cut off after a text written before a tool (interrupted, failed,
/// its thread stopped) has no reply: the follow reads nothing of it, nor does one asked for
/// once it ended. A turn that completed still reads its last text.
#[tokio::test]
async fn a_text_before_a_tool_of_a_turn_cut_off_is_never_its_reply() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    let follow = |turn: u64| {
        th.call(
            "speech.request",
            json!({"thread": "c1", "turn": turn, "follow": true}),
        )
    };
    // Interrupted (a message sent now): its `turn.interrupted`, then its end.
    turn(h, "c1", 1, TurnFrom::User, None);
    follow(1).await.unwrap();
    assert!(matches!(
        next_follow(&mut link).await,
        SpeechItem::Follow { turn: 1, .. }
    ));
    say(h, "c1", 1, "SILENT I will run the tests.", None);
    on(
        h,
        "c1",
        1,
        EventBody::TurnInterrupted(TurnInterrupted {
            msg_ref: 1,
            turn: 1,
            ..Default::default()
        }),
    );
    on(
        h,
        "c1",
        1,
        EventBody::TurnEnded(TurnEnded {
            result: TurnResult::Interrupted,
            ..Default::default()
        }),
    );
    follow_ended(&mut link).await;
    // Asked for once it ended: read as stored, nothing.
    let r = follow(1).await.unwrap();
    assert_eq!(
        (r["count"].clone(), r["following"].clone()),
        (json!(0), json!(false))
    );
    replaced(&mut link, 0).await;
    // Failed.
    turn(h, "c1", 2, TurnFrom::User, None);
    follow(2).await.unwrap();
    next_follow(&mut link).await;
    say(h, "c1", 2, "SILENT Let me check the logs.", None);
    on(
        h,
        "c1",
        2,
        EventBody::TurnEnded(TurnEnded {
            result: TurnResult::Error,
            ..Default::default()
        }),
    );
    follow_ended(&mut link).await;
    assert_eq!(follow(2).await.unwrap()["count"], 0);
    replaced(&mut link, 0).await;
    // Its thread stopped while it ran.
    turn(h, "c1", 3, TurnFrom::User, None);
    follow(3).await.unwrap();
    next_follow(&mut link).await;
    say(h, "c1", 3, "SILENT Looking.", None);
    h.append(
        "c1",
        None,
        Source::Hub,
        EventBody::ThreadStopped(Default::default()),
        None,
    )
    .unwrap();
    follow_ended(&mut link).await;
    // Completed: its last text is its reply, as followed and as stored.
    turn(h, "c1", 4, TurnFrom::User, None);
    follow(4).await.unwrap();
    next_follow(&mut link).await;
    say(h, "c1", 4, "Checking.", None);
    say(h, "c1", 4, "All green.", None);
    end(h, "c1", 4);
    part_said(&mut link, 0, "All green.").await;
    follow_ended(&mut link).await;
    assert_eq!(follow(4).await.unwrap()["count"], 1);
    replaced(&mut link, 1).await;
    assert_eq!(msg(&next_follow(&mut link).await).2, "All green.");
    drop(link);
    th.stop().await;
}

/// Once a text of the turn said what it is (Codex's phase), a text of no phase is never read
/// as its reply: not after its final answer was read, nor beside its commentary alone.
#[tokio::test]
async fn an_unphased_text_is_never_read_beside_a_phased_answer() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    next_follow(&mut link).await;
    codex(h, "c1", 1, "The answer.", "final_answer", "m1", true);
    part_said(&mut link, 0, "The answer.").await;
    say(h, "c1", 1, "SILENT an unphased text after it.", None);
    end(h, "c1", 1);
    follow_ended(&mut link).await;

    turn(h, "c1", 2, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    next_follow(&mut link).await;
    codex(h, "c1", 2, "SILENT checking.", "commentary", "m2", true);
    say(h, "c1", 2, "SILENT no phase.", None);
    end(h, "c1", 2);
    follow_ended(&mut link).await;
    let r = th
        .call(
            "speech.request",
            json!({"thread": "c1", "turn": 2, "follow": true}),
        )
        .await
        .unwrap();
    assert_eq!(r["count"], 0, "as stored, the same");
    replaced(&mut link, 0).await;
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn a_delta_or_empty_final_keeps_a_turn_phased() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    for (n, delta, final_phase) in [
        (1, true, None),
        (2, false, Some("final_answer")),
        (3, true, Some("commentary")),
        (4, false, Some("future_phase")),
    ] {
        turn(h, "c1", n, TurnFrom::User, None);
        th.call("speech.request", json!({"thread": "c1", "follow": true}))
            .await
            .unwrap();
        next_follow(&mut link).await;
        let delta =
            delta.then(|| codex(h, "c1", n, "SILENT checking.", "commentary", "item", false));
        let empty = final_phase.map(|p| codex(h, "c1", n, "", p, "item", true));
        say(h, "c1", n, "SILENT unphased text.", None);
        end(h, "c1", n);
        follow_ended(&mut link).await;

        let r = th
            .call(
                "speech.request",
                json!({"thread": "c1", "turn": n, "follow": true}),
            )
            .await
            .unwrap();
        assert_eq!(r["count"], 0, "stored turn {n}");
        replaced(&mut link, 0).await;
        if let Some(empty) = empty {
            let transcript = th
                .call("thread.transcript", json!({"thread": "c1"}))
                .await
                .unwrap();
            let events = transcript["events"].as_array().unwrap();
            let ev = events.iter().find(|ev| ev["seq"] == empty.seq).unwrap();
            assert_eq!(ev["data"]["text"], "");
            assert_eq!(ev["data"]["ext"]["codex"]["phase"], final_phase.unwrap());
            if let Some(delta) = delta {
                assert!(events.iter().all(|ev| ev["seq"] != delta.seq));
                assert!(th
                    .call("speech.request", json!({"thread": "c1", "seq": delta.seq}))
                    .await
                    .is_err());
            }
            assert!(th
                .call("speech.request", json!({"thread": "c1", "seq": empty.seq}))
                .await
                .is_err());
        }
    }
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn transcript_phases_are_scoped_to_the_page_and_include_archived_deltas() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);
    let delta = codex(h, "c1", 1, "Checking.", "commentary", "m1", false);
    let unphased = say(h, "c1", 1, "No phase here.", None);
    end(h, "c1", 1);
    turn(h, "c1", 2, TurnFrom::User, None);
    codex(h, "c1", 2, "", "future_phase", "m2", true);
    end(h, "c1", 2);
    turn(h, "c1", 3, TurnFrom::User, None);
    on(
        h,
        "c1",
        3,
        EventBody::AgentText(AgentText {
            text: "An unphased turn.".into(),
            is_final: true,
            ext: Some(JsonMap::from_iter([(
                "codex".to_string(),
                json!({"phase": null}),
            )])),
            ..Default::default()
        }),
    );
    end(h, "c1", 3);

    let archive = twr_hub::archive::open(&twr_hub::archive::path_of(&th.db)).unwrap();
    archive
        .execute("ATTACH DATABASE ?1 AS hot", [th.db.to_str().unwrap()])
        .unwrap();
    archive
        .execute(
            "INSERT INTO events SELECT * FROM hot.events WHERE id = ?1",
            [&delta.id],
        )
        .unwrap();
    archive
        .execute("DELETE FROM hot.events WHERE id = ?1", [&delta.id])
        .unwrap();
    drop(archive);

    let read = |params| th.call("thread.transcript", params);
    let page = read(json!({"thread": "c1", "since_seq": delta.seq}))
        .await
        .unwrap();
    assert_eq!(page["phased_turns"], json!([1, 2]));
    assert!(page["events"]
        .as_array()
        .unwrap()
        .iter()
        .all(|ev| ev["seq"] != delta.seq));

    let first = read(json!({"thread": "c1", "since_seq": unphased.seq, "limit": 1}))
        .await
        .unwrap();
    assert_eq!(first["phased_turns"], json!([1]));
    assert_eq!(first["more"], true);

    let cursor = head(h, "c1");
    let empty = read(json!({"thread": "c1", "turn": 1, "since_seq": cursor}))
        .await
        .unwrap();
    assert_eq!(empty["events"], json!([]));
    assert_eq!(empty["phased_turns"], json!([1]));

    let latest = read(json!({"thread": "c1"})).await.unwrap();
    assert_eq!(latest["turn"], 3);
    assert_eq!(latest["phased_turns"], json!([]));
    th.stop().await;
}

#[tokio::test]
async fn a_live_transcript_turn_gains_phase_evidence_on_a_later_page() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);
    let cursor = say(h, "c1", 1, "No phase here.", None).seq;
    let read = || {
        th.call(
            "thread.transcript",
            json!({
                "thread": "c1", "turn": 1, "since_seq": cursor
            }),
        )
    };
    assert_eq!(read().await.unwrap()["phased_turns"], json!([]));
    codex(h, "c1", 1, "Checking.", "commentary", "m1", false);
    let page = read().await.unwrap();
    assert_eq!(page["events"], json!([]));
    assert_eq!(page["phased_turns"], json!([1]));
    th.stop().await;
}

#[tokio::test]
async fn a_blank_final_closes_only_its_matching_streamed_answer() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    next_follow(&mut link).await;
    codex(h, "c1", 1, "", "final_answer", "never-streamed", true);
    codex(h, "c1", 1, "One. ", "final_answer", "m1", false);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (0, "One. ", false, false, false)
    );
    codex(
        h,
        "c1",
        1,
        " \t\n\u{2003}",
        "final_answer",
        "another-item",
        true,
    );
    codex(h, "c1", 1, "", "final_answer", "m1", true);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (0, "", true, false, false)
    );
    // A final after a gap, with the translated delta text, sends the unsaid tail.
    codex(h, "c1", 1, "Two. ", "final_answer", "m2", false);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (1, "Two. ", false, false, false)
    );
    on(
        h,
        "c1",
        1,
        EventBody::AgentText(AgentText {
            is_final: true,
            ext: Some(JsonMap::from_iter([(
                "codex".into(),
                json!({"phase": "final_answer"}),
            )])),
            ..Default::default()
        }),
    );
    codex(h, "c1", 1, "Two. The tail", "final_answer", "m2", true);
    part_said(&mut link, 1, "The tail").await;
    codex(h, "c1", 1, "  ", "final_answer", "blank-draft", false);
    codex(h, "c1", 1, "", "final_answer", "blank-draft", true);
    for (n, id) in ["never-streamed", "another-item", "blank-draft"]
        .into_iter()
        .enumerate()
    {
        codex(
            h,
            "c1",
            1,
            "First readable final.",
            "final_answer",
            id,
            true,
        );
        part_said(&mut link, 2 + n as u32, "First readable final.").await;
        codex(h, "c1", 1, "Silent duplicate.", "final_answer", id, true);
    }
    end(h, "c1", 1);
    follow_ended(&mut link).await;
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn blank_capped_previews_are_hydrated_before_reading_an_unphased_answer() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let follow = || th.call("speech.request", json!({"thread": "c1", "follow": true}));
    follow().await.unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);
    say(h, "c1", 1, "Prior final.", None);
    let long = format!("{}{}", " ".repeat(600), "Readable final. ".repeat(300));
    let final_ = say(h, "c1", 1, &long, None);
    let blank = say(h, "c1", 1, &" ".repeat(5000), None);
    for ev in [&final_, &blank] {
        assert!(matches!(&ev.body, EventBody::AgentText(t) if t.text.trim().is_empty()));
        assert!(!blobs_of(ev).is_empty());
    }
    end(h, "c1", 1);

    part_said(&mut link, 0, &long).await;
    assert_eq!(follow_ended(&mut link).await, batch);
    assert_eq!(follow().await.unwrap()["count"], 1);
    replaced(&mut link, 1).await;
    assert_eq!(msg(&next_follow(&mut link).await).2, long);
    for request in [
        json!({"thread": "c1", "seq": final_.seq}),
        json!({"thread": "c1", "last": 1}),
    ] {
        assert_eq!(
            th.call("speech.request", request).await.unwrap()["count"],
            1
        );
        replaced(&mut link, 1).await;
        assert_eq!(msg(&next_follow(&mut link).await).2, long);
    }
    assert!(th
        .call("speech.request", json!({"thread": "c1", "seq": blank.seq}))
        .await
        .is_err());
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn whitespace_finals_do_not_displace_an_unphased_answer() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let follow = || th.call("speech.request", json!({"thread": "c1", "follow": true}));
    follow().await.unwrap();
    next_follow(&mut link).await;
    say(h, "c1", 1, "The real answer.", None);
    let blank = say(h, "c1", 1, " \t\n\u{2003}", None);
    end(h, "c1", 1);
    part_said(&mut link, 0, "The real answer.").await;
    follow_ended(&mut link).await;
    assert_eq!(follow().await.unwrap()["count"], 1);
    replaced(&mut link, 1).await;
    assert_eq!(msg(&next_follow(&mut link).await).2, "The real answer.");
    assert!(th
        .call("speech.request", json!({"thread": "c1", "seq": blank.seq}))
        .await
        .is_err());
    drop(link);
    th.stop().await;
}

/// The `follow` item reaches the speaker as the request is taken, before the feed's live
/// copy of the turn's reply: the speaker knows the turn is the follow's to read (and drops
/// that copy) whichever comes first after.
#[tokio::test]
async fn a_follow_begins_before_the_live_copy_of_its_reply() {
    let th = start().await;
    let h = &th.hub;
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    // The orchestrator's turn, read live by the feed as well.
    turn(h, ORCH, 1, TurnFrom::User, None);
    th.call("speech.request", json!({"follow": true, "turn": 1}))
        .await
        .unwrap();
    let first = next(&mut link).await;
    assert!(
        matches!(&first, SpeechItem::Follow { thread, turn: 1, .. } if thread == ORCH),
        "{first:?}"
    );
    say(h, ORCH, 1, "It works.", None);
    let live = said(&mut link, "It works.", MsgKind::Message, Origin::Live).await;
    end(h, ORCH, 1);
    let p = next(&mut link).await;
    assert_eq!(part(&p), (0, "It works.", true, false, false));
    let (SpeechItem::Part { seq, .. }, SpeechItem::Msg { seq: live_seq, .. }) = (&p, &live) else {
        unreachable!()
    };
    assert_eq!(seq, live_seq, "the same message");
    assert_eq!(follow_ended(&mut link).await, follow_batch(&first));
    drop(link);
    th.stop().await;
}

/// Waits until `n` follows run.
async fn followers(th: &TestHub, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while th.hub.speech_followers() != n {
        assert!(
            Instant::now() < deadline,
            "{} follows run, not {n}",
            th.hub.speech_followers()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A follow waiting on a quiet turn ends as soon as no speaker is left to it (a stop, another
/// follow, the speaker gone), not when its turn next says something: follow and stop again
/// and again leave nothing running.
#[tokio::test]
async fn a_follow_with_no_speaker_left_ends_at_once() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    let (_, link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let follow = || th.call("speech.request", json!({"thread": "c1", "follow": true}));
    for _ in 0..5 {
        follow().await.unwrap();
        followers(&th, 1).await;
        th.call("speech.control", json!({"op": "stop"}))
            .await
            .unwrap();
        followers(&th, 0).await;
    }
    // Another follow replaces it; the speaker gone ends the last.
    follow().await.unwrap();
    follow().await.unwrap();
    followers(&th, 1).await;
    drop(link);
    followers(&th, 0).await;
    // Still the turn's: nothing of it reaches anyone, and nothing is left running.
    say(h, "c1", 1, "Done.", None);
    end(h, "c1", 1);
    let (_, mut link) = attach(&th, &speaker("dev2")).await.unwrap();
    th.call("speech.control", json!({"op": "pause"}))
        .await
        .unwrap();
    assert!(matches!(
        next(&mut link).await,
        SpeechItem::Ctl {
            op: CtlOp::Pause,
            ..
        }
    ));
    assert_eq!(th.hub.speech_followers(), 0);
    drop(link);
    th.stop().await;
}

/// A tool of turn `n`: its call, and its result unless `call_only`.
fn tool(hub: &Hub, thread: &str, n: u64, call_only: bool) {
    on(
        hub,
        thread,
        n,
        EventBody::AgentToolCall(AgentToolCall {
            call_id: format!("t{n}"),
            tool: "Bash".into(),
            input_summary: "cargo test".into(),
            ..Default::default()
        }),
    );
    if !call_only {
        on(
            hub,
            thread,
            n,
            EventBody::AgentToolResult(AgentToolResult {
                call_id: format!("t{n}"),
                ok: true,
                output_summary: "ok".into(),
                ..Default::default()
            }),
        );
    }
}

/// A text written before a tool ("I'll run the tests") is no reply, even of a turn that
/// completed with nothing after the tool: followed, it is not read; asked for once the turn
/// ended, nothing is. A text after the turn's last tool is its reply.
#[tokio::test]
async fn a_text_before_the_turns_last_tool_is_never_its_reply() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    let follow = |turn: u64| {
        th.call(
            "speech.request",
            json!({"thread": "c1", "turn": turn, "follow": true}),
        )
    };
    // The tool and its result after the text, then the turn completed.
    turn(h, "c1", 1, TurnFrom::User, None);
    follow(1).await.unwrap();
    next_follow(&mut link).await;
    say(h, "c1", 1, "SILENT I'll run the tests.", None);
    tool(h, "c1", 1, false);
    end(h, "c1", 1);
    follow_ended(&mut link).await;
    let r = follow(1).await.unwrap();
    assert_eq!(
        (r["count"].clone(), r["following"].clone()),
        (json!(0), json!(false)),
        "as stored, the same"
    );
    replaced(&mut link, 0).await;
    // A tool call alone after it (no result came).
    turn(h, "c1", 2, TurnFrom::User, None);
    follow(2).await.unwrap();
    next_follow(&mut link).await;
    say(h, "c1", 2, "SILENT Now the build.", None);
    tool(h, "c1", 2, true);
    end(h, "c1", 2);
    follow_ended(&mut link).await;
    assert_eq!(follow(2).await.unwrap()["count"], 0);
    replaced(&mut link, 0).await;
    // A text after the tool: the reply, followed and as stored.
    turn(h, "c1", 3, TurnFrom::User, None);
    follow(3).await.unwrap();
    next_follow(&mut link).await;
    say(h, "c1", 3, "SILENT Running them.", None);
    tool(h, "c1", 3, false);
    say(h, "c1", 3, "All green.", None);
    end(h, "c1", 3);
    part_said(&mut link, 0, "All green.").await;
    follow_ended(&mut link).await;
    assert_eq!(follow(3).await.unwrap()["count"], 1);
    replaced(&mut link, 1).await;
    assert_eq!(msg(&next_follow(&mut link).await).2, "All green.");
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn a_running_whole_turn_follow_reads_the_canonical_unphased_final_at_turn_end() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    turn(h, "c1", 1, TurnFrom::User, None);
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    let follow = || {
        th.call(
            "speech.request",
            json!({"thread": "c1", "turn": 1, "follow": true}),
        )
    };
    let response = follow().await.unwrap();
    assert_eq!(response["following"], true);
    assert_eq!(response["streaming"], false);
    let batch = follow_batch(&next_follow(&mut link).await);

    say(h, "c1", 1, "I'll run the tests.", None);
    tool(h, "c1", 1, false);
    let final_text = "All tests passed.";
    let answer = say(h, "c1", 1, final_text, None);
    end(h, "c1", 1);
    timeout(Duration::from_millis(500), async {
        let item = next_follow(&mut link).await;
        assert_eq!(part(&item), (0, final_text, true, false, false));
        assert!(matches!(item, SpeechItem::Part { seq, .. } if seq == answer.seq));
        assert_eq!(follow_ended(&mut link).await, batch);
    })
    .await
    .expect("the follow ends with its reply as soon as the turn completes");

    let response = follow().await.unwrap();
    assert_eq!(response["following"], false);
    assert_eq!(response["count"], 1);
    replaced(&mut link, 1).await;
    let item = said(&mut link, final_text, MsgKind::Message, Origin::Request).await;
    assert!(matches!(item, SpeechItem::Msg { seq, turn: Some(1), .. } if seq == answer.seq));
    drop(link);
    th.stop().await;
}

/// `speech.control` `op` to speaker `device` alone, in memory: to how many speakers it went.
async fn control_to(hub: &Hub, op: CtlOp, device: &str) -> u32 {
    hub.speech_control(
        &SpeechControlParams {
            op,
            value: None,
            speaker: Some(device.into()),
            attachment: None,
        },
        &Caller::user("tui"),
    )
    .await
    .unwrap()
    .speakers
}

/// A follow of every speaker waits on one whose queue is full; a newer follow of another
/// speaker alone reaches it first. The older one reaching it after never ends the newer: that
/// one's answer is read there whole, and it ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_follow_never_strands_a_newer_one() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    let user = Caller::user("tui");
    let _full = h.speech_attach(speaker("dev1"), &user).unwrap();
    let mut att = h.speech_attach(speaker("dev2"), &user).unwrap();
    for _ in 0..twr_hub::hub::SPEECH_QUEUE {
        assert_eq!(control_to(h, CtlOp::Pause, "dev1").await, 1);
    }
    turn(h, "c1", 1, TurnFrom::User, None);
    let older = {
        let hub = h.clone();
        tokio::spawn(async move {
            let p = SpeechReadParams {
                thread: Some("c1".into()),
                follow: true,
                ..Default::default()
            };
            hub.speech_read(&p, &Caller::user("tui")).await.unwrap()
        })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    let p = SpeechReadParams {
        thread: Some("c1".into()),
        follow: true,
        speaker: Some("dev2".into()),
        ..Default::default()
    };
    assert_eq!(h.speech_read(&p, &user).await.unwrap().speakers, 1);
    let newer = follow_batch(&taken(&mut att).await);
    let r = timeout(WAIT, older).await.unwrap().unwrap();
    assert_eq!(
        r.speakers, 0,
        "neither the full speaker nor the newer follow's"
    );
    say(h, "c1", 1, "Done.", None);
    end(h, "c1", 1);
    let item = taken(&mut att).await;
    assert!(
        matches!(&item, SpeechItem::Part { batch, text, end: true, .. } if *batch == newer && text == "Done."),
        "{item:?}"
    );
    assert_eq!(
        taken(&mut att).await,
        SpeechItem::FollowEnd { batch: newer }
    );
    th.stop().await;
}

/// A follow stopped on the speaker itself (`stopped_follow` in its state) sends it nothing
/// more and ends; `speech.status` does not show it.
#[tokio::test]
async fn a_follow_stopped_on_the_speaker_ends_on_the_hub() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);
    followers(&th, 1).await;
    link.state(&SpeechStateParams {
        stopped_follow: Some(batch),
        ..Default::default()
    })
    .await
    .unwrap();
    followers(&th, 0).await;
    let s = say(h, "c1", 1, "Done.", None);
    end(h, "c1", 1);
    nothing_more_followed(&th, &mut link, s.seq).await;
    assert_eq!(status(&th).await.speakers[0].state.stopped_follow, None);
    drop(link);
    th.stop().await;
}

/// A speaker that had no room for a follow's part in time (it reads slowly) gets nothing more
/// of it but its end, once it has room: it never waits for an end that never comes.
#[tokio::test]
async fn a_speaker_with_no_room_still_gets_the_follows_end() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    let user = Caller::user("tui");
    let mut att = h.speech_attach(speaker("dev1"), &user).unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let p = SpeechReadParams {
        thread: Some("c1".into()),
        follow: true,
        ..Default::default()
    };
    assert_eq!(h.speech_read(&p, &user).await.unwrap().speakers, 1);
    for _ in 1..twr_hub::hub::SPEECH_QUEUE {
        assert_eq!(control_to(h, CtlOp::Pause, "dev1").await, 1);
    }
    say(h, "c1", 1, "Done.", None);
    end(h, "c1", 1);
    // The part waits for room, gives up, and the follow is over.
    followers(&th, 1).await;
    tokio::time::sleep(twr_hub::hub::SPEECH_SEND_WAIT + Duration::from_millis(500)).await;
    followers(&th, 0).await;
    let batch = follow_batch(&taken(&mut att).await);
    for _ in 1..twr_hub::hub::SPEECH_QUEUE {
        assert!(matches!(
            taken(&mut att).await,
            SpeechItem::Ctl {
                op: CtlOp::Pause,
                ..
            }
        ));
    }
    assert_eq!(taken(&mut att).await, SpeechItem::FollowEnd { batch });
    th.stop().await;
}

/// A long completed follow replays a bounded batch and still replaces a running follow.
#[tokio::test]
async fn a_completed_follow_obeys_backlog_limits_and_replaces_a_running_follow() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let user = Caller::user("tui");
    let replies = twr_hub::hub::SPEECH_QUEUE + 76;
    turn(h, "c1", 1, TurnFrom::User, None);
    for i in 1..=replies {
        codex(
            h,
            "c1",
            1,
            &format!("Reply {i}."),
            "final_answer",
            &format!("m{i}"),
            true,
        );
    }
    end(h, "c1", 1);
    turn(h, "c1", 2, TurnFrom::User, None);
    let mut att = h.speech_attach(speaker("dev1"), &user).unwrap();
    let follow = |turn| SpeechReadParams {
        thread: Some("c1".into()),
        follow: true,
        turn: Some(turn),
        ..Default::default()
    };
    assert_eq!(h.speech_read(&follow(2), &user).await.unwrap().speakers, 1);
    let first = follow_batch(&taken(&mut att).await);
    followers(&th, 1).await;
    let r = h.speech_read(&follow(1), &user).await.unwrap();
    let room = 64;
    assert_eq!((r.count as usize, r.speakers), (room, 1));
    followers(&th, 0).await;
    match taken(&mut att).await {
        SpeechItem::Ctl {
            op: CtlOp::Replace,
            value: Some(v),
        } => {
            assert!(v["batch"].as_u64().unwrap() > first);
            assert_eq!(v["count"], json!(room));
        }
        item => panic!("expected the replace, got {item:?}"),
    }
    for i in (replies - room + 1)..=replies {
        let item = taken(&mut att).await;
        assert_eq!(msg(&item).2, format!("Reply {i}."));
        assert!(matches!(item, SpeechItem::Msg { truncated, .. } if truncated == (i == replies)));
    }
    th.stop().await;
}

#[tokio::test]
async fn a_completed_follow_also_limits_utf8_bytes() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    // Individually these fit, but the five messages together exceed 256 KiB.
    let answers: Vec<_> = (1..=5)
        .map(|i| {
            let text = format!("{i}{}", "é".repeat((twr_core::speech::TEXT_MAX - 2) / 2));
            let ev = codex(h, "c1", 1, &text, "final_answer", &format!("m{i}"), true);
            (ev, text)
        })
        .collect();
    end(h, "c1", 1);

    for (request, count) in [
        (json!({"thread": "c1", "turn": 1, "follow": true}), 4),
        (json!({"thread": "c1", "last": 5}), 5),
    ] {
        let response = th.call("speech.request", request).await.unwrap();
        assert_eq!(response["count"], count);
        replaced(&mut link, count).await;
        for (ev, expected) in answers.iter().skip(5 - count as usize) {
            let item = next_follow(&mut link).await;
            assert_eq!(msg(&item).2, expected);
            assert!(matches!(item, SpeechItem::Msg { seq, truncated, .. }
                if seq == ev.seq && truncated == (count == 4 && seq == answers[4].0.seq)));
        }
    }
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn a_nonfinal_follow_part_can_render_as_no_words() {
    use twr_core::speech::{utterances, CodeMode, SpeakOpts};

    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);
    codex(
        h,
        "c1",
        1,
        "```rust\nx();\n```\n",
        "final_answer",
        "A",
        false,
    );
    let item = next_follow(&mut link).await;
    let (n, text, ended, truncated, dropped) = part(&item);
    assert_eq!((n, ended, truncated, dropped), (0, false, false, false));
    assert!(!text.is_empty());
    let opts = SpeakOpts {
        code: CodeMode::Skip,
        ..Default::default()
    };
    assert!(utterances(text, &opts).is_empty());
    codex(h, "c1", 1, text, "final_answer", "A", true);
    part_said(&mut link, 0, "").await;
    end(h, "c1", 1);
    assert_eq!(follow_ended(&mut link).await, batch);
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn a_buffered_prefix_does_not_open_a_speaker_item() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    th.call("speech.request", json!({"thread": "c1", "follow": true}))
        .await
        .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);
    codex(h, "c1", 1, "Unfinished", "final_answer", "A", false);
    codex(h, "c1", 1, "Other answer.", "final_answer", "B", true);
    part_said(&mut link, 0, "Other answer.").await;
    codex(
        h,
        "c1",
        1,
        "Unfinished no longer.",
        "final_answer",
        "A",
        true,
    );
    part_said(&mut link, 1, "Unfinished no longer.").await;
    end(h, "c1", 1);
    assert_eq!(follow_ended(&mut link).await, batch);
    drop(link);
    th.stop().await;
}

#[tokio::test]
async fn running_follow_reads_the_final_after_a_silent_prefix_reaches_the_cap() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    turn(h, "c1", 1, TurnFrom::User, None);
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    th.call(
        "speech.request",
        json!({"thread": "c1", "turn": 1, "follow": true}),
    )
    .await
    .unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);

    let blanks = " ".repeat(1024);
    for _ in 0..=twr_core::speech::TEXT_MAX / blanks.len() {
        codex(h, "c1", 1, &blanks, "final_answer", "A", false);
    }
    codex(h, "c1", 1, "Other answer.", "final_answer", "B", true);
    part_said(&mut link, 0, "Other answer.").await;

    codex(h, "c1", 1, "", "final_answer", "A", true);
    codex(
        h,
        "c1",
        1,
        "Independent itemless answer.",
        "final_answer",
        "",
        true,
    );
    part_said(&mut link, 1, "Independent itemless answer.").await;
    codex(h, "c1", 1, "Later draft. ", "final_answer", "A", false);
    on(
        h,
        "c1",
        1,
        EventBody::AgentText(AgentText {
            text: "The readable final.".into(),
            is_final: true,
            ext: Some(JsonMap::from_iter([("codex".into(), json!({"item": "A"}))])),
            ..Default::default()
        }),
    );
    part_said(&mut link, 2, "The readable final.").await;
    codex(h, "c1", 1, "Duplicate.", "final_answer", "A", true);

    // An itemless stream also waits for its final, even if more deltas arrive.
    for _ in 0..=twr_core::speech::TEXT_MAX / blanks.len() {
        codex(h, "c1", 1, &blanks, "final_answer", "", false);
    }
    codex(h, "c1", 1, "Later draft. ", "final_answer", "", false);
    let full = format!(
        "{}The itemless final.",
        " ".repeat(twr_core::speech::TEXT_MAX + 1)
    );
    codex(h, "c1", 1, &full, "final_answer", "", true);
    part_said(&mut link, 3, "The itemless final.").await;

    end(h, "c1", 1);
    assert_eq!(follow_ended(&mut link).await, batch);
    drop(link);
    th.stop().await;
}

/// Whether `e` says the speaker an attachment named is gone (`not_found`).
fn gone(e: &anyhow::Error) -> bool {
    code(e) == codes::NOT_FOUND && format!("{e:#}").contains("speaker is gone")
}

/// Each registration of a speaker has its own attachment id (in its ack); a request or a
/// control naming it reaches that speaker only. Once it detached, one naming it fails ("speaker
/// is gone") even with another speaker of the same device attached in its place, which hears
/// nothing of it.
#[tokio::test]
async fn a_request_aimed_at_an_attachment_never_reaches_another_speaker_of_its_device() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    exchange(h, "c1", 1, "One.");
    let (ack, mut a) = attach(&th, &speaker("dev1")).await.unwrap();
    let att_a = ack.attachment.clone().expect("an attachment id");
    assert_eq!(att_a.len(), 32, "{att_a}");
    assert!(att_a.chars().all(|c| c.is_ascii_hexdigit()), "{att_a}");
    let r = th
        .call(
            "speech.request",
            json!({"thread": "c1", "last": 1, "attachment": att_a}),
        )
        .await
        .unwrap();
    assert_eq!(r["speakers"], 1, "{r}");
    replaced(&mut a, 1).await;
    assert_eq!(msg(&next(&mut a).await).2, "One.");
    let r = th
        .call(
            "speech.control",
            json!({"op": "pause", "attachment": att_a, "speaker": "dev1"}),
        )
        .await
        .unwrap();
    assert_eq!(r, json!({"speakers": 1}));
    assert!(matches!(
        next(&mut a).await,
        SpeechItem::Ctl {
            op: CtlOp::Pause,
            ..
        }
    ));
    // Named and of another speaker: none.
    let e = th
        .call(
            "speech.control",
            json!({"op": "pause", "attachment": att_a, "speaker": "dev2"}),
        )
        .await
        .unwrap_err();
    assert!(gone(&e), "{e:#}");
    drop(a);
    th.detached("dev1").await;
    let (ack, mut b) = attach(&th, &speaker("dev1")).await.unwrap();
    let att_b = ack.attachment.expect("an attachment id");
    assert_ne!(att_a, att_b, "a new registration, a new id");
    for (method, params) in [
        (
            "speech.request",
            json!({"thread": "c1", "last": 1, "attachment": att_a}),
        ),
        (
            "speech.request",
            json!({"thread": "c1", "follow": true, "attachment": att_a}),
        ),
        ("speech.control", json!({"op": "stop", "attachment": att_a})),
        (
            "speech.control",
            json!({"op": "resume", "attachment": att_a}),
        ),
    ] {
        let e = th.call(method, params.clone()).await.unwrap_err();
        assert!(gone(&e), "{method} {params}: {e:#}");
    }
    // B heard none of it: the first it gets is what is aimed at it.
    let r = th
        .call("speech.control", json!({"op": "skip", "attachment": att_b}))
        .await
        .unwrap();
    assert_eq!(r, json!({"speakers": 1}));
    assert_eq!(
        next(&mut b).await,
        SpeechItem::Ctl {
            op: CtlOp::Skip,
            value: None
        }
    );
    drop(b);
    th.stop().await;
}

/// A request aimed at attachment A that waits for room on A while A detaches, and B of the
/// same device attaches, fails ("speaker is gone"): B plays nothing of it.
#[tokio::test]
async fn a_request_held_up_while_its_speaker_is_replaced_plays_nowhere() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    exchange(h, "c1", 1, "One.");
    let user = Caller::user("tui");
    let a = h.speech_attach(speaker("dev1"), &user).unwrap();
    let att_a = a.ack().attachment.clone().unwrap();
    let control = |op: CtlOp, attachment: &str| SpeechControlParams {
        op,
        value: None,
        speaker: None,
        attachment: Some(attachment.into()),
    };
    // A reads nothing: its queue fills, and the request waits for room.
    for _ in 0..twr_hub::hub::SPEECH_QUEUE {
        let r = h
            .speech_control(&control(CtlOp::Pause, &att_a), &user)
            .await;
        assert_eq!(r.unwrap().speakers, 1);
    }
    let request = {
        let hub = h.clone();
        let p = SpeechReadParams {
            thread: Some("c1".into()),
            last: Some(1),
            attachment: Some(att_a.clone()),
            ..Default::default()
        };
        tokio::spawn(async move { hub.speech_read(&p, &Caller::user("tui")).await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!request.is_finished(), "it waits for room on A");
    drop(a);
    let mut b = h.speech_attach(speaker("dev1"), &user).unwrap();
    let att_b = b.ack().attachment.clone().unwrap();
    let e = timeout(WAIT, request).await.unwrap().unwrap().unwrap_err();
    assert_eq!(e.code, codes::NOT_FOUND);
    assert!(e.message.contains("speaker is gone"), "{}", e.message);
    let r = h.speech_control(&control(CtlOp::Skip, &att_b), &user).await;
    assert_eq!(r.unwrap().speakers, 1);
    assert_eq!(
        taken(&mut b).await,
        SpeechItem::Ctl {
            op: CtlOp::Skip,
            value: None
        },
        "B heard nothing of the request"
    );
    th.stop().await;
}

/// A turn that ended is read as stored by its own turn: a late final text of an older turn
/// after its answer in the log (a runtime's notice in a turn it reopened) hides nothing of it,
/// in `twr.db` or in the archive.
#[tokio::test]
async fn a_late_text_of_an_older_turn_never_hides_a_turns_stored_answer() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    exchange(h, "c1", 1, "One.");
    let two = exchange(h, "c1", 2, "Two.");
    say(h, "c1", 1, "A late notice of turn one.", None);
    let follow = || async {
        th.call(
            "speech.request",
            json!({"thread": "c1", "turn": 2, "follow": true}),
        )
        .await
        .unwrap()
    };
    let r = follow().await;
    assert_eq!(r["count"], 1, "{r}");
    replaced(&mut link, 1).await;
    assert_eq!(msg(&next_follow(&mut link).await).2, "Two.");
    // Turn 2's answer archived, the late text still in `twr.db`.
    let path = twr_hub::archive::path_of(&th.db);
    let archive = twr_hub::archive::open(&path).unwrap();
    archive
        .execute("ATTACH DATABASE ?1 AS hot", [th.db.to_str().unwrap()])
        .unwrap();
    archive
        .execute(
            "INSERT INTO events SELECT * FROM hot.events WHERE id = ?1",
            [&two.id],
        )
        .unwrap();
    archive.execute("DETACH DATABASE hot", []).unwrap();
    drop(archive);
    let hot = rusqlite::Connection::open(&th.db).unwrap();
    hot.busy_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        hot.execute("DELETE FROM events WHERE id = ?1", [&two.id])
            .unwrap(),
        1
    );
    let r = follow().await;
    assert_eq!(r["count"], 1, "{r}");
    replaced(&mut link, 1).await;
    assert_eq!(msg(&next_follow(&mut link).await).2, "Two.");
    drop(link);
    th.stop().await;
}

/// A request-only speaker (`twr speak --request-only`) is sent only what names it: a request
/// or follow aimed at no speaker reaches the others, never it (nor counts it), while one
/// naming its attachment, device or name does. It is attached with live reading off and asks
/// for no announcements, whatever its params say of them.
#[tokio::test]
async fn a_request_only_speaker_hears_only_requests_that_name_it() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "claude");
    exchange(h, "c1", 1, "One.");
    let only = SpeechAttachParams {
        request_only: true,
        read: vec![ReadKind::Replies, ReadKind::Commentary, ReadKind::Attention],
        ..speaker("dilo")
    };
    let (ack, mut r) = attach(&th, &only).await.unwrap();
    let att = ack.attachment.clone().unwrap();
    let (_, mut n) = attach(&th, &speaker("tui")).await.unwrap();
    let s = status(&th).await;
    let dilo = s.speakers.iter().find(|s| s.device == "dilo").unwrap();
    assert!(!dilo.state.live, "live reading off");
    for p in [
        json!({"thread": "c1", "last": 1}),
        json!({"thread": "c1", "follow": true}),
    ] {
        let got = th.call("speech.request", p.clone()).await.unwrap();
        assert_eq!(got["speakers"], 1, "{p}: {got}");
        replaced(&mut n, 1).await;
        next(&mut n).await;
    }
    // Named any way: it hears it.
    for p in [
        json!({"thread": "c1", "last": 1, "attachment": att}),
        json!({"thread": "c1", "last": 1, "speaker": "dilo"}),
        json!({"thread": "c1", "last": 1, "speaker": "dilo speaker"}),
    ] {
        let got = th.call("speech.request", p.clone()).await.unwrap();
        assert_eq!(got["speakers"], 1, "{p}: {got}");
        replaced(&mut r, 1).await;
        assert_eq!(msg(&next(&mut r).await).2, "One.", "{p}");
    }
    // Nothing of the requests aimed at every speaker came before them, and no announcement
    // (one that asks for them hears it).
    let (_, mut ears) = attach(&th, &listener("ears")).await.unwrap();
    worker(h, "w1");
    raise(h, "w1", "w1:p1", AttentionReason::Permission);
    assert_eq!(
        next(&mut ears).await,
        announce("w1", "w1 needs your permission")
    );
    assert!(
        timeout(Duration::from_millis(300), r.next()).await.is_err(),
        "nothing more"
    );
    drop((r, n, ears));
    th.stop().await;
}

/// A request-only speaker has no feed: nothing live, no catch-up after a watermark (even one
/// its params carry), no `missed`, no `orchestrator` on a switch, and its ack names no
/// orchestrator to start a watermark at. So a regular speaker of the same device, back after
/// it, is caught up on every reply it has not heard.
#[tokio::test]
async fn a_request_only_speaker_has_no_feed() {
    let th = start().await;
    let h = &th.hub;
    let (_, mut link) = attach(&th, &speaker("mac")).await.unwrap();
    let heard = exchange(h, ORCH, 1, "heard");
    said(&mut link, "heard", MsgKind::Message, Origin::Live).await;
    drop(link);
    th.detached("mac").await;
    let away = |n: u64| format!("away {n}");
    exchange(h, ORCH, 2, &away(2));
    // The device's request-only speaker, while the regular one is away: with the device's
    // watermarks or without, it gets nothing of what is said.
    for (n, watermarks) in [
        (3, BTreeMap::from([(ORCH.to_string(), heard.seq)])),
        (4, BTreeMap::new()),
    ] {
        let only = SpeechAttachParams {
            request_only: true,
            watermarks,
            ..speaker("mac")
        };
        let (ack, mut r) = attach(&th, &only).await.unwrap();
        assert_eq!((ack.orchestrator.as_deref(), ack.head), (None, 0));
        exchange(h, ORCH, n, &away(n));
        assert!(
            timeout(Duration::from_millis(300), r.next()).await.is_err(),
            "nothing of the feed"
        );
        // What names it still reaches it.
        let got = th
            .call("speech.request", json!({"last": 1, "speaker": "mac"}))
            .await
            .unwrap();
        assert_eq!(got["speakers"], 1, "{got}");
        replaced(&mut r, 1).await;
        assert_eq!(msg(&next(&mut r).await).2, away(n));
        drop(r);
        th.detached("mac").await;
    }
    // The regular speaker back, where it left off: caught up on all it has not heard.
    let p = SpeechAttachParams {
        watermarks: BTreeMap::from([(ORCH.to_string(), heard.seq)]),
        ..speaker("mac")
    };
    let (ack, mut link) = attach(&th, &p).await.unwrap();
    assert_eq!(ack.orchestrator.as_deref(), Some(ORCH));
    said(&mut link, &away(2), MsgKind::Message, Origin::Catchup).await;
    said(&mut link, &away(3), MsgKind::Message, Origin::Catchup).await;
    said(&mut link, &away(4), MsgKind::Message, Origin::Catchup).await;
    drop(link);
    th.detached("mac").await;
    // A switch: no `orchestrator` item, nothing of the new one.
    let only = SpeechAttachParams {
        request_only: true,
        ..speaker("mac")
    };
    let (_, mut r) = attach(&th, &only).await.unwrap();
    orchestrator(h, "o2");
    exchange(h, "o2", 1, "from o2");
    assert!(
        timeout(Duration::from_millis(300), r.next()).await.is_err(),
        "nothing of the new orchestrator"
    );
    drop(r);
    th.stop().await;
}

#[tokio::test]
async fn follow_streams_and_deduplicates_a_256_character_item() {
    let th = start().await;
    let h = &th.hub;
    thread_of(h, "c1", "codex");
    let (_, mut link) = attach(&th, &speaker("dev1")).await.unwrap();
    turn(h, "c1", 1, TurnFrom::User, None);
    let request = json!({"thread": "c1", "turn": 1, "follow": true});
    th.call("speech.request", request.clone()).await.unwrap();
    let batch = follow_batch(&next_follow(&mut link).await);

    let item = "é".repeat(256);
    codex(h, "c1", 1, "First sentence. ", "final_answer", &item, false);
    assert_eq!(
        part(&next_follow(&mut link).await),
        (0, "First sentence. ", false, false, false)
    );
    let original = codex(
        h,
        "c1",
        1,
        "First sentence. Last sentence.",
        "final_answer",
        &item,
        true,
    );
    part_said(&mut link, 0, "Last sentence.").await;
    codex(h, "c1", 1, "Duplicate.", "final_answer", &item, true);
    end(h, "c1", 1);
    assert_eq!(follow_ended(&mut link).await, batch);

    let lookup = th.call(
        "thread.first_final",
        json!({"thread": "c1", "turn": 1, "item": item}),
    );
    assert_eq!(lookup.await.unwrap(), json!({"seq": original.seq}));
    let response = th.call("speech.request", request).await.unwrap();
    assert_eq!(response["count"], 1);
    replaced(&mut link, 1).await;
    assert_eq!(
        msg(&next_follow(&mut link).await).2,
        "First sentence. Last sentence."
    );
    drop(link);
    th.stop().await;
}

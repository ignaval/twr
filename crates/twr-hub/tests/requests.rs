//! Requests (`hub::requests`): what the user asked for, opened with the thread that works on
//! it, tracked to an ending the hub checks. The orchestrator's runtime is a test adapter that
//! hands every session to the test ([`OrchRt`]); workers run the fake adapter in worktrees of a
//! real repository.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::timeout;
use twr_adapters::fake::FakeAdapter;
use twr_core::adapter::{Adapter, AdapterCmd, AdapterEnd, AdapterHandle, AdapterInfo};
use twr_core::adapter::{SpawnConfig, Tier};
use twr_core::config::Config;
use twr_core::event::*;
use twr_core::proto::codes;
use twr_core::testkit::git::{commit_all, init_repo, run};
use twr_hub::hub::{ControlSubscription, RequestClose};
use twr_hub::{Caller, Hub, HubOptions, NewThread};

const WAIT: Duration = Duration::from_secs(15);

/// One orchestrator runtime session handed to the test.
struct OrchRt {
    end: AdapterEnd,
    first: Option<(String, u64)>,
}

impl OrchRt {
    async fn next_turn(&mut self) -> (String, u64) {
        if let Some(f) = self.first.take() {
            return f;
        }
        timeout(WAIT, async {
            loop {
                match self.end.cmds.recv().await {
                    Some(AdapterCmd::Send { text, turn }) => return (text, turn),
                    Some(_) => continue,
                    None => panic!("the hub dropped the orchestrator runtime"),
                }
            }
        })
        .await
        .expect("timed out waiting for an orchestrator turn")
    }

    /// No turn comes within `wait`.
    async fn no_turn(&mut self, wait: Duration) {
        let got = timeout(wait, async {
            loop {
                if let Some(AdapterCmd::Send { text, .. }) = self.end.cmds.recv().await {
                    return text;
                }
            }
        })
        .await;
        if let Ok(text) = got {
            panic!("unexpected orchestrator turn: {text}");
        }
    }

    fn end_turn(&self, turn: u64, reply: &str) {
        self.end.emit(
            EventBody::AgentText(AgentText {
                text: reply.into(),
                is_final: true,
                ..Default::default()
            }),
            Some(turn),
        );
        self.end.emit(
            EventBody::TurnEnded(TurnEnded {
                result: TurnResult::Completed,
                ..Default::default()
            }),
            Some(turn),
        );
    }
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

    fn spawn(&self, cfg: SpawnConfig, prompt: Option<String>) -> anyhow::Result<AdapterHandle> {
        let (h, end) = AdapterHandle::pair();
        end.emit(
            EventBody::ThreadStarted(SessionPayload {
                session_id: Some("s-orch".into()),
                ..Default::default()
            }),
            None,
        );
        let first = prompt.map(|p| (p, cfg.prompt_turn.unwrap_or(1)));
        let _ = self.0.send(OrchRt { end, first });
        Ok(h)
    }
}

struct Env {
    dir: tempfile::TempDir,
    spawns: mpsc::UnboundedReceiver<OrchRt>,
    tx: mpsc::UnboundedSender<OrchRt>,
}

impl Env {
    fn new() -> Env {
        let (tx, spawns) = mpsc::unbounded_channel();
        Env {
            dir: tempfile::tempdir().unwrap(),
            spawns,
            tx,
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn opts(&self) -> HubOptions {
        let mut config = Config {
            default_runtime: "fake".into(),
            ..Default::default()
        };
        config.orchestrator.runtime = Some("claude-code".into());
        config.orchestrator.cwd = Some(self.path().to_path_buf());
        let mut o = HubOptions::new(self.path().join("data").join("twr.db"), config);
        let orch: Arc<dyn Adapter> = Arc::new(OrchAdapter(self.tx.clone()));
        let fake: Arc<dyn Adapter> = Arc::new(FakeAdapter::new());
        o.adapters = Arc::new(move |name: &str| -> Option<Arc<dyn Adapter>> {
            match name {
                "fake" => Some(Arc::clone(&fake)),
                "claude-code" => Some(Arc::clone(&orch)),
                _ => None,
            }
        });
        o.socket = Some(self.path().join("hub.sock"));
        o.twr_exe = Some(PathBuf::from("/opt/twr/bin/twr"));
        o.claude_policy = twr_adapters::claude_code::guard::PolicySources {
            managed_dir: Some(self.path().join("claude-managed")),
            config_dir: Some(self.path().join("claude-config")),
        };
        o.stop_timeout = Duration::from_secs(5);
        // The hub's own wake of an idle worker (`hub::wake`) is off but where a test says.
        o.wake_after = Some(Duration::ZERO);
        o
    }

    async fn hub(&self) -> Hub {
        Hub::open(self.opts()).await.unwrap()
    }

    async fn reopen(&self) -> Hub {
        timeout(WAIT, async {
            loop {
                match Hub::open(self.opts()).await {
                    Ok(h) => return h,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        })
        .await
        .expect("reopening the hub")
    }

    async fn orch(&mut self) -> OrchRt {
        timeout(WAIT, self.spawns.recv())
            .await
            .expect("timed out waiting for the orchestrator to spawn")
            .unwrap()
    }

    /// The repository the workers' worktrees are made from.
    fn repo(&self) -> PathBuf {
        let repo = self.path().join("shop");
        if !repo.exists() {
            std::fs::create_dir(&repo).unwrap();
            init_repo(&repo);
        }
        repo
    }

    /// Worker `name` with a worktree of its own, working on `request` when given: its id and
    /// its worktree.
    async fn worker(&self, hub: &Hub, name: &str, request: Option<&str>) -> (Value, PathBuf) {
        let v = hub
            .new_thread_by(
                NewThread {
                    project: self.repo().to_string_lossy().into_owned(),
                    runtime: Some("fake".into()),
                    name: Some(name.into()),
                    request: request.map(str::to_string),
                    ..Default::default()
                },
                &Caller::user("test"),
            )
            .await
            .unwrap();
        let dir = PathBuf::from(v["worktree"].as_str().unwrap());
        (v, dir)
    }

    /// Starts the orchestrator with a user turn; returns its runtime and that turn.
    async fn orchestrator(&mut self, hub: &Hub) -> (OrchRt, u64) {
        hub.say_to_orchestrator("add rate limits", None, &tui())
            .unwrap();
        let mut rt = self.orch().await;
        let (_, turn) = rt.next_turn().await;
        (rt, turn)
    }
}

fn tui() -> Caller {
    Caller::user("tui")
}

/// The next event `pred` matches.
async fn until(sub: &mut ControlSubscription, pred: impl Fn(&Event) -> bool) -> Event {
    timeout(WAIT, async {
        loop {
            let (_, ev) = sub.next().await.unwrap().expect("hub stopped");
            if pred(&ev) {
                return (*ev).clone();
            }
        }
    })
    .await
    .expect("timed out waiting for an event")
}

fn report_of(thread: &str, turn: u64) -> impl Fn(&Event) -> bool + '_ {
    move |e: &Event| e.kind() == "report.ready" && e.thread == thread && e.turn == Some(turn)
}

fn done(id: &str) -> RequestClose {
    RequestClose {
        id: id.into(),
        outcome: "done".into(),
        summary: "Rate limits are in.".into(),
        checked: vec!["the test suite passes".into()],
        ..Default::default()
    }
}

async fn close(hub: &Hub, p: RequestClose) -> Result<Value, twr_core::proto::RpcError> {
    hub.close_request(p, &Caller::Orchestrator).await
}

/// The orchestrator thread's conversation updates.
fn updates(hub: &Hub) -> Vec<ConversationUpdate> {
    let orch = hub.orchestrator_thread().unwrap();
    hub.thread_events(&orch, 0, 10_000)
        .unwrap()
        .1
        .into_iter()
        .filter_map(|e| match e.body {
            EventBody::ConversationUpdate(p) => Some(p),
            _ => None,
        })
        .collect()
}

fn one(hub: &Hub) -> Value {
    hub.requests()["requests"][0].clone()
}

/// A request from its opening to its ending: the thread made for it is linked in the same
/// append, its final report wakes the orchestrator with the request's id, `done` is refused
/// while it works, and the ending says what the hub found left over.
#[tokio::test]
async fn a_request_is_tracked_to_an_ending_the_hub_checked() {
    let mut env = Env::new();
    let hub = env.hub().await;
    let mut sub = hub.subscribe_control(0);
    let (mut rt, t1) = env.orchestrator(&hub).await;
    let (api, dir) = env.worker(&hub, "api", Some("Add  rate limits")).await;
    let id = api["id"].as_str().unwrap().to_string();
    assert_eq!(api["request"], "r1");
    let r = one(&hub);
    assert_eq!(
        (&r["id"], &r["title"], &r["state"]),
        (&json!("r1"), &json!("Add rate limits"), &json!("open"))
    );
    assert_eq!(r["threads"][0]["name"], "api");
    let opened = updates(&hub).pop().unwrap();
    assert_eq!(opened.text, "Tracking \"Add rate limits\": api is on it.");
    let twr = &opened.ext.as_ref().unwrap()["twr"];
    assert_eq!(
        (&twr["activity"], &twr["request"]["id"]),
        (&json!(true), &json!("r1"))
    );
    rt.end_turn(t1, "api is adding rate limits.");

    // While it works, the request can't be called done.
    hub.send_by(
        &id,
        "!sleep 1500\n!write limits.rs fn limit() {}\nAdded the limits.",
        &tui(),
    )
    .unwrap();
    until(&mut sub, |e| e.kind() == "turn.started" && e.thread == id).await;
    let e = close(&hub, done("r1")).await.unwrap_err();
    assert_eq!(e.code, codes::CONFLICT);
    assert!(e.message.contains("api is still working"), "{}", e.message);

    // Its report wakes the orchestrator, though nobody set a watch.
    let (notice, t2) = rt.next_turn().await;
    let line = notice
        .lines()
        .find(|l| l.starts_with("- thread=api report"))
        .unwrap();
    assert!(line.contains(" request=r1"), "{line}");
    assert!(line.ends_with(&format!(" thread_id={id}")), "{line}");
    assert!(notice.contains("end it with close_request"), "{notice}");

    // The file it left uncommitted is the hub's to say.
    let r = close(&hub, done("r1")).await.unwrap()["request"].clone();
    assert_eq!(r["state"], "open_points");
    assert_eq!(r["open"], json!(["api: 1 uncommitted file"]));
    assert_eq!(r["facts"][0]["state"], "uncommitted");
    assert_eq!(r["checked"], json!(["the test suite passes"]));
    let ending = updates(&hub).pop().unwrap();
    assert_eq!(
        ending.text,
        "Finished with open points: Add rate limits. Rate limits are in.\n\
         Still open: api: 1 uncommitted file"
    );
    let twr = &ending.ext.as_ref().unwrap()["twr"];
    assert!(twr.get("activity").is_none());
    assert_eq!(twr["outcome"]["kind"], "request");
    assert_eq!(twr["outcome"]["request"]["state"], "open_points");
    // Ended is ended.
    let e = close(&hub, done("r1")).await.unwrap_err();
    assert_eq!(e.code, codes::CONFLICT);
    rt.end_turn(t2, "Done, with one file to commit.");

    // The next one finds the commit, by the name of the branch it isn't on.
    commit_all(&dir, "limits");
    hub.track_request("Commit the limits", Some("api"), &Caller::Orchestrator)
        .unwrap();
    let r = close(&hub, done("r2")).await.unwrap()["request"].clone();
    assert_eq!(r["open"], json!(["api: 1 commit, not on main yet"]), "{r}");
    // Its ended work wakes nobody.
    let n = hub.thread_view(&id).unwrap().last_turn.unwrap().turn;
    hub.send_by(&id, "one more thing", &tui()).unwrap();
    until(&mut sub, report_of(&id, n + 1)).await;
    rt.no_turn(Duration::from_millis(800)).await;
    drop(rt);
    hub.shutdown().await;
}

/// Nothing left over: done. A line the orchestrator gives itself keeps it from that.
#[tokio::test]
async fn done_means_nothing_is_left() {
    let mut env = Env::new();
    let hub = env.hub().await;
    let (rt, t1) = env.orchestrator(&hub).await;
    env.worker(&hub, "api", Some("Explain the limits")).await;
    env.worker(&hub, "web", Some("explain THE limits")).await;
    // The same title: the same request.
    let r = one(&hub);
    assert_eq!(r["threads"].as_array().unwrap().len(), 2);
    let r = close(&hub, done("r1")).await.unwrap()["request"].clone();
    assert_eq!((&r["state"], &r["open"]), (&json!("done"), &json!([])));
    assert_eq!(r["facts"][1]["state"], "no_changes");
    assert_eq!(
        updates(&hub).pop().unwrap().text,
        "Done: Explain the limits. Rate limits are in."
    );

    hub.track_request("Deploy it", None, &Caller::Orchestrator)
        .unwrap();
    let mut p = done("r2");
    p.open = vec!["  the deploy waits for your key ".into(), " ".into()];
    let r = close(&hub, p).await.unwrap()["request"].clone();
    assert_eq!(r["state"], "open_points");
    assert_eq!(r["open"], json!(["the deploy waits for your key"]));
    rt.end_turn(t1, "Explained.");
    hub.shutdown().await;
}

/// What names no request, or can't be one, is refused before any work starts; the user drops
/// one, and it all replays.
#[tokio::test]
async fn refusals_drop_and_replay() {
    let mut env = Env::new();
    let hub = env.hub().await;
    let (mut rt, t1) = env.orchestrator(&hub).await;
    rt.end_turn(t1, "On it.");
    let before = hub.list_threads().len();
    for (request, code) in [
        ("r9", codes::NOT_FOUND),
        ("  ", codes::BAD_REQUEST),
        (&"x".repeat(200), codes::BAD_REQUEST),
    ] {
        let e = hub
            .new_thread_by(
                NewThread {
                    project: env.repo().to_string_lossy().into_owned(),
                    runtime: Some("fake".into()),
                    request: Some(request.into()),
                    ..Default::default()
                },
                &tui(),
            )
            .await
            .unwrap_err();
        assert_eq!(e.code, code, "{request}: {}", e.message);
    }
    assert_eq!(hub.list_threads().len(), before);
    let e = hub
        .track_request("Fix it", Some("orchestrator"), &Caller::Orchestrator)
        .unwrap_err();
    assert_eq!(e.code, codes::BAD_REQUEST);

    let (api, _) = env.worker(&hub, "api", Some("Add rate limits")).await;
    let api = api["id"].as_str().unwrap();
    env.worker(&hub, "web", Some("Fix the login")).await;
    let mut p = done("r1");
    p.summary = " ".into();
    assert_eq!(close(&hub, p).await.unwrap_err().code, codes::BAD_REQUEST);
    let mut p = done("r1");
    p.outcome = "finished".into();
    assert_eq!(close(&hub, p).await.unwrap_err().code, codes::BAD_REQUEST);
    let mut p = done("r1");
    p.changed = vec!["x".into(); 13];
    assert_eq!(close(&hub, p).await.unwrap_err().code, codes::BAD_REQUEST);

    // A worker waiting for the user's answer isn't done; dropping it is up to the user.
    let mut sub = hub.subscribe_control(0);
    hub.send_by(api, "!ask Which limit?|10|100", &tui())
        .unwrap();
    until(&mut sub, |e| e.kind() == "attention.raised").await;
    let e = close(&hub, done("r1")).await.unwrap_err();
    assert!(
        e.message.contains("api waits for the user's answer"),
        "{}",
        e.message
    );
    let r = hub.drop_request("r1", &tui()).unwrap()["request"].clone();
    assert_eq!(r["state"], "dropped");
    assert_eq!(
        updates(&hub).pop().unwrap().text,
        "Dropped: Add rate limits."
    );

    // The orchestrator reads what is open with the user's next message.
    hub.say_to_orchestrator("how is it going?", None, &tui())
        .unwrap();
    let (prompt, t2) = rt.next_turn().await;
    assert!(
        prompt.contains("r2 \\\"Fix the login\\\" (web "),
        "{prompt}"
    );
    assert!(!prompt.contains("r1 \\\""), "{prompt}");
    rt.end_turn(t2, "Fine.");
    let list = hub.requests();
    drop((rt, sub));
    hub.shutdown().await;
    drop(hub);

    let hub = env.reopen().await;
    let again = hub.requests();
    for i in 0..2 {
        for key in ["id", "title", "state", "opened_at", "closed_at"] {
            assert_eq!(again["requests"][i][key], list["requests"][i][key], "{key}");
        }
    }
    hub.shutdown().await;
}

/// A linked thread's land card keeps the request open; the user's answer to it wakes the
/// orchestrator, and the ending says the work is on its base.
#[tokio::test]
async fn landing_finishes_a_request() {
    let mut env = Env::new();
    let hub = env.hub().await;
    let mut sub = hub.subscribe_control(0);
    let (mut rt, t1) = env.orchestrator(&hub).await;
    let (api, dir) = env.worker(&hub, "api", Some("Add rate limits")).await;
    let id = api["id"].as_str().unwrap().to_string();
    rt.end_turn(t1, "On it.");
    std::fs::write(dir.join("limits.rs"), "fn limit() {}\n").unwrap();
    commit_all(&dir, "limits");
    hub.send_by(&id, "wrap up", &tui()).unwrap();
    until(&mut sub, report_of(&id, 1)).await;
    let (_, t2) = rt.next_turn().await;
    rt.end_turn(t2, "Ready to land.");

    let land = |decision: &'static str| {
        let (hub, id) = (hub.clone(), id.clone());
        async move {
            let card = hub
                .land_threads(&[id], &Caller::Orchestrator)
                .await
                .unwrap()["card"]
                .clone();
            let e = close(&hub, done("r1")).await.unwrap_err();
            assert!(
                e.message.contains("api has a land card open"),
                "{}",
                e.message
            );
            let attn = card["attn_id"].as_str().unwrap().to_string();
            hub.respond_land_card(
                &attn,
                Answer::new(decision),
                card["revision"].as_u64(),
                &tui(),
            )
            .await
            .unwrap();
            attn
        }
    };
    // Cancelled: the orchestrator hears of it, and nothing landed.
    let attn = land("Cancel").await;
    let (notice, t3) = rt.next_turn().await;
    let line = format!(
        "- land_card={attn} cancelled landed=[] not_landed=[\"api\"] request=r1 thread_id={id}"
    );
    assert!(notice.contains(&line), "{line}\n{notice}");
    rt.end_turn(t3, "Not landed.");

    let attn = land("Land").await;
    let (notice, t4) = rt.next_turn().await;
    let line = format!(
        "- land_card={attn} landed=[\"api on main\"] not_landed=[] request=r1 thread_id={id}"
    );
    assert!(notice.contains(&line), "{line}\n{notice}");
    assert!(env.repo().join("limits.rs").exists());
    let r = close(&hub, done("r1")).await.unwrap()["request"].clone();
    assert_eq!(
        (&r["state"], &r["open"]),
        (&json!("done"), &json!([])),
        "{r}"
    );
    assert_eq!(r["facts"][0]["state"], "landed");
    let detail = r["facts"][0]["detail"].as_str().unwrap();
    assert!(detail.starts_with("1 commit on main ("), "{detail}");
    rt.end_turn(t4, "Landed.");

    // What landed for one request isn't the next one's doing.
    hub.track_request("Explain the limits", Some("api"), &Caller::Orchestrator)
        .unwrap();
    let r = close(&hub, done("r2")).await.unwrap()["request"].clone();
    assert_eq!(r["facts"][0]["state"], "no_changes", "{r}");

    // Work after the landing isn't landed.
    std::fs::write(dir.join("more.rs"), "fn more() {}\n").unwrap();
    commit_all(&dir, "more");
    hub.track_request("More limits", Some("api"), &Caller::Orchestrator)
        .unwrap();
    let r = close(&hub, done("r3")).await.unwrap()["request"].clone();
    assert_eq!(r["open"], json!(["api: 1 commit, not on main yet"]), "{r}");
    drop(rt);
    hub.shutdown().await;
}

/// Work that waits for its loop's settings isn't finished; giving the loop up wakes the
/// orchestrator, since no report will.
#[tokio::test]
async fn a_loop_not_set_up_keeps_its_request_open() {
    let mut env = Env::new();
    let hub = env.hub().await;
    let (mut rt, t1) = env.orchestrator(&hub).await;
    let (api, dir) = env.worker(&hub, "api", Some("Add rate limits")).await;
    let id = api["id"].as_str().unwrap().to_string();
    rt.end_turn(t1, "On it.");
    std::fs::write(dir.join("limits.rs"), "fn limit() {}\n").unwrap();
    let card = hub
        .loop_request(
            serde_json::from_value(json!({"thread": id, "kind": "review", "setup": true})).unwrap(),
            &tui(),
        )
        .await
        .unwrap();
    let e = close(&hub, done("r1")).await.unwrap_err();
    assert!(
        e.message
            .contains("api waits for the user to choose its loop's settings"),
        "{}",
        e.message
    );
    hub.attention_dismiss(
        card["attn_id"].as_str().unwrap(),
        card["revision"].as_u64(),
        &tui(),
    )
    .unwrap();
    let (notice, t2) = rt.next_turn().await;
    let line = format!("- thread=api loop setup cancelled: nothing runs request=r1 thread_id={id}");
    assert!(notice.contains(&line), "{notice}");
    rt.end_turn(t2, "It isn't reviewed.");
    drop(rt);
    hub.shutdown().await;
}

/// A worktree that can't be read now is an open point, never a clean ending by what it held
/// before.
#[tokio::test]
async fn files_that_cannot_be_read_are_an_open_point() {
    let mut env = Env::new();
    let hub = env.hub().await;
    let (rt, t1) = env.orchestrator(&hub).await;
    let (_, dir) = env.worker(&hub, "api", Some("Explain it")).await;
    rt.end_turn(t1, "On it.");
    std::fs::rename(&dir, dir.with_extension("away")).unwrap();
    let r = close(&hub, done("r1")).await.unwrap()["request"].clone();
    assert_eq!(r["state"], "open_points", "{r}");
    let open = r["open"][0].as_str().unwrap();
    assert!(
        open.starts_with("api: twr couldn't read its files now"),
        "{open}"
    );
    drop(rt);
    hub.shutdown().await;
}

/// The branch decides, wherever the checkout is: work on it is open while the checkout is detached
/// at the base, while the thread is parked, and when the base can't be read any more.
#[tokio::test]
async fn unmerged_work_is_open_wherever_the_checkout_is() {
    let mut env = Env::new();
    let hub = env.hub().await;
    let (rt, t1) = env.orchestrator(&hub).await;
    rt.end_turn(t1, "On it.");
    let (_, dir) = env.worker(&hub, "api", Some("Add rate limits")).await;
    std::fs::write(dir.join("limits.rs"), "fn limit() {}\n").unwrap();
    commit_all(&dir, "limits");
    let ending = |title: &'static str| {
        let hub = hub.clone();
        async move {
            let r = hub
                .track_request(title, Some("api"), &Caller::Orchestrator)
                .unwrap();
            let id = r["request"]["id"].as_str().unwrap().to_string();
            let r = close(&hub, done(&id)).await.unwrap()["request"].clone();
            assert_eq!(r["state"], "open_points", "{r}");
            r["open"].clone()
        }
    };
    run(&dir, &["checkout", "-q", "--detach", "main"]);
    assert_eq!(
        ending("Add rate limits").await,
        json!(["api: 1 commit on twr/api, not on main yet"])
    );
    run(&dir, &["checkout", "-q", "twr/api"]);

    hub.park_thread("api", false, false, &tui()).await.unwrap();
    assert!(!dir.exists());
    assert_eq!(
        ending("Parked").await,
        json!(["api: 1 commit, not on main yet"])
    );
    hub.resume_thread("api", &tui()).await.unwrap();

    run(&env.repo(), &["branch", "-m", "main", "trunk"]);
    assert_eq!(
        ending("Renamed").await,
        json!(["api: twr can't tell whether every commit on twr/api is on its base branch"])
    );
    drop(rt);
    hub.shutdown().await;
}

/// A thread linked while the others are read is read too, before the ending says anything of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_thread_linked_while_a_request_closes_is_checked_too() {
    let mut env = Env::new();
    let hub = env.hub().await;
    let (rt, t1) = env.orchestrator(&hub).await;
    rt.end_turn(t1, "On it.");
    env.worker(&hub, "api", Some("Add rate limits")).await;
    let (_, ui) = env.worker(&hub, "ui", None).await;
    std::fs::write(ui.join("ui.rs"), "fn ui() {}\n").unwrap();
    // The file was never read, so its thread's card does not know of it either.
    let closing = tokio::spawn({
        let hub = hub.clone();
        async move { close(&hub, done("r1")).await }
    });
    // Linked while api's files are read, or refused after the ending: never in it unread.
    tokio::time::sleep(Duration::from_millis(15)).await;
    let linked = hub.track_request("r1", Some("ui"), &Caller::Orchestrator);
    let r = closing.await.unwrap().unwrap()["request"].clone();
    if linked.is_ok() {
        assert_eq!(r["open"], json!(["ui: 1 uncommitted file"]), "{r}");
    } else {
        assert_eq!(r["threads"].as_array().unwrap().len(), 1, "{r}");
    }
    drop(rt);
    hub.shutdown().await;
}

/// No report follows work that was stopped: the orchestrator is told once, unless the worker
/// goes on.
#[tokio::test]
async fn a_worker_stopped_at_work_wakes_the_orchestrator_for_its_request() {
    let mut env = Env::new();
    let hub = env.hub().await;
    let mut sub = hub.subscribe_control(0);
    let (mut rt, t1) = env.orchestrator(&hub).await;
    let (api, _) = env.worker(&hub, "api", Some("Add rate limits")).await;
    let id = api["id"].as_str().unwrap().to_string();
    let (web, _) = env.worker(&hub, "web", None).await;
    let web = web["id"].as_str().unwrap().to_string();
    rt.end_turn(t1, "On it.");
    for t in [&id, &web] {
        hub.send_by(t, "!sleep 60000\nworking", &tui()).unwrap();
        until(&mut sub, |e| e.kind() == "turn.started" && e.thread == **t).await;
    }
    // It has no request: nobody waits for it.
    hub.stop_thread("web", "test").unwrap();
    hub.stop_thread("api", "test").unwrap();
    let (notice, t2) = rt.next_turn().await;
    let line = notice
        .lines()
        .find(|l| l.starts_with("- thread=api stopped"))
        .unwrap_or_else(|| panic!("{notice}"));
    assert!(line.contains(" request=r1"), "{line}");
    assert!(!notice.contains("thread=web"), "{notice}");
    rt.end_turn(t2, "You stopped it; the request is still open.");
    rt.no_turn(Duration::from_millis(600)).await;

    // Stopped, and at work again at once: its report is what counts.
    let n = hub.thread_view("api").unwrap().turns;
    hub.send_by(&id, "!sleep 60000\nworking", &tui()).unwrap();
    until(&mut sub, |e| {
        e.kind() == "turn.started" && e.thread == id && e.turn == Some(n + 1)
    })
    .await;
    hub.stop_thread("api", "test").unwrap();
    until(&mut sub, |e| e.kind() == "thread.stopped" && e.thread == id).await;
    hub.send_by(&id, "Finished it.", &tui()).unwrap();
    let (notice, _) = rt.next_turn().await;
    assert!(notice.contains("- thread=api report"), "{notice}");
    assert!(!notice.contains("- thread=api stopped"), "{notice}");
    drop(rt);
    hub.shutdown().await;
}

/// An update that a worker failed is no activity: it keeps its size once its card is closed. A
/// question's is, once answered.
#[tokio::test]
async fn a_failure_is_no_activity() {
    let mut env = Env::new();
    let hub = env.hub().await;
    let mut sub = hub.subscribe_control(0);
    let (_rt, _) = env.orchestrator(&hub).await;
    let (api, _) = env.worker(&hub, "api", None).await;
    let id = api["id"].as_str().unwrap().to_string();
    for prompt in ["!error boom", "!perm Bash cargo test"] {
        hub.send_by(&id, prompt, &tui()).unwrap();
        until(&mut sub, |e| {
            e.kind() == "attention.raised" && e.thread == id
        })
        .await;
    }
    let marks = |words: &str| {
        let all = updates(&hub);
        let u = all.iter().find(|u| u.text.starts_with(words));
        let u = u.unwrap_or_else(|| panic!("{words}: {all:?}"));
        json!(u.ext)["twr"].clone()
    };
    let failed = marks("api failed: ");
    assert!(failed["attn_id"].is_string(), "{failed}");
    assert_eq!(failed.get("activity"), None, "{failed}");
    assert_eq!(failed.get("routine"), Some(&Value::Null), "{failed}");
    assert_eq!(marks("api needs permission: ")["activity"], true);
    hub.shutdown().await;
}

/// A request that is full takes no other thread, and none is made for it.
#[tokio::test]
async fn a_full_request_starts_no_thread_it_could_not_track() {
    let env = Env::new();
    let hub = env.hub().await;
    let new = |i: usize| NewThread {
        project: env.repo().to_string_lossy().into_owned(),
        runtime: Some("fake".into()),
        name: Some(format!("w{i}")),
        no_worktree: true,
        request: Some("Explain it".into()),
        ..Default::default()
    };
    let max = twr_core::request::THREADS_MAX;
    for i in 0..max {
        hub.new_thread_by(new(i), &tui()).await.unwrap();
    }
    let e = hub.new_thread_by(new(max), &tui()).await.unwrap_err();
    assert_eq!(e.code, codes::CONFLICT, "{}", e.message);
    assert!(e.message.contains("32 threads already"), "{}", e.message);
    assert_eq!(hub.list_threads().len(), max);
    // One it has already is no other.
    hub.track_request("r1", Some("w0"), &tui()).unwrap();
    hub.shutdown().await;
}

//! `thread.land` with real temporary git repositories (`hub::land`): the card says what each
//! branch brings, only the user answers it, Land checks again and lands the threads in order
//! (what it refuses it says, and the others land), the record and its replay, a crash between
//! a merge and its record, a box over the runner protocol, and what is refused.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use twr_adapters::fake::FakeAdapter;
use twr_core::adapter::{Adapter, Answer};
use twr_core::client::Client;
use twr_core::config::{BoxConfig, Config, ProjectConfig};
use twr_core::event::*;
use twr_core::git::GitOps;
use twr_core::land::{LandApply, LandOutcome, LandRequest};
use twr_core::paths::Paths;
use twr_core::proto::{codes, RpcError};
use twr_core::runner::Secret;
use twr_core::testkit::git::{branch_exists, commit_all, init_repo, run};
use twr_hub::listener::RunnerListener;
use twr_hub::{server, Caller, Hub, HubOptions, NewThread};
use twr_runner::local::LocalGit;
use twr_runner::{BoxEnv, LocalBox, LocalBoxOptions, RunnerOptions};

const WAIT: Duration = Duration::from_secs(30);

fn opts(dir: &Path) -> HubOptions {
    let mut config = Config::default();
    config.orchestrator.runtime = Some("claude-code".into());
    config.orchestrator.cwd = Some(dir.to_path_buf());
    let mut o = HubOptions::new(dir.join("data").join("twr.db"), config);
    o.adapters = Arc::new(|name: &str| -> Option<Arc<dyn Adapter>> {
        // (The orchestrator's runtime is scripted too: it echoes.)
        ["fake", "claude-code"]
            .contains(&name)
            .then(|| Arc::new(FakeAdapter::new()) as Arc<dyn Adapter>)
    });
    o.git_tick = Some(Duration::ZERO);
    o.stall_after = Some(Duration::ZERO);
    o.disk_tick = Some(Duration::ZERO);
    o
}

fn user() -> Caller {
    Caller::user("test")
}

struct Repo {
    _dir: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
}

impl Repo {
    fn new() -> Repo {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let repo = init_repo(&root.join("proj"));
        Repo {
            _dir: dir,
            root,
            repo,
        }
    }

    fn worktree(&self, name: &str) -> PathBuf {
        self.root
            .join("data")
            .join("worktrees")
            .join("proj")
            .join(name)
    }

    /// Commits `file` on thread `name`'s branch: the commit.
    fn work(&self, name: &str, file: &str, content: &str) -> String {
        work_in(&self.worktree(name), file, content)
    }

    fn main(&self) -> String {
        run(&self.repo, &["rev-parse", "refs/heads/main"])
    }
}

fn work_in(dir: &Path, file: &str, content: &str) -> String {
    std::fs::write(dir.join(file), content).unwrap();
    commit_all(dir, &format!("Add {file}"));
    run(dir, &["rev-parse", "HEAD"])
}

/// Shuts `hub` down and starts another on the same data.
async fn restart(hub: Hub, dir: &Path) -> Hub {
    hub.shutdown().await;
    drop(hub);
    // (A task of the old one may hold it a moment longer.)
    timeout(WAIT, async {
        loop {
            match Hub::open(opts(dir)).await {
                Ok(h) => return h,
                Err(e) if e.to_string().contains("another hub") => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                Err(e) => panic!("{e:#}"),
            }
        }
    })
    .await
    .expect("the data free again")
}

async fn create(hub: &Hub, project: &Path, name: &str, no_worktree: bool) -> String {
    let t = hub
        .new_thread(
            NewThread {
                project: project.to_string_lossy().into_owned(),
                runtime: Some("fake".into()),
                name: Some(name.into()),
                no_worktree,
                ..Default::default()
            },
            "test",
        )
        .await
        .unwrap();
    t["id"].as_str().unwrap().to_string()
}

async fn ask_as(hub: &Hub, threads: &[&str], caller: &Caller) -> Result<Value, RpcError> {
    let threads: Vec<String> = threads.iter().map(|t| t.to_string()).collect();
    hub.land_threads(&threads, caller).await
}

async fn ask(hub: &Hub, threads: &[&str]) -> Value {
    ask_as(hub, threads, &user()).await.unwrap()
}

/// Why `threads` can't be put on a card.
async fn refused(hub: &Hub, threads: &[&str]) -> String {
    let e = ask_as(hub, threads, &user()).await.unwrap_err();
    assert_eq!(e.code, codes::CONFLICT, "{e:?}");
    e.message
}

async fn answer(hub: &Hub, card: &Value, decision: &str, by: &Caller) -> Result<Event, RpcError> {
    hub.respond_land_card(
        card["card"]["attn_id"].as_str().unwrap(),
        Answer::new(decision),
        card["card"]["revision"].as_u64(),
        by,
    )
    .await
}

/// Lands `card`: its `attention.resolved`'s `ext.twr.landed`.
async fn land(hub: &Hub, card: &Value) -> Value {
    let ev = answer(hub, card, "Land", &user()).await.unwrap();
    result_of(&ev)
}

fn result_of(ev: &Event) -> Value {
    let EventBody::AttentionResolved(p) = &ev.body else {
        panic!("{ev:?}");
    };
    json!(p.ext)["twr"]["landed"].clone()
}

fn open(hub: &Hub, card: &Value) -> bool {
    hub.attention_list(true)
        .iter()
        .any(|i| i["attn_id"] == card["card"]["attn_id"])
}

fn control(hub: &Hub) -> Vec<Event> {
    hub.control_read(0, 100_000)
        .unwrap()
        .0
        .into_iter()
        .map(|(_, e)| e)
        .collect()
}

/// The `thread.landed` events of thread `id`.
fn landings(hub: &Hub, id: &str) -> Vec<(Source, ThreadLanded)> {
    control(hub)
        .into_iter()
        .filter_map(|e| match e.body {
            EventBody::ThreadLanded(p) if e.thread == id => Some((e.source, p)),
            _ => None,
        })
        .collect()
}

/// The `attention.resolved` of `card`.
fn resolved(hub: &Hub, card: &Value) -> Option<Event> {
    control(hub).into_iter().find(|e| {
        matches!(&e.body, EventBody::AttentionResolved(p)
            if card["card"]["attn_id"] == *p.attn_id)
    })
}

async fn until(what: &str, f: impl Fn() -> bool) {
    timeout(WAIT, async {
        while !f() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

/// The card says what the branch brings, in its summary and its `ext`; only the user answers
/// it; Land fast-forwards the base, moves its checkout along and records it all, and what is
/// recorded reads the same after a restart.
#[tokio::test]
async fn a_card_lands_a_thread_once_the_user_says_so() {
    let r = Repo::new();
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    let id = create(&hub, &r.repo, "api", false).await;
    let before = r.main();
    r.work("api", "a.txt", "one\ntwo\n");
    let tip = r.work("api", "b.txt", "three\n");

    let card = ask(&hub, &["api"]).await;
    assert_eq!(card["status"], "needs_confirmation");
    assert_eq!(card["existing"], false);
    let item = json!({
        "thread": id, "name": "api", "project": "proj", "branch": "twr/api", "base": "main",
        "tip": tip, "base_tip": before,
        "commits": [
            {"id": tip, "subject": "Add b.txt"},
            {"id": run(&r.worktree("api"), &["rev-parse", "HEAD~"]), "subject": "Add a.txt"},
        ],
        "commit_count": 2, "files": 2, "insertions": 3, "deletions": 0,
    });
    assert_eq!(card["threads"], json!([item]));
    assert_eq!(
        card["card"]["summary"],
        "Land api on main? 2 commits, 2 files (+3 -0)\n- Add b.txt\n- Add a.txt"
    );
    let raised = control(&hub)
        .into_iter()
        .find_map(|e| match e.body {
            EventBody::AttentionRaised(p) if card["card"]["attn_id"] == *p.attn_id => {
                Some((e.thread, p))
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(raised.0, HUB_THREAD);
    assert_eq!(raised.1.reason, AttentionReason::Question);
    assert_eq!(raised.1.options, ["Land", "Cancel"]);
    assert_eq!(
        json!(raised.1.ext)["twr"]["land"],
        json!({"by": "user", "threads": [item]})
    );
    assert_eq!(r.main(), before, "nothing landed yet");

    // The orchestrator neither answers, dismisses nor annotates it, and no other answer counts.
    let attn = card["card"]["attn_id"].as_str().unwrap();
    for decision in ["Land", "Cancel"] {
        let e = answer(&hub, &card, decision, &Caller::Orchestrator)
            .await
            .unwrap_err();
        assert_eq!(e.code, codes::RELAY_FORBIDDEN, "{e:?}");
        let e = hub
            .respond_at(attn, Answer::new(decision), None, &Caller::Orchestrator)
            .unwrap_err();
        assert_eq!(e.code, codes::RELAY_FORBIDDEN, "{e:?}");
    }
    let e = hub
        .attention_dismiss(attn, None, &Caller::Orchestrator)
        .unwrap_err();
    assert_eq!(e.code, codes::RELAY_FORBIDDEN, "{e:?}");
    assert!(hub.annotate(attn, "safe", &Caller::Orchestrator).is_err());
    let e = answer(&hub, &card, "yes", &user()).await.unwrap_err();
    assert_eq!(e.code, codes::BAD_REQUEST, "{e:?}");
    // Nor an answer to another revision of it.
    let e = hub
        .respond_land_card(attn, Answer::new("Land"), Some(9), &user())
        .await
        .unwrap_err();
    assert_eq!(e.code, codes::CONFLICT, "{e:?}");
    // Asked again, the same card.
    let again = ask(&hub, &[&id]).await;
    assert_eq!(
        (&again["existing"], &again["card"]),
        (&json!(true), &card["card"])
    );
    assert!(open(&hub, &card) && r.main() == before);

    let result = land(&hub, &card).await;
    assert_eq!(
        result,
        json!({"landed": [{"thread": id, "name": "api", "base": "main", "commit": tip,
            "commit_count": 2}], "refused": []})
    );
    assert!(!open(&hub, &card));
    assert_eq!(r.main(), tip, "a fast-forward");
    assert_eq!(run(&r.repo, &["status", "--porcelain"]), "");
    assert!(r.repo.join("b.txt").exists(), "the checkout moved along");
    let l = landings(&hub, &id);
    assert_eq!(l.len(), 1);
    assert_eq!(l[0].0, user().source());
    assert_eq!(
        serde_json::to_value(&l[0].1).unwrap(),
        json!({"branch": "twr/api", "base": "main", "commit": tip, "previous": before,
            "commit_count": 2, "files": 2, "by": "user", "attn_id": attn})
    );
    // The merge comes before the card's end.
    let kinds: Vec<String> = control(&hub)
        .iter()
        .filter(|e| ["thread.landed", "attention.resolved"].contains(&e.kind()))
        .map(|e| e.kind().to_string())
        .collect();
    assert_eq!(kinds, ["thread.landed", "attention.resolved"]);
    // Its git facts follow: nothing ahead of the base any more.
    until("a snapshot after the landing", || {
        let at = |k: &str| control(&hub).iter().rposition(|e| e.kind() == k);
        at("git.snapshot") > at("thread.landed")
    })
    .await;

    let view = hub.thread_view(&id).unwrap();
    let landed = view.landed.clone().unwrap();
    assert_eq!(
        (landed.base.as_str(), &landed.commit, landed.commit_count),
        ("main", &tip, 2)
    );
    // Landed already.
    let why = refused(&hub, &["api"]).await;
    assert_eq!(
        why,
        "main has every commit of api already: there is nothing to land"
    );
    let e = answer(&hub, &card, "Land", &user()).await.unwrap_err();
    assert_eq!(e.code, codes::CONFLICT, "{e:?}");

    // The same after a restart.
    let hub = restart(hub, &r.root).await;
    assert_eq!(hub.thread_view(&id).unwrap().landed, Some(landed));
    assert!(!open(&hub, &card));
    assert_eq!(landings(&hub, &id).len(), 1);
    hub.shutdown().await;
}

/// Cancel, or a dismissal, lands nothing; an open card that says something else by now is
/// replaced.
#[tokio::test]
async fn cancelled_dismissed_and_replaced_cards_land_nothing() {
    let r = Repo::new();
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    let id = create(&hub, &r.repo, "api", false).await;
    let before = r.main();
    r.work("api", "a.txt", "a");
    let card = ask(&hub, &["api"]).await;
    answer(&hub, &card, "cancel", &user()).await.unwrap();
    assert!(!open(&hub, &card));
    let card = ask(&hub, &["api"]).await;
    hub.attention_dismiss(card["card"]["attn_id"].as_str().unwrap(), None, &user())
        .unwrap();
    assert!(!open(&hub, &card));

    // Where nothing can wait for git, Land is refused rather than half done.
    let card = ask(&hub, &["api"]).await;
    let attn = card["card"]["attn_id"].as_str().unwrap();
    let e = hub
        .respond_at(attn, Answer::new("Land"), None, &user())
        .unwrap_err();
    assert_eq!(e.code, codes::CONFLICT, "{e:?}");
    assert!(open(&hub, &card));

    // A newer commit: the card asked for now replaces the one that did not have it.
    r.work("api", "b.txt", "b");
    let newer = ask(&hub, &["api"]).await;
    assert_eq!(newer["existing"], false);
    assert!(!open(&hub, &card) && open(&hub, &newer));
    let EventBody::AttentionResolved(p) = resolved(&hub, &card).unwrap().body else {
        unreachable!()
    };
    assert_eq!(p.answer.unwrap().decision, "superseded");
    assert_eq!(
        json!(p.ext)["twr"]["superseded_by"],
        newer["card"]["attn_id"]
    );
    assert_eq!(r.main(), before);
    assert!(hub.thread_view(&id).unwrap().landed.is_none());
    hub.shutdown().await;
}

/// Threads of one card land in order, each on the base the one before left (the second is a
/// true merge), a refused one stops no other, and the orchestrator's conversation hears each
/// outcome.
#[tokio::test]
async fn threads_on_one_card_land_in_order_and_a_refusal_stops_no_other() {
    let r = Repo::new();
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    hub.say_to_orchestrator("hello", None, &user()).unwrap();
    until("the orchestrator's first turn", || {
        hub.orchestrator_thread().is_some_and(|o| {
            hub.thread_view(&o)
                .is_ok_and(|v| v.current_turn.is_none() && v.turns > 0)
        })
    })
    .await;
    let mut ids = Vec::new();
    for name in ["a", "b", "clash", "c"] {
        ids.push(create(&hub, &r.repo, name, false).await);
    }
    let a = r.work("a", "a.txt", "a");
    let b = r.work("b", "b.txt", "b");
    // Clean against main as it is, in conflict with it once `a` landed.
    r.work("clash", "a.txt", "something else");
    r.work("c", "c.txt", "c");

    let card = ask_as(&hub, &["a", "b", "clash", "c"], &Caller::Orchestrator)
        .await
        .unwrap();
    let item = hub
        .attention_list(true)
        .into_iter()
        .find(|i| i["attn_id"] == card["card"]["attn_id"])
        .unwrap();
    assert!(
        item["summary"]
            .as_str()
            .unwrap()
            .starts_with("Land 4 threads?\na on main: 1 commit, 1 file (+1 -0)\n  - Add a.txt\n"),
        "{item}"
    );
    // What the apps' card is drawn from.
    assert_eq!(item["land"]["by"], "orchestrator", "{item}");
    assert_eq!(item["land"]["threads"], card["threads"], "{item}");
    let result = land(&hub, &card).await;
    let names = |k: &str| -> Vec<String> {
        result[k]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(names("landed"), ["a", "b", "c"], "{result}");
    assert_eq!(names("refused"), ["clash"], "{result}");
    let why = result["refused"][0]["why"].as_str().unwrap();
    assert!(
        why.starts_with("clash") && why.contains("conflict") && why.contains("a.txt"),
        "{why}"
    );
    assert_eq!(result["landed"][0]["commit"], json!(a));
    let merge = result["landed"][1]["commit"].as_str().unwrap();
    assert_eq!(
        run(
            &r.repo,
            &["rev-parse", &format!("{merge}^1"), &format!("{merge}^2")]
        ),
        format!("{a}\n{b}")
    );
    assert_eq!(result["landed"][2]["commit"], json!(r.main()));
    assert_eq!(run(&r.repo, &["status", "--porcelain"]), "");
    assert_eq!(landings(&hub, &ids[1])[0].1.previous, a);
    assert!(landings(&hub, &ids[2]).is_empty());

    let orch = hub.orchestrator_thread().unwrap();
    let updates: Vec<ConversationUpdate> = hub
        .thread_events(&orch, 0, 100_000)
        .unwrap()
        .1
        .into_iter()
        .filter_map(|e| match e.body {
            EventBody::ConversationUpdate(p) => Some(p),
            _ => None,
        })
        .collect();
    let told = updates
        .iter()
        .find(|u| u.text.starts_with("b landed on main"))
        .unwrap();
    assert_eq!(
        told.text,
        format!("b landed on main: 1 commit, 1 file ({})", &merge[..7])
    );
    assert_eq!(told.about_thread.as_ref(), Some(&ids[1]));
    let twr = json!(told.ext)["twr"].clone();
    assert_eq!(
        twr["outcome"],
        json!({"kind": "landed", "thread": ids[1], "name": "b", "base": "main",
            "commit": merge, "commit_count": 1, "files": 1})
    );
    assert_ne!(twr["routine"], json!(true), "{twr}");
    assert!(
        updates
            .iter()
            .any(|u| u.text.contains("not landed: clash (") && u.text.contains("conflict")),
        "{:?}",
        updates.iter().map(|u| &u.text).collect::<Vec<_>>()
    );
    hub.shutdown().await;
}

/// A card some of whose threads landed before a trouble is answered again: those are landed,
/// whatever they do by then.
#[tokio::test]
async fn a_thread_that_landed_is_not_refused_when_its_card_goes_on() {
    let (r, other) = (Repo::new(), Repo::new());
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    let a = create(&hub, &r.repo, "a", false).await;
    let b = create(&hub, &other.repo, "b", false).await;
    let tip = r.work("a", "a.txt", "a");
    let b_dir = PathBuf::from(
        json!(hub.thread_view(&b).unwrap())["worktree"]
            .as_str()
            .unwrap(),
    );
    work_in(&b_dir, "b.txt", "b");
    let card = ask(&hub, &["a", "b"]).await;

    // Its repository can't be read for now.
    let away = other.root.join("away");
    std::fs::rename(&other.repo, &away).unwrap();
    let e = answer(&hub, &card, "Land", &user()).await.unwrap_err();
    assert!(
        e.message.contains("(a landed); the card stays open"),
        "{}",
        e.message
    );
    std::fs::rename(&away, &other.repo).unwrap();
    assert_eq!(r.main(), tip);
    hub.send_by(&a, "!sleep 60000\nworking", &user()).unwrap();
    until("a at work", || {
        hub.thread_view(&a).unwrap().current_turn.is_some()
    })
    .await;

    let v = land(&hub, &card).await;
    assert_eq!(v["refused"], json!([]), "{v}");
    assert_eq!(
        (&v["landed"][0]["name"], &v["landed"][0]["commit"]),
        (&json!("a"), &json!(tip))
    );
    assert_eq!(v["landed"][1]["name"], "b", "{v}");
    assert_eq!(landings(&hub, &a).len(), 1, "recorded once");
    assert!(!open(&hub, &card));
    hub.stop_thread("a", "test").unwrap();
    hub.shutdown().await;
}

/// The threads land in the order asked for: asked again in another, the card is another.
#[tokio::test]
async fn the_order_asked_for_is_the_cards() {
    let r = Repo::new();
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    for name in ["a", "b"] {
        create(&hub, &r.repo, name, false).await;
        r.work(name, "same.txt", name);
    }
    let first = ask(&hub, &["a", "b"]).await;
    let again = ask(&hub, &["a", "b"]).await;
    assert_eq!(again["card"]["attn_id"], first["card"]["attn_id"]);
    let turned = ask(&hub, &["b", "a"]).await;
    assert_ne!(turned["card"]["attn_id"], first["card"]["attn_id"]);
    assert!(!open(&hub, &first));
    let result = land(&hub, &turned).await;
    assert_eq!(result["landed"][0]["name"], "b", "{result}");
    assert_eq!(result["refused"][0]["name"], "a", "{result}");
    hub.shutdown().await;
}

/// What moved between the card and the user's Land lands nothing: a new commit on the branch,
/// a new commit on the base, uncommitted work, a turn that started; and another thread at work
/// in the base's checkout.
/// Every refusal is in the answer, however long they are together.
#[tokio::test]
async fn long_refusals_are_all_in_the_answer() {
    let r = Repo::new();
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    let file = |k: usize| format!("{k}{}", "x".repeat(200));
    let names = ["first", "b", "c", "d", "e", "f", "g", "h"];
    for name in names {
        create(&hub, &r.repo, name, false).await;
        for k in 0..3 {
            r.work(name, &file(k), name);
        }
    }
    let card = ask(&hub, &names).await;
    let result = land(&hub, &card).await;
    assert_eq!(result["landed"][0]["name"], "first", "{result}");
    assert_eq!(result["refused"].as_array().unwrap().len(), 7, "{result}");
    assert!(result.to_string().len() > 4096);
    hub.shutdown().await;
}

#[tokio::test]
async fn what_changed_since_the_card_is_refused() {
    let r = Repo::new();
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    create(&hub, &r.repo, "api", false).await;
    create(&hub, &r.repo, "root", true).await;
    r.work("api", "a.txt", "a");
    let why = |v: &Value| -> String {
        assert_eq!(v["landed"], json!([]), "{v}");
        v["refused"][0]["why"].as_str().unwrap().to_string()
    };

    let card = ask(&hub, &["api"]).await;
    r.work("api", "b.txt", "b");
    let w = why(&land(&hub, &card).await);
    assert!(w.contains("api") && w.contains("again"), "{w}");

    let card = ask(&hub, &["api"]).await;
    let moved = work_in(&r.repo, "m.txt", "m");
    let w = why(&land(&hub, &card).await);
    assert!(w.contains("main") && w.contains("again"), "{w}");
    assert_eq!(r.main(), moved);

    let card = ask(&hub, &["api"]).await;
    std::fs::write(r.worktree("api").join("wip.txt"), "wip").unwrap();
    let w = why(&land(&hub, &card).await);
    assert!(w.contains("uncommitted"), "{w}");
    std::fs::remove_file(r.worktree("api").join("wip.txt")).unwrap();

    let card = ask(&hub, &["api"]).await;
    let send = |t: &str, p: &str| {
        hub.send(t, p, TurnFrom::User, Source::User("test".into()))
            .unwrap()
    };
    send("api", "!sleep 60000\nworking");
    until("api's turn", || {
        hub.thread_view("api").unwrap().current_turn.is_some()
    })
    .await;
    let w = why(&land(&hub, &card).await);
    assert!(w.starts_with("api is working"), "{w}");
    let w = refused(&hub, &["api"]).await;
    assert!(w.starts_with("api is working"), "{w}");
    hub.stop_thread("api", "test").unwrap();
    until("api at rest", || {
        hub.thread_view("api").unwrap().current_turn.is_none()
    })
    .await;

    let card = ask(&hub, &["api"]).await;
    send("root", "!sleep 60000\nworking");
    until("root's turn", || {
        hub.thread_view("root").unwrap().current_turn.is_some()
    })
    .await;
    let w = why(&land(&hub, &card).await);
    assert!(w.starts_with("root is working in "), "{w}");
    assert_eq!(r.main(), moved, "nothing landed");
    assert!(landings(&hub, &hub.thread_view("api").unwrap().id).is_empty());
    hub.shutdown().await;
}

/// What no card is raised for, a sentence per thread that says what to do; and the threads
/// that could land alone.
#[tokio::test]
async fn threads_that_cannot_land_are_refused_with_a_reason_each() {
    let r = Repo::new();
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    for name in ["ok", "dirty", "empty", "conflicted", "away", "remote"] {
        create(&hub, &r.repo, name, false).await;
    }
    create(&hub, &r.repo, "root", true).await;
    r.work("ok", "ok.txt", "ok");
    r.work("dirty", "d.txt", "d");
    std::fs::write(r.worktree("dirty").join("wip.txt"), "wip").unwrap();
    r.work("conflicted", "README.md", "theirs");
    r.work("away", "w.txt", "w");
    run(&r.worktree("away"), &["checkout", "-q", "--detach"]);
    work_in(&r.repo, "README.md", "ours");

    let w = refused(
        &hub,
        &["ok", "dirty", "empty", "conflicted", "away", "root"],
    )
    .await;
    let lines: Vec<&str> = w.lines().collect();
    assert_eq!(lines.len(), 6, "{w}");
    assert!(lines[0].starts_with("dirty") && lines[0].contains("uncommitted"));
    assert!(lines[1].contains("empty"), "{w}");
    assert!(lines[2].contains("conflict") && lines[2].contains("README.md"));
    assert!(lines[3].contains("away") && lines[3].contains("twr/away"));
    assert!(lines[4].starts_with("root has no worktree and branch of its own"));
    assert_eq!(
        lines[5],
        "No card was raised. Without dirty, empty, conflicted, away, root, ok can land."
    );
    assert!(hub.attention_list(true).is_empty());

    for (threads, code) in [
        (vec![], codes::BAD_REQUEST),
        (vec!["ok"; 9], codes::BAD_REQUEST),
        (vec!["nobody"], codes::NOT_FOUND),
    ] {
        let e = ask_as(&hub, &threads, &user()).await.unwrap_err();
        assert_eq!(e.code, code, "{e:?}");
    }
    // The same thread twice counts once.
    let card = ask(&hub, &["ok", "ok"]).await;
    assert_eq!(card["threads"].as_array().unwrap().len(), 1);
    // Deleted before the user says Land.
    let del = hub
        .delete_threads(&["ok".to_string()], &user())
        .await
        .unwrap();
    hub.respond_at(
        del["attn_id"].as_str().unwrap(),
        Answer::new("Delete"),
        None,
        &user(),
    )
    .unwrap();
    until("ok deleted", || hub.thread_view("ok").is_err()).await;
    let v = land(&hub, &card).await;
    assert_eq!(v["refused"][0]["why"], "ok was deleted", "{v}");
    hub.shutdown().await;
}

/// A project whose configured base is a remote-tracking branch: a pull request's work.
#[tokio::test]
async fn a_remote_tracking_base_is_refused() {
    let r = Repo::new();
    let origin = r.root.join("origin.git");
    run(&r.root, &["clone", "-q", "--bare", "proj", "origin.git"]);
    run(
        &r.repo,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    run(&r.repo, &["fetch", "-q", "origin"]);
    let mut o = opts(&r.root);
    o.config.projects.insert(
        "proj".into(),
        ProjectConfig {
            repo: r.repo.clone(),
            base: Some("origin/main".into()),
            ..Default::default()
        },
    );
    let hub = Hub::open(o).await.unwrap();
    create(&hub, Path::new("proj"), "api", false).await;
    r.work("api", "a.txt", "a");
    let w = refused(&hub, &["api"]).await;
    assert!(
        w.contains("origin/main") && w.contains("pull request"),
        "{w}"
    );
    hub.shutdown().await;
}

/// An orchestrator's reset withdraws the cards it asked for, not the user's.
#[tokio::test]
async fn a_reset_withdraws_the_orchestrators_cards_only() {
    let r = Repo::new();
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    for name in ["mine", "its"] {
        create(&hub, &r.repo, name, false).await;
        r.work(name, &format!("{name}.txt"), name);
    }
    let mine = ask(&hub, &["mine"]).await;
    let its = ask_as(&hub, &["its"], &Caller::Orchestrator).await.unwrap();
    // A later message of the user's withdraws neither.
    hub.say_to_orchestrator("hello", None, &user()).unwrap();
    assert!(open(&hub, &mine) && open(&hub, &its));
    hub.reset_orchestrator(&user()).await.unwrap();
    assert!(open(&hub, &mine) && !open(&hub, &its));
    hub.shutdown().await;
}

/// The hub dies between the merge and its record: the next hub finds the landing in the base's
/// reflog, records it once and closes the card; what had not landed is to be asked for again.
#[tokio::test]
async fn a_landing_a_crash_left_unrecorded_is_found_and_not_made_twice() {
    let r = Repo::new();
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    let a = create(&hub, &r.repo, "a", false).await;
    let b = create(&hub, &r.repo, "b", false).await;
    let other = create(&hub, &r.repo, "other", false).await;
    let tip = r.work("a", "a.txt", "a");
    r.work("b", "b.txt", "b");
    r.work("other", "o.txt", "o");
    let before = r.main();
    let card = ask(&hub, &["a", "b"]).await;
    let waits = ask(&hub, &["other"]).await;

    // What the hub had its git do for `a` when it died.
    let out = LocalGit::default()
        .land_apply(LandApply {
            request: LandRequest {
                thread: "a".into(),
                repo: r.repo.clone(),
                worktree: r.worktree("a"),
                branch: "twr/a".into(),
                base: "main".into(),
            },
            tip: tip.clone(),
            base_tip: before.clone(),
            card: card["card"]["attn_id"].as_str().unwrap().into(),
        })
        .await
        .unwrap();
    assert!(matches!(out, LandOutcome::Landed { .. }), "{out:?}");
    assert!(landings(&hub, &a).is_empty());

    let hub = restart(hub, &r.root).await;
    let ev = resolved(&hub, &card).expect("the card is settled");
    assert_eq!(ev.source, Source::Hub);
    let v = result_of(&ev);
    assert_eq!(v["landed"][0]["thread"], json!(a));
    assert_eq!(v["landed"][0]["commit"], json!(tip));
    assert_eq!(
        v["refused"],
        json!([{"thread": b, "name": "b",
            "why": "twr stopped before b landed: ask to land it again"}])
    );
    let l = landings(&hub, &a);
    assert_eq!(l.len(), 1);
    assert_eq!(
        (&l[0].1.commit, &l[0].1.previous, l[0].1.commit_count),
        (&tip, &before, 1)
    );
    assert_eq!(r.main(), tip);
    // A card nothing was made of waits on.
    assert!(open(&hub, &waits));
    // Its branch merged by hand meanwhile, there is nothing left to ask.
    run(&r.repo, &["merge", "-q", "--no-edit", "twr/other"]);
    let hub = restart(hub, &r.root).await;
    let v = result_of(&resolved(&hub, &waits).expect("settled"));
    assert_eq!(v["landed"], json!([]));
    assert_eq!(
        v["refused"][0]["why"],
        "main has every commit of other already: there is nothing to land"
    );
    assert!(landings(&hub, &other).is_empty());
    assert_eq!(landings(&hub, &a).len(), 1, "recorded once");
    hub.shutdown().await;
}

/// Over the socket, as clients call it: `thread.land`, then `attention.respond` with the
/// option's index. A thread's agent may call neither.
#[tokio::test]
async fn clients_land_over_the_socket_and_agents_cannot() {
    let r = Repo::new();
    let paths = Paths::with_home(&r.root.join("home"));
    std::fs::create_dir_all(r.root.join("home")).unwrap();
    let listener = server::bind(&paths.socket).await.unwrap();
    let hub = Hub::open(opts(&r.root)).await.unwrap();
    let task = tokio::spawn(server::serve(
        hub.clone(),
        listener,
        paths.socket.clone(),
        false,
    ));
    let id = create(&hub, &r.repo, "api", false).await;
    let tip = r.work("api", "a.txt", "a");
    let mut c = Client::connect(&paths.socket).await.unwrap();
    let e = c.call("thread.land", json!({})).await.unwrap_err();
    assert_eq!(
        e.downcast_ref::<RpcError>().unwrap().code,
        codes::BAD_REQUEST
    );
    let card = c
        .call("thread.land", json!({"threads": ["api"]}))
        .await
        .unwrap();
    let ev = c
        .call(
            "attention.respond",
            json!({"attn_id": card["card"]["attn_id"], "revision": card["card"]["revision"],
                "option_index": 0}),
        )
        .await
        .unwrap();
    assert_eq!(ev["kind"], "attention.resolved", "{ev}");
    assert_eq!(
        ev["data"]["ext"]["twr"]["landed"]["landed"][0]["commit"],
        json!(tip)
    );
    let t = c.call("thread.get", json!({"thread": id})).await.unwrap();
    assert_eq!(t["landed"]["base"], "main", "{t}");
    for m in ["thread.land", "attention.respond"] {
        assert!(!server::AGENT_METHODS.contains(&m), "{m}");
    }
    assert!(server::ORCHESTRATOR_METHODS.contains(&"thread.land"));
    drop(c);
    hub.shutdown().await;
    task.abort();
}

// ---------------------------------------------------------------------------------------------
// A runner's box
// ---------------------------------------------------------------------------------------------

const BOX: &str = "gpu";
const TOKEN: &str = "land-remote-token-0123456789abcdef";

#[derive(Default)]
struct ProxyState {
    upstream: String,
    /// The runner's inventory loses its `land` (a runner from before it).
    strip: bool,
    /// The next answer to a `land_apply` is lost, and the connection with it; the box stays
    /// away until this is cleared.
    lose_answer: bool,
    away: bool,
    /// The command whose answer goes.
    applying: Option<String>,
    cuts: Vec<watch::Sender<bool>>,
}

/// Between the runner and the hub.
#[derive(Clone)]
struct Proxy {
    url: String,
    state: Arc<Mutex<ProxyState>>,
}

impl Proxy {
    async fn start() -> Proxy {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p = Proxy {
            url: format!("ws://{}", l.local_addr().unwrap()),
            state: Default::default(),
        };
        let pp = p.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = l.accept().await {
                let pp = pp.clone();
                tokio::spawn(async move { pp.relay(tcp).await });
            }
        });
        p
    }

    fn st(&self) -> std::sync::MutexGuard<'_, ProxyState> {
        self.state.lock().unwrap()
    }

    /// What of a runner's message goes on: `None` cuts the connection.
    fn runner_says(&self, m: Message) -> Option<Message> {
        let Message::Text(t) = &m else { return Some(m) };
        let Ok(mut v) = serde_json::from_str::<Value>(t.as_str()) else {
            return Some(m);
        };
        let mut s = self.st();
        if v["type"] == "inventory" && s.strip {
            v.as_object_mut().unwrap().remove("land");
            return Some(Message::Text(v.to_string().into()));
        }
        let lost = s.lose_answer
            && s.applying
                .as_deref()
                .is_some_and(|id| v["cmd_id"] == id || v["id"] == id);
        if lost {
            s.lose_answer = false;
            s.away = true;
            return None;
        }
        Some(m)
    }

    fn hub_says(&self, m: &Message) {
        let Message::Text(t) = m else { return };
        if t.as_str().contains("\"land_apply\"") {
            let v: Value = serde_json::from_str(t.as_str()).unwrap();
            let id = v["cmd_id"].as_str().or(v["id"].as_str());
            self.st().applying = Some(id.expect("the command's id").to_string());
        }
    }

    async fn relay(&self, tcp: tokio::net::TcpStream) {
        let (upstream, mut cut) = {
            let mut s = self.st();
            if s.away {
                return;
            }
            let (tx, rx) = watch::channel(false);
            s.cuts.push(tx);
            (s.upstream.clone(), rx)
        };
        let Ok(down) = tokio_tungstenite::accept_async(tcp).await else {
            return;
        };
        let Ok((up, _)) = tokio_tungstenite::connect_async(upstream.as_str()).await else {
            return;
        };
        let (mut dsink, mut dstream) = down.split();
        let (mut usink, mut ustream) = up.split();
        loop {
            tokio::select! {
                _ = cut.changed() => return,
                m = dstream.next() => {
                    let Some(Ok(m)) = m else { return };
                    let Some(m) = self.runner_says(m) else { return };
                    if usink.send(m).await.is_err() {
                        return;
                    }
                }
                m = ustream.next() => {
                    let Some(Ok(m)) = m else { return };
                    self.hub_says(&m);
                    if dsink.send(m).await.is_err() {
                        return;
                    }
                }
            }
        }
    }
}

/// A hub with box [`BOX`], its runner (in this process, behind the proxy) and thread `api` on
/// it, with one commit: the thread's id and the commit.
async fn remote(
    r: &Repo,
    proxy: &Proxy,
) -> (
    Hub,
    twr_hub::listener::RunnerServer,
    oneshot::Sender<()>,
    String,
    String,
) {
    let mut o = opts(&r.root);
    o.config.hub.listen = Some("127.0.0.1:0".into());
    o.config.boxes.insert(
        BOX.into(),
        BoxConfig {
            token: Some(TOKEN.into()),
            ..Default::default()
        },
    );
    let l = RunnerListener::bind(&o.config.hub).await.unwrap().unwrap();
    proxy.st().upstream = l.url();
    let hub = Hub::open(o).await.unwrap();
    let served = l.serve(hub.clone());

    let rdir = r.root.join("runner");
    let mut ro = RunnerOptions::new(&proxy.url, Secret::new(TOKEN), BOX, &rdir);
    ro.backoff_min = Duration::from_millis(20);
    ro.backoff_max = Duration::from_millis(200);
    ro.refused_retry = Duration::from_millis(200);
    ro.shutdown_grace = Duration::from_secs(3);
    let mut bo = LocalBoxOptions::new(&rdir, BOX);
    bo.adapters = Arc::new(|name: &str| -> Option<Arc<dyn Adapter>> {
        (name == "fake").then(|| Arc::new(FakeAdapter::new()) as Arc<dyn Adapter>)
    });
    if !bo.runtimes.iter().any(|x| x == "fake") {
        bo.runtimes.push("fake".into());
    }
    bo.env = BoxEnv {
        login_shell: None,
        probe_agents: false,
        bin_vars: Some(Vec::new()),
    };
    let (stop, rx) = oneshot::channel::<()>();
    tokio::spawn(twr_runner::run_with(
        ro,
        LocalBox::open(bo).unwrap(),
        async move {
            let _ = rx.await;
        },
    ));
    online(&hub).await;
    let t = hub
        .new_thread(
            NewThread {
                project: r.repo.to_string_lossy().into_owned(),
                runtime: Some("fake".into()),
                name: Some("api".into()),
                box_name: Some(BOX.into()),
                ..Default::default()
            },
            "test",
        )
        .await
        .unwrap();
    let id = t["id"].as_str().unwrap().to_string();
    let wt = PathBuf::from(hub.thread_view(&id).unwrap().worktree.unwrap());
    let tip = work_in(&wt, "a.txt", "a");
    (hub, served, stop, id, tip)
}

async fn online(hub: &Hub) {
    until("the box online", || {
        hub.boxes().iter().any(|(n, on, _)| n == BOX && *on)
    })
    .await;
}

/// On a runner's box, over its protocol; a runner from before landing is told to update.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_thread_on_a_box_lands_there_and_an_old_runner_is_told_to_update() {
    let r = Repo::new();
    let proxy = Proxy::start().await;
    let (hub, _served, stop, id, tip) = remote(&r, &proxy).await;
    let card = ask(&hub, &["api"]).await;
    assert_eq!(card["threads"][0]["tip"], json!(tip));
    let v = land(&hub, &card).await;
    assert_eq!(v["landed"][0]["commit"], json!(tip), "{v}");
    assert_eq!(r.main(), tip);
    assert!(r.repo.join("a.txt").exists());
    assert_eq!(landings(&hub, &id).len(), 1);

    let wt = PathBuf::from(hub.thread_view(&id).unwrap().worktree.unwrap());
    work_in(&wt, "b.txt", "b");
    // The same runner as one from before landing.
    {
        let mut s = proxy.st();
        s.strip = true;
        for c in s.cuts.drain(..) {
            let _ = c.send(true);
        }
    }
    let why = timeout(WAIT, async {
        loop {
            match ask_as(&hub, &["api"], &user()).await {
                Err(e) if e.message.contains("can't land: box gpu runs twr") => return e.message,
                _ => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    })
    .await
    .expect("refused");
    assert!(why.contains("update twr on the box"), "{why}");
    let _ = stop.send(());
    hub.shutdown().await;
}

/// The box goes away between its merge and its answer: the card stays open, and once the box
/// is back the landing is found, recorded once, and the card closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_landing_whose_answer_was_lost_is_settled_when_the_box_is_back() {
    let r = Repo::new();
    let proxy = Proxy::start().await;
    let (hub, _served, stop, id, tip) = remote(&r, &proxy).await;
    let card = ask(&hub, &["api"]).await;
    proxy.st().lose_answer = true;
    let e = answer(&hub, &card, "Land", &user()).await.unwrap_err();
    assert!(e.message.contains("the card stays open"), "{e:?}");
    assert_eq!(r.main(), tip, "it landed there");
    assert!(open(&hub, &card) && landings(&hub, &id).is_empty());
    proxy.st().away = false;
    until("the card settled", || resolved(&hub, &card).is_some()).await;
    let v = result_of(&resolved(&hub, &card).unwrap());
    assert_eq!(v["landed"][0]["commit"], json!(tip), "{v}");
    let l = landings(&hub, &id);
    assert_eq!(l.len(), 1);
    assert_eq!((l[0].0.clone(), &l[0].1.commit), (Source::Hub, &tip));
    assert!(branch_exists(&r.repo, "twr/api"));
    let _ = stop.send(());
    hub.shutdown().await;
}

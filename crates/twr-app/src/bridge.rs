//! Private stdio bridge. Uses the same peer-credential check, protocol handshake, fold hash,
//! and reducers as twr's CLI. Losing this process never stops the independent hub.
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::{mpsc, watch},
};
use twr_core::{
    client::Client,
    client_state::{ClientFold, FOLD},
    config::Config,
    paths::Paths,
};

#[derive(Deserialize)]
struct Call {
    id: u64,
    method: String,
    #[serde(default)]
    params: Value,
    /// `"once": true` beside `id`, `method` and `params`: sent to the hub on one connection at
    /// most, never again ([`deliver`]).
    #[serde(default)]
    once: bool,
}
// Each bridge serves one workspace. Reuse authenticated RPC connections; keep
// streams on their own sockets and permit concurrent long operations.
static RPC_CLIENTS: std::sync::OnceLock<tokio::sync::Mutex<Vec<Client>>> =
    std::sync::OnceLock::new();
fn rpc_clients() -> &'static tokio::sync::Mutex<Vec<Client>> {
    RPC_CLIENTS.get_or_init(|| tokio::sync::Mutex::new(Vec::new()))
}
static DEVICE_TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

async fn client(socket: &std::path::Path) -> Result<Client> {
    let mut c = Client::connect(socket).await?;
    let name = std::env::var("TWR_CLIENT_NAME")
        .ok()
        .filter(|s| s.starts_with("mobile-") && s.len() <= 64)
        .unwrap_or_else(|| "desktop".to_owned());
    let mut params = json!({"client":name});
    if let Some(token) = DEVICE_TOKEN.get() {
        params["device_token"] = json!(token);
    }
    let hello = c.hello(params).await?;
    // Never disguise an agent-launched process as a user. The hub remains authoritative.
    crate::runtime::ensure_user(&hello)?;
    Ok(c)
}

/// How long a connection loop waits after a failed attempt before its next one.
const RETRY_DELAY: Duration = Duration::from_secs(2);

/// A connection loop's wait after a failed attempt: [`RETRY_DELAY`], or less when
/// `desktop.ensure_hub` confirms a hub answers (a new value on `hub_ready`), as on a cold launch,
/// where the first attempt finds no hub and `desktop.ensure_hub` starts one meanwhile. A
/// confirmation that came while the attempt ran counts too. Each loop marks the value seen as it
/// starts an attempt, so one confirmation brings at most one early attempt per loop: a hub that
/// still fails is tried again only after the delay. The loop's attempts stay one at a time.
async fn retry_pause(hub_ready: &mut watch::Receiver<()>) {
    tokio::select! {
        _ = tokio::time::sleep(RETRY_DELAY) => {}
        // A closed channel (the bridge is ending) disables this branch: the delay still holds.
        Ok(()) = hub_ready.changed() => {}
    }
}

/// The projected state of the hub connection it is of, by that connection's generation
/// ([`control`]).
type View = (u64, Value);

/// The generation of the hub connection that is up now (none: between two), shared by
/// [`control`] and [`pump_state`]. Each holds it while it writes: a `state` line goes out only
/// while its connection is the one up, so no line of an older connection comes after a later
/// connection's `connected: true`, nor after its own `connected: false`.
type Live = Arc<tokio::sync::Mutex<Option<u64>>>;

/// How long the state pump gathers changes before it writes the latest.
const STATE_PUMP_DELAY: Duration = Duration::from_millis(40);

/// Writes the latest state (`{"type":"state","generation":N,"state":…}`) at most every
/// [`STATE_PUMP_DELAY`], while its connection is the one up ([`Live`]): one of a connection
/// gone, or replaced meanwhile, is dropped (the new connection sends its own snapshot).
async fn pump_state(mut views: watch::Receiver<View>, live: Live, out: mpsc::Sender<Value>) {
    while views.changed().await.is_ok() {
        tokio::time::sleep(STATE_PUMP_DELAY).await;
        let (generation, view) = views.borrow_and_update().clone();
        let live = live.lock().await;
        if *live != Some(generation) {
            continue;
        }
        if out
            .send(json!({"type":"state","generation":generation,"state":view}))
            .await
            .is_err()
        {
            break;
        }
    }
}

/// The control subscription, kept: each connection to the hub is a new generation, counted up
/// from 1, which its `connection` lines and the states projected from it ([`View`]) carry.
/// `connected: false` carries the generation of the connection that was lost (the last one up,
/// 0 before the first).
async fn control(
    socket: PathBuf,
    tx: mpsc::Sender<Value>,
    state: watch::Sender<View>,
    presentation: Arc<std::sync::Mutex<crate::Presentation>>,
    mut hub_ready: watch::Receiver<()>,
    live: Live,
) {
    let mut generation = 0u64;
    loop {
        hub_ready.borrow_and_update();
        let result: Result<()> = async {
            let mut c = client(&socket).await?;
            let mut sub = c
                .subscribe(
                    "control.subscribe",
                    json!({"since":0,"compact":true,"snapshot":true}),
                )
                .await?;
            let mut fold = ClientFold::default();
            if let Some(snapshot) = sub.ack().get("snapshot") {
                if sub.ack()["snapshot_fold"] == FOLD {
                    fold =
                        serde_json::from_value(snapshot.clone()).context("Reading hub snapshot")?;
                } else {
                    c = client(&socket).await?;
                    sub = c
                        .subscribe("control.subscribe", json!({"since":0,"compact":true}))
                        .await?;
                }
            }
            generation += 1;
            {
                let mut up = live.lock().await;
                *up = Some(generation);
                tx.send(json!({"type":"connection","connected":true,"generation":generation}))
                    .await?;
            }
            presentation.lock().unwrap().retry_requests.extend(fold.capped.keys().cloned());
            // Which remote boxes are online now; their runners' events keep it after.
            if let Ok(Ok(info)) = tokio::time::timeout(Duration::from_secs(5), async {
                client(&socket).await?.call("hub.info", json!({})).await
            })
            .await
            {
                presentation.lock().unwrap().take_boxes(&info);
            }
            let mut displayed = presentation.lock().unwrap().project(&fold);
            state.send_replace((generation, displayed.clone()));
            let mut hydrate = client(&socket).await?;
            let mut tick = tokio::time::interval(Duration::from_millis(250));
            loop {
                let item = tokio::select! { item = sub.next() => item?, _ = tick.tick() => {
                    let retry = {let mut p=presentation.lock().unwrap();let id=p.retry_requests.iter().next().cloned();if let Some(id)=&id{p.retry_requests.remove(id);}id};
                    if let Some(id)=retry {
                        if let Some((revision,event))=fold.capped.get(&id).cloned() {
                            let item=twr_core::proto::StreamItem{stream:twr_core::proto::StreamKind::Control,gseq:Some(revision),event};
                            match tokio::time::timeout(Duration::from_secs(5),twr_core::blob::hydrate_item(&item,&mut hydrate)).await {
                                Ok(Ok(Some(full))) if fold.attention.get(&id).is_some_and(|a|a.revision==revision) => {fold.attention.apply_at(&full.event,Some(revision));fold.capped.remove(&id);},
                                _ => {let _=tx.send(json!({"type":"error","error":"The full request is still unavailable. It has not been answered."})).await;if let Ok(c)=client(&socket).await{hydrate=c;}},
                            }
                        }
                    }
                    let next = presentation.lock().unwrap().project(&fold);
                    if next != displayed { displayed = next; state.send_replace((generation, displayed.clone())); }
                    continue;
                }};
                let Some(mut item) = item else { break; };
                // Blobs include full request summaries; never approve only a truncated preview.
                match tokio::time::timeout(
                    Duration::from_secs(5),
                    twr_core::blob::hydrate_item(&item, &mut hydrate),
                )
                .await
                {
                    Ok(Ok(Some(full))) => item = full,
                    Ok(Ok(None)) => {}
                    _ => {
                        if let Ok(c) = client(&socket).await {
                            hydrate = c;
                        }
                    }
                }
                fold.apply(&item.event, item.gseq);
                presentation.lock().unwrap().runner_event(&item.event);
                displayed = presentation.lock().unwrap().project(&fold);
                state.send_replace((generation, displayed.clone()));
                tx.send(json!({"type":"control","event":item.event,"gseq":item.gseq}))
                    .await?;
            }
            anyhow::bail!("Hub connection closed; reconnecting")
        }
        .await;
        if let Err(e) = result {
            rpc_clients().lock().await.clear();
            let mut up = live.lock().await;
            *up = None;
            if tx
                .send(json!({"type":"connection","connected":false,"generation":generation,"error":e.to_string()}))
                .await
                .is_err()
            {
                break;
            }
        }
        retry_pause(&mut hub_ready).await;
    }
}

async fn looking_link(
    socket: PathBuf,
    mut wanted: watch::Receiver<bool>,
    mut hub_ready: watch::Receiver<()>,
) {
    loop {
        hub_ready.borrow_and_update();
        let result: Result<()> = async {
            let mut link = client(&socket).await?;
            loop {
                let looking = *wanted.borrow_and_update();
                tokio::time::timeout(
                    Duration::from_secs(5),
                    link.call("notify.looking", json!({"looking":looking})),
                )
                .await??;
                if wanted.changed().await.is_err() {
                    return Ok(());
                }
            }
        }
        .await;
        if result.is_ok() {
            break;
        }
        retry_pause(&mut hub_ready).await;
    }
}

/// A transcript stream of `desktop.subscribe`, as the bridge keeps it ([`subscribe`]).
struct Stream {
    task: tokio::task::JoinHandle<()>,
    /// Ends it as replaced: the stream sends its own terminal message then, as it does when
    /// it fails, so exactly one is sent, and last.
    replace: tokio::sync::oneshot::Sender<()>,
}

/// The transcript streams by subscription id: one at a time.
type Streams = Arc<tokio::sync::Mutex<std::collections::HashMap<String, Stream>>>;

/// A stream's terminal message: `{"type":"thread","thread","subscription","ended"}` (`ended`:
/// `replaced` or `error`, with `error` then), the last message of that subscription.
fn stream_ended(thread: &str, subscription: &str, why: &str, error: Option<&str>) -> Value {
    let mut v = json!({"type":"thread","thread":thread,"subscription":subscription,"ended":why});
    if let Some(e) = error {
        v["error"] = json!(e);
    }
    v
}

/// `desktop.subscribe {thread, since?, subscription}`: one visible transcript at a time.
///
/// - **Its stream.** `{"type":"thread","thread","subscription","event"}` per event of the
///   thread after `since` (hydrated, presented), the stored ones first, then each as it is
///   logged.
/// - **The ack:** `{"ok":true,"head":N}`, `head` the thread's last seq as the hub's
///   subscription opened, in the same operation that opened it: the stream replays the events
///   after `since` up to `head`, everything after `head` is live. (A hub too old to say has
///   no `head`, nor then has the ack.)
/// - **Its end.** Exactly one terminal message ends each subscription, nothing of it after:
///   `{"type":"thread","thread","subscription","ended":"replaced"}` once another
///   `desktop.subscribe` replaced it (whichever reached the bridge last wins, so a client that
///   switched A then B and sees B's `replaced` subscribes to B again), or
///   `{"type":"thread","thread","subscription","ended":"error","error":"…"}` when its hub
///   connection failed, followed for older clients by
///   `{"type":"transcript-error","thread","subscription","error"}` as before. (These have no
///   `event`: an older client that reads only `event`s passes over them.)
async fn subscribe(
    params: &Value,
    socket: &std::path::Path,
    tx: &mpsc::Sender<Value>,
    streams: &Streams,
) -> Result<Value> {
    let thread = params["thread"]
        .as_str()
        .context("Thread required")?
        .to_string();
    let since = params["since"].as_u64().unwrap_or(0);
    let subscription = params["subscription"]
        .as_str()
        .context("Subscription ID required")?
        .to_string();
    let mut map = streams.lock().await;
    // Replacing a subscription closes its socket.
    let mut sub = client(socket)
        .await?
        .subscribe(
            "thread.subscribe",
            json!({"thread":thread,"since_seq":since}),
        )
        .await?;
    let head = sub.ack().get("head").and_then(Value::as_u64);
    let stream_tx = tx.clone();
    let mut hydrate = client(socket).await?;
    let stream_socket = socket.to_path_buf();
    let (replace, replaced) = tokio::sync::oneshot::channel::<()>();
    let stream_subscription = subscription.clone();
    let task = tokio::spawn(async move {
        let subscription = stream_subscription;
        let events = async {
            while let Some(mut item) = sub.next().await? {
                match tokio::time::timeout(
                    Duration::from_secs(5),
                    twr_core::blob::hydrate_item(&item, &mut hydrate),
                )
                .await
                {
                    Ok(Ok(Some(full))) => item = full,
                    Ok(Ok(None)) => {}
                    _ => {
                        if let Ok(c) = client(&stream_socket).await {
                            hydrate = c;
                        }
                    }
                }
                let mut event = serde_json::to_value(&item.event)?;
                crate::present_event(&mut event);
                stream_tx.send(json!({"type":"thread","thread":thread,"subscription":subscription,"event":event})).await?;
            }
            anyhow::bail!("Transcript connection closed")
        };
        // Replaced: what it was sending is dropped, and its end is the last of it.
        let result: Result<()> = tokio::select! {
            biased;
            Ok(()) = replaced => Ok(()),
            result = events => result,
        };
        match result {
            Ok(()) => {
                let _ = stream_tx
                    .send(stream_ended(&thread, &subscription, "replaced", None))
                    .await;
            }
            Err(e) => {
                let error = e.to_string();
                let _ = stream_tx
                    .send(stream_ended(&thread, &subscription, "error", Some(&error)))
                    .await;
                let _ = stream_tx.send(json!({"type":"transcript-error","thread":thread,"subscription":subscription,"error":error})).await;
            }
        }
    });
    for (_, old) in map.drain() {
        // One that failed already said so: it takes no replace.
        let _ = old.replace.send(());
        let _ = old.task.await;
    }
    map.insert(subscription, Stream { task, replace });
    let mut ack = json!({"ok":true});
    if let Some(head) = head {
        ack["head"] = json!(head);
    }
    Ok(ack)
}

#[allow(clippy::too_many_arguments)]
async fn run_call(
    call: Call,
    socket: PathBuf,
    paths: Arc<Paths>,
    tx: mpsc::Sender<Value>,
    streams: Streams,
    presentation: Arc<std::sync::Mutex<crate::Presentation>>,
    looking: watch::Sender<bool>,
    hub_ready: watch::Sender<()>,
) {
    let result: Result<Value> = async {
        if std::env::var_os("TWR_BRIDGE_READ_ONLY").is_some() {
            anyhow::ensure!(matches!(call.method.as_str(), "hub.info" | "attention.list" | "thread.list"), "Inbox connections only read workspace summaries");
        }
        if call.method == "desktop.cli_plan" {
            let args: Vec<String> = serde_json::from_value(call.params["args"].clone())?;
            let workspace = call.params["workspace"].as_str().context("Workspace required")?;
            return Ok(json!(twr_core::app_commands::plan(&args, workspace)?));
        }
        if call.method == "desktop.parse_slash" {
            let line = call.params["line"].as_str().context("Command line required")?;
            return serde_json::to_value(twr_core::slash::parse(line).map_err(anyhow::Error::msg)?).map_err(Into::into);
        }
        if call.method == "desktop.slash_commands" {
            return Ok(json!(twr_core::slash::COMMANDS.iter().map(|(name,_,description,_)|json!({"id":name.trim_start_matches('/'),"title":description})).collect::<Vec<_>>()));
        }
        if call.method == "desktop.retry_attention" {
            let id=call.params["attn_id"].as_str().context("Request ID required")?;
            anyhow::ensure!(id.len()<=512,"Invalid request ID");
            presentation.lock().unwrap().retry_requests.insert(id.to_string());
            return Ok(json!({"ok":true}));
        }
        if call.method == "notify.looking" {
            looking.send_replace(call.params["looking"].as_bool().unwrap_or(false));
            return Ok(json!({"ok":true}));
        }
        if call.method == "desktop.preferences" {
            let mut p = presentation.lock().unwrap();
            if let Some(pins) = call.params["pins"].as_array() { p.pins = pins.iter().filter_map(|s| s.as_str().map(String::from)).take(1000).collect(); }
            p.held = call.params["held"].as_bool().unwrap_or(false);
            return Ok(json!({"ok":true}));
        }
        if call.method == "desktop.paths" {
            return Ok(json!({"config":paths.config_file,"data":paths.data_dir,"socket":socket,"workspace":paths.workspace_id(),"workspace_name":paths.display_name(),"version":twr_core::version(),"fold":FOLD}));
        }
        if call.method == "desktop.runner.use" || call.method == "desktop.runner.cancel" || call.method == "desktop.runner.status" {
            anyhow::ensure!(tokio::task::spawn_blocking(||twr_hub::local_agent(std::process::id()).is_none()).await?,"Runner controls are user-only");
            if call.method=="desktop.runner.use" {
                let binary=PathBuf::from(call.params["binary"].as_str().context("Bundled executable required")?);
                twr_link::bootstrap::start(&paths,&binary).await?;
            }
            let request=match call.method.as_str(){"desktop.runner.use"=>twr_link::service::Request::UseAsRunner,"desktop.runner.cancel"=>twr_link::service::Request::CancelPairing{session:call.params["session"].as_str().map(String::from)},_=>twr_link::service::Request::Status};
            // These paths identify the desktop device, including while viewing a remote hub.
            return twr_link::bootstrap::request(&paths,&request).await;
        }
        if call.method == "desktop.ensure_hub" {
            let config = Config::load_from(&paths)?;
            anyhow::ensure!(config.socket_path(&paths) == socket, "Configuration changed the socket. Reconnect to the workspace to use it.");
            let binary = PathBuf::from(call.params["binary"].as_str().context("Bundled executable required")?);
            let info = crate::runtime::ensure_hub(&paths, &socket, &binary).await?;
            // A hub answers on the socket now: loops waiting out a failed attempt try again.
            hub_ready.send_replace(());
            return Ok(info);
        }
        if call.method == "desktop.config.set" {
            use twr_core::config_edit::Scalar;
            let table: Vec<String> = serde_json::from_value(call.params["table"].clone())?;
            let key = call.params["key"].as_str().context("Setting key required")?;
            let value = match &call.params["value"] {
                Value::Bool(v) => Scalar::Bool(*v),
                Value::String(v) => Scalar::Str(v.clone()),
                Value::Number(v) => Scalar::Int(v.as_i64().context("Setting must be an integer")?),
                Value::Array(items) => Scalar::Strs(
                    items
                        .iter()
                        .map(|v| v.as_str().map(str::to_owned).context("A list setting takes only strings"))
                        .collect::<anyhow::Result<_>>()?,
                ),
                _ => anyhow::bail!("Setting must be a scalar or a list of strings"),
            };
            let table: Vec<&str> = table.iter().map(String::as_str).collect();
            twr_core::config_edit::write_key(&paths.config_file, &table, key, &value).map_err(anyhow::Error::msg)?;
            return Ok(json!({"ok":true}));
        }
        if call.method == "desktop.config.read" || call.method == "desktop.config.save" {
            if call.method == "desktop.config.read" {
                let content = match twr_core::config::read_locked(&paths.config_file, twr_core::config::CONFIG_LOCK_WAIT) {
                    Ok(s) => s,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(e) => return Err(e.into()),
                };
                let settings = Config::from_toml_str(&content).ok().map(|c| {
                    presentation.lock().unwrap().card_order = c.tui.card_order;
                    json!({
                    "default_runtime":c.default_runtime,
                    "threads":{"default_mode":c.threads.default_mode,"worktree":c.threads.worktree,"model":c.threads.model,"thinking":c.threads.thinking,"idle_compaction":c.threads.idle_compaction},
                    "trash":{"keep_days":c.trash.keep_days},"log":{"retention_days":c.log.retention_days,"archive":c.log.archive},
                    "stall_after_secs":c.stall_after_secs,"background_timeout_secs":c.background_timeout_secs,"wake_after_secs":c.wake_after_secs,"project_roots":c.project_roots,"default_project_roots":twr_core::config::DEFAULT_PROJECT_ROOTS,
                    "orchestrator":{"autostart":c.orchestrator.autostart},"codex":{"auto":c.codex.auto},"tui":{"card_order":c.tui.card_order,"suggest":c.tui.suggest,"suggest_model":c.tui.suggest_model,"summaries":c.tui.summaries,"summary_every_secs":c.tui.summary_every().as_secs(),"summary_every":c.tui.summary_every_span}
                })});
                return Ok(json!({"content":content,"hash":hex::encode(Sha256::digest(content.as_bytes())),"path":paths.config_file,"settings":settings}));
            }
            let content = call.params["content"].as_str().context("Configuration text required")?;
            let hash = call.params["hash"].as_str().context("Configuration revision required")?;
            twr_core::config_edit::write_text(&paths.config_file, content, hash).map_err(anyhow::Error::msg)?;
            return Ok(json!({"ok":true}));
        }
        if call.method == "desktop.subscribe" {
            return subscribe(&call.params, &socket, &tx, &streams).await;
        }
        crate::validate_call(&call.method, &call.params)?;
        if matches!(call.method.as_str(), "attention.respond" | "attention.dismiss") {
            let id = call.params["attn_id"].as_str().context("Request ID required")?;
            anyhow::ensure!(!presentation.lock().unwrap().incomplete.contains(id), "Load and review the full request before answering it.");
        }
        let cached = rpc_clients().lock().await.pop();
        let mut c = match cached {
            Some(c) => c,
            None => client(&socket).await.map_err(|e| unsent(e, call.once))?,
        };
        let mut params = call.params;
        if call.method == "memory.save" && params["rev"].as_str().is_none() {
            match c.call("memory.read", json!({"name":params["name"]})).await {
                Ok(_) => anyhow::bail!("This note already exists. Open it with Read / edit so its current revision is preserved."),
                Err(error) if error.downcast_ref::<twr_core::proto::RpcError>().is_some_and(|e| e.code == twr_core::proto::codes::NOT_FOUND) => {},
                Err(error) => return Err(error),
            }
        }
        if call.method == "thread.new" {
            let cwd = params.as_object_mut().and_then(|params| params.remove("desktop_cwd")).and_then(|value| value.as_str().map(String::from));
            if let Some(project) = params["project"].as_str() {
                params["project"] = json!(if let Some(cwd) = &cwd {
                    let base = std::path::Path::new(cwd);
                    anyhow::ensure!(base.is_absolute() && base.is_dir(), "Choose an existing absolute working directory.");
                    twr_core::paths::project_param_at(project, base)
                } else { twr_core::paths::project_param(project) });
            }
        }
        if call.method == "usage.threads" {
            if let Some(since) = params["since"].as_str() {
                params["since"] = json!(twr_core::usage::parse_since(since, std::time::SystemTime::now().into())?.to_rfc3339());
            }
        }
        let mut result = deliver(&mut c, &socket, &call.method, params, call.once).await?;
        // Hydrate historical transcript/event payloads as well as live subscriptions.
        if matches!(call.method.as_str(), "thread.events" | "thread.transcript") {
            if let Some(events) = result["events"].as_array_mut() {
                let original=std::mem::take(events);
                let total=original.len();
                let mut bytes=0;
                for mut ev in original {
                    if twr_core::blob::has_capped(&ev["data"]) {
                        let _ = tokio::time::timeout(Duration::from_secs(5), twr_core::blob::hydrate_deep(&mut ev["data"], &mut c)).await;
                    }
                    crate::present_event(&mut ev);
                    let size=serde_json::to_vec(&ev)?.len();
                    if !events.is_empty() && bytes+size>1024*1024 {break;}
                    bytes+=size;
                    events.push(ev);
                }
                if events.len()<total {
                    let next=events.last().and_then(|e|e["seq"].as_u64()).context("Transcript event sequence missing")?;
                    result["more"]=json!(true);
                    result["next"]=json!(next);
                    result["last_seq"]=json!(next);
                }
            }
        }
        let mut idle = rpc_clients().lock().await;
        if idle.len() < 8 { idle.push(c); }
        Ok(result)
    }.await;
    let response = match result {
        Ok(v) => json!({"id":call.id,"result":v}),
        Err(e) => {
            json!({"id":call.id,"error":format!("{e:#}"),"rpc_error":e.downcast_ref::<twr_core::proto::RpcError>()})
        }
    };
    let _ = tx.send(response).await;
}

/// Calls `method` with `params` on `c`, a connection to the hub at `socket`. A read whose
/// reply was lost, or a mutation the hub proved it never executed (it closed the connection
/// first: [`twr_core::client::HubClosed::resendable`], as a hub that is stopping does), is sent
/// again on a new connection (then `c`); an uncertain mutation never is. A `once` request is
/// never sent again, whatever happened: when the first attempt fails and the hub is known not
/// to have executed it, the error says `not sent` ([`unsent`]); else it is the usual one (it
/// may have been done).
async fn deliver(
    c: &mut Client,
    socket: &std::path::Path,
    method: &str,
    params: Value,
    once: bool,
) -> Result<Value> {
    let error = match c.call(method, params.clone()).await {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    if once {
        let not_done = error
            .downcast_ref::<twr_core::client::HubClosed>()
            .is_some_and(|closed| !closed.maybe_done);
        return Err(if not_done { unsent(error, true) } else { error });
    }
    let resend = error
        .downcast_ref::<twr_core::client::HubClosed>()
        .is_some_and(twr_core::client::HubClosed::resendable)
        || (error.downcast_ref::<twr_core::proto::RpcError>().is_none()
            && twr_core::devices::method_scope(method) == Some("read"));
    if !resend {
        return Err(error);
    }
    *c = client(socket).await?;
    c.call(method, params).await
}

/// `error`, for a request the hub did not get (or did not execute), marked as not sent when
/// the request is `once` (whose sender may then send it again itself).
fn unsent(error: anyhow::Error, once: bool) -> anyhow::Error {
    if once {
        error.context("not sent (a `once` request is never sent again)")
    } else {
        error
    }
}

/// The bridge for `workspace`, on stdin and stdout until stdin ends: what `twr-desktop-bridge
/// <workspace>` and `twr desktop-bridge <workspace>` run.
pub async fn run(workspace: String) -> Result<()> {
    // Before anything starts a hub: it must not inherit the app's crash handler.
    crate::runtime::forget_inherited_crash_handler();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    if std::env::var_os("TWR_MOBILE_TRANSPORT").is_some() {
        let line = lines
            .next_line()
            .await?
            .context("Mobile transport initialization required")?;
        anyhow::ensure!(
            line.len() <= 1024,
            "Invalid mobile transport initialization"
        );
        let init: Value = serde_json::from_str(&line)?;
        let token = init["device_token"]
            .as_str()
            .context("Device credential required")?;
        anyhow::ensure!(token.len() == 64, "Invalid device credential");
        let _ = DEVICE_TOKEN.set(token.to_owned());
    }
    // An id its starter held (the gateway's, the desktop app's: [`WORKSPACE_ID_ENV`]) by id
    // alone; a name the desktop app was given (`TWR_WORKSPACE`) as `-w` takes it.
    //
    // [`WORKSPACE_ID_ENV`]: twr_core::paths::WORKSPACE_ID_ENV
    let paths = Arc::new(Paths::from_env_selected(Some(&workspace))?);
    let config = Config::load_from(&paths);
    let socket = config
        .as_ref()
        .map(|c| c.socket_path(&paths))
        .unwrap_or_else(|_| paths.socket.clone());
    let (tx, mut rx) = mpsc::channel::<Value>(256);
    let (state_tx, state_rx) = watch::channel((0, Value::Null));
    let live: Live = Default::default();
    let writer = tokio::spawn(async move {
        let mut out = tokio::io::stdout();
        while let Some(value) = rx.recv().await {
            let mut line = serde_json::to_vec(&value)?;
            line.push(b'\n');
            out.write_all(&line).await?;
            out.flush().await?;
        }
        Ok::<_, anyhow::Error>(())
    });
    if let Err(error) = config {
        let _ = tx
            .send(json!({"type":"config-error","error":format!("{error:#}")}))
            .await;
    }
    let read_only = std::env::var_os("TWR_BRIDGE_READ_ONLY").is_some();
    let state_out = tx.clone();
    let state_pump =
        (!read_only).then(|| tokio::spawn(pump_state(state_rx, live.clone(), state_out)));
    let presentation = Arc::new(std::sync::Mutex::new(crate::Presentation::default()));
    // Each successful `desktop.ensure_hub` sends on it ([`retry_pause`]).
    let (hub_ready, _) = watch::channel(());
    let control = (!read_only).then(|| {
        tokio::spawn(control(
            socket.clone(),
            tx.clone(),
            state_tx,
            presentation.clone(),
            hub_ready.subscribe(),
            live,
        ))
    });
    let streams = Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
    let (looking_tx, looking_rx) = watch::channel(false);
    let looking = (!read_only).then(|| {
        tokio::spawn(looking_link(
            socket.clone(),
            looking_rx,
            hub_ready.subscribe(),
        ))
    });
    let mut calls = tokio::task::JoinSet::new();
    while let Some(line) = lines.next_line().await? {
        if line.len() > 16 * 1024 * 1024 {
            let _ = tx
                .send(json!({"type":"error","error":"Desktop request too large"}))
                .await;
            continue;
        }
        match serde_json::from_str::<Call>(&line) {
            Ok(call) => {
                // Bound in-flight work from the host. Never retry a mutation on a lost reply.
                if calls.len() >= 64 {
                    let _ = tx
                        .send(json!({"id":call.id,"error":"Too many pending operations"}))
                        .await;
                    continue;
                }
                calls.spawn(run_call(
                    call,
                    socket.clone(),
                    paths.clone(),
                    tx.clone(),
                    streams.clone(),
                    presentation.clone(),
                    looking_tx.clone(),
                    hub_ready.clone(),
                ));
            }
            Err(e) => {
                let _ = tx
                    .send(json!({"type":"error","error":format!("Invalid desktop request: {e}")}))
                    .await;
            }
        }
        while calls.try_join_next().is_some() {}
    }
    if let Some(task) = control {
        task.abort();
    }
    if let Some(task) = looking {
        task.abort();
    }
    if let Some(task) = state_pump {
        task.abort();
    }
    calls.abort_all();
    for (_, stream) in streams.lock().await.drain() {
        stream.task.abort();
    }
    drop(tx);
    writer.abort();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{net::UnixListener, task::JoinHandle, time::Instant};
    use twr_core::proto::{read_frame, write_frame, Request, Response};

    /// A hub on `listener` that answers every request as the user's and keeps each connection
    /// open: the methods it was asked, in order.
    fn answering_hub(listener: UnixListener) -> mpsc::UnboundedReceiver<String> {
        let (log, methods) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let log = log.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut read = tokio::io::BufReader::new(read);
                    while let Ok(Some(request)) = read_frame::<_, Request>(&mut read).await {
                        let _ = log.send(request.method);
                        let answer = Response::ok(request.id, json!({"identity": "user:test"}));
                        if write_frame(&mut write, &answer).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        methods
    }

    /// A hub on `listener` that answers `thread.subscribe` with `head` in its ack (none: an
    /// older hub's ack) and keeps the stream open, or closes it once acked for a thread named
    /// `broken`; every other request as the user's.
    fn subscribing_hub(listener: UnixListener, head: Option<u64>) {
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut read = tokio::io::BufReader::new(read);
                    while let Ok(Some(request)) = read_frame::<_, Request>(&mut read).await {
                        let answer = if request.method == "thread.subscribe" {
                            let thread = request.params["thread"].clone();
                            let mut ack = json!({"thread": thread, "since_seq": 0});
                            if let Some(h) = head {
                                ack["head"] = json!(h);
                            }
                            ack
                        } else {
                            json!({"identity": "user:test"})
                        };
                        let broken = request.params["thread"] == "broken";
                        if write_frame(&mut write, &Response::ok(request.id, answer))
                            .await
                            .is_err()
                        {
                            break;
                        }
                        if broken {
                            return;
                        }
                    }
                    // Kept open until the bridge closes it.
                    let mut rest = Vec::new();
                    let _ = tokio::io::AsyncReadExt::read_to_end(&mut read, &mut rest).await;
                });
            }
        });
    }

    /// A hub on `listener` whose first connection, past its `hello`, closes as a stopping hub
    /// does (request 0, `stopping`) at the next request, which it never executes; later
    /// connections answer every request as the user's. What each connection executed.
    fn stopping_hub(listener: UnixListener) -> Arc<std::sync::Mutex<Vec<Vec<String>>>> {
        let got: Arc<std::sync::Mutex<Vec<Vec<String>>>> = Default::default();
        let log = got.clone();
        tokio::spawn(async move {
            let mut first = true;
            while let Ok((stream, _)) = listener.accept().await {
                let stopping = std::mem::take(&mut first);
                let n = {
                    let mut got = log.lock().unwrap();
                    got.push(Vec::new());
                    got.len() - 1
                };
                let log = log.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut read = tokio::io::BufReader::new(read);
                    while let Ok(Some(request)) = read_frame::<_, Request>(&mut read).await {
                        if stopping && request.method != "hello" {
                            let gone = twr_core::proto::RpcError::new(
                                twr_core::proto::codes::STOPPING,
                                "the hub is stopping",
                            );
                            let _ = write_frame(&mut write, &Response::err(0, gone)).await;
                            return;
                        }
                        log.lock().unwrap()[n].push(request.method);
                        let answer = Response::ok(request.id, json!({"identity": "user:test"}));
                        if write_frame(&mut write, &answer).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        got
    }

    /// A request on a connection whose hub was stopping, and that never executed it: sent
    /// again on a new connection (a replacement hub) unless it is `once`, which fails with
    /// `not sent` and never reaches another connection.
    #[tokio::test]
    async fn a_once_request_is_never_sent_again() {
        for once in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("hub.sock");
            let got = stopping_hub(UnixListener::bind(&socket).unwrap());
            let mut c = client(&socket).await.unwrap();
            let result = deliver(&mut c, &socket, "say", json!({"text": "hi"}), once).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            let got = got.lock().unwrap().clone();
            if once {
                let e = format!("{:#}", result.unwrap_err());
                assert!(e.contains("not sent"), "{e}");
                assert_eq!(got, [vec!["hello".to_string()]], "no other connection");
            } else {
                result.unwrap();
                assert_eq!(
                    got,
                    [
                        vec!["hello".to_string()],
                        vec!["hello".into(), "say".into()]
                    ],
                    "sent again on a new connection"
                );
            }
        }
    }

    /// A `once` request the hub may have executed (it closed the connection after reading it
    /// whole, before answering) fails with the usual uncertain error, not `not sent`, and is
    /// not sent again either.
    #[tokio::test]
    async fn a_once_request_that_may_have_been_done_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let connections = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = connections.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut read = tokio::io::BufReader::new(read);
                    while let Ok(Some(request)) = read_frame::<_, Request>(&mut read).await {
                        if request.method != "hello" {
                            // Read whole, then gone without answering (a crash).
                            return;
                        }
                        let answer = Response::ok(request.id, json!({"identity": "user:test"}));
                        let _ = write_frame(&mut write, &answer).await;
                    }
                });
            }
        });
        let mut c = client(&socket).await.unwrap();
        let e = deliver(&mut c, &socket, "say", json!({}), true)
            .await
            .unwrap_err();
        let e = format!("{e:#}");
        assert!(!e.contains("not sent"), "{e}");
        assert!(e.contains("may have been done"), "{e}");
        assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// `"once"` is read beside `id`, `method` and `params`; absent, false.
    #[test]
    fn once_is_read_at_the_top_of_a_request() {
        let call: Call =
            serde_json::from_str(r#"{"id":1,"method":"m","params":{"once":true},"once":true}"#)
                .unwrap();
        assert!(call.once);
        let call: Call =
            serde_json::from_str(r#"{"id":1,"method":"m","params":{"once":true}}"#).unwrap();
        assert!(!call.once, "only at the top");
    }

    async fn message(rx: &mut mpsc::Receiver<Value>) -> Value {
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("a message")
            .unwrap()
    }

    /// The client switched A then B, and A's subscribe reached the bridge last: B's stream is
    /// replaced, and says so (`ended: replaced`) as its last message, so the client subscribes
    /// to B again. The ack carries the replay boundary (`head`) of the subscription it opened.
    #[tokio::test]
    async fn a_replaced_subscription_says_it_ended() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        subscribing_hub(UnixListener::bind(&socket).unwrap(), Some(7));
        let (tx, mut rx) = mpsc::channel(256);
        let streams: Streams = Default::default();
        let b = subscribe(
            &json!({"thread": "B", "subscription": "2"}),
            &socket,
            &tx,
            &streams,
        )
        .await
        .unwrap();
        assert_eq!(b, json!({"ok": true, "head": 7}));
        let a = subscribe(
            &json!({"thread": "A", "subscription": "1"}),
            &socket,
            &tx,
            &streams,
        )
        .await
        .unwrap();
        assert_eq!(a["head"], 7);
        assert_eq!(
            message(&mut rx).await,
            json!({"type": "thread", "thread": "B", "subscription": "2", "ended": "replaced"})
        );
        // B again: A's ends the same way, once.
        subscribe(
            &json!({"thread": "B", "subscription": "3"}),
            &socket,
            &tx,
            &streams,
        )
        .await
        .unwrap();
        assert_eq!(
            message(&mut rx).await,
            json!({"type": "thread", "thread": "A", "subscription": "1", "ended": "replaced"})
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(rx.try_recv().is_err(), "nothing more");
        assert_eq!(streams.lock().await.len(), 1);
    }

    /// A stream whose hub connection fails ends with `ended: error` (and the older
    /// `transcript-error`); replacing it later sends no second end. An older hub's ack has no
    /// `head`, nor then has the bridge's.
    #[tokio::test]
    async fn a_failed_subscription_ends_once_and_an_older_hub_has_no_head() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        subscribing_hub(UnixListener::bind(&socket).unwrap(), None);
        let (tx, mut rx) = mpsc::channel(256);
        let streams: Streams = Default::default();
        let ack = subscribe(
            &json!({"thread": "broken", "subscription": "1"}),
            &socket,
            &tx,
            &streams,
        )
        .await
        .unwrap();
        assert_eq!(ack, json!({"ok": true}));
        let end = message(&mut rx).await;
        assert_eq!(
            (
                end["type"].clone(),
                end["subscription"].clone(),
                end["ended"].clone()
            ),
            (json!("thread"), json!("1"), json!("error"))
        );
        assert!(end["error"].is_string(), "{end}");
        assert_eq!(message(&mut rx).await["type"], "transcript-error");
        subscribe(
            &json!({"thread": "A", "subscription": "2"}),
            &socket,
            &tx,
            &streams,
        )
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(rx.try_recv().is_err(), "one end only");
    }

    /// A hub on `listener` that closes each connection it accepts: when each came.
    fn failing_hub(listener: UnixListener) -> mpsc::UnboundedReceiver<Instant> {
        let (log, accepted) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let _ = log.send(Instant::now());
                drop(stream);
            }
        });
        accepted
    }

    fn control_loop(socket: PathBuf, hub_ready: watch::Receiver<()>) -> JoinHandle<()> {
        let (tx, mut rx) = mpsc::channel(256);
        tokio::spawn(async move { while rx.recv().await.is_some() {} });
        let (state, _) = watch::channel((0, Value::Null));
        tokio::spawn(control(
            socket,
            tx,
            state,
            Default::default(),
            hub_ready,
            Default::default(),
        ))
    }

    fn looking_loop(socket: PathBuf, hub_ready: watch::Receiver<()>) -> JoinHandle<()> {
        let (wanted, looking) = watch::channel(true);
        tokio::spawn(async move {
            let _wanted = wanted;
            looking_link(socket, looking, hub_ready).await
        })
    }

    /// Without a confirmation the pause is the whole delay, also once the bridge is ending (no
    /// busy loop); a confirmation during the attempt or the pause ends it at once, and only once.
    #[tokio::test(start_paused = true)]
    async fn a_hub_confirmation_ends_the_retry_pause_once() {
        let (ready, mut hub_ready) = watch::channel(());
        async fn paused(hub_ready: &mut watch::Receiver<()>) -> Duration {
            let start = Instant::now();
            retry_pause(hub_ready).await;
            start.elapsed()
        }
        assert_eq!(paused(&mut hub_ready).await, RETRY_DELAY);
        // Confirmed while the attempt ran.
        ready.send_replace(());
        assert_eq!(paused(&mut hub_ready).await, Duration::ZERO);
        // The next attempt marks it seen: failing again waits the delay.
        hub_ready.borrow_and_update();
        assert_eq!(paused(&mut hub_ready).await, RETRY_DELAY);
        // Confirmed during the pause.
        hub_ready.borrow_and_update();
        let later = ready.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            later.send_replace(());
        });
        assert_eq!(paused(&mut hub_ready).await, Duration::from_millis(300));
        hub_ready.borrow_and_update();
        drop(ready);
        assert_eq!(paused(&mut hub_ready).await, RETRY_DELAY);
    }

    /// A cold launch: the first attempt finds no hub; once `desktop.ensure_hub` has one answer,
    /// the control loop connects and projects its first state at once, not after the delay, on
    /// one subscription, which a later confirmation leaves alone.
    #[tokio::test]
    async fn the_first_state_follows_the_hub_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let (tx, mut rx) = mpsc::channel(256);
        let (state, mut first_state) = watch::channel((0, Value::Null));
        let (ready, _) = watch::channel(());
        let task = tokio::spawn(control(
            socket.clone(),
            tx,
            state,
            Default::default(),
            ready.subscribe(),
            Default::default(),
        ));
        let failed = rx.recv().await.unwrap();
        assert_eq!(failed["connected"], false, "{failed}");
        let mut methods = answering_hub(UnixListener::bind(&socket).unwrap());
        let confirmed = Instant::now();
        ready.send_replace(());
        tokio::time::timeout(Duration::from_secs(1), first_state.changed())
            .await
            .expect("the first state waited out the retry delay")
            .unwrap();
        assert!(confirmed.elapsed() < RETRY_DELAY / 2);
        assert_eq!(rx.recv().await.unwrap()["connected"], true);
        ready.send_replace(());
        tokio::time::sleep(Duration::from_millis(500)).await;
        let mut subscriptions = 0;
        while let Ok(method) = methods.try_recv() {
            subscriptions += usize::from(method == "control.subscribe");
        }
        assert_eq!(subscriptions, 1);
        assert!(rx.try_recv().is_err(), "the connection was not disturbed");
        task.abort();
    }

    /// An update pending in the state pump as the link drops is never written: not before the
    /// next connection's `connected: true` (the hub reconnected at once), nor after it, where
    /// it would pass for that connection's first state; nor one of a connection that is down.
    /// Each state written carries its connection's generation.
    #[tokio::test(start_paused = true)]
    async fn a_state_of_a_connection_gone_is_never_written() {
        let (tx, mut rx) = mpsc::channel(16);
        let (views, pending) = watch::channel((0, Value::Null));
        let live: Live = Default::default();
        let pump = tokio::spawn(pump_state(pending, live.clone(), tx));
        *live.lock().await = Some(1);
        views.send_replace((1, json!("first")));
        assert_eq!(
            rx.recv().await.unwrap(),
            json!({"type":"state","generation":1,"state":"first"})
        );
        views.send_replace((1, json!("stale")));
        *live.lock().await = None;
        *live.lock().await = Some(2);
        tokio::time::sleep(STATE_PUMP_DELAY * 3).await;
        assert!(
            rx.try_recv().is_err(),
            "a state of connection 1 was written"
        );
        views.send_replace((2, json!("snapshot")));
        assert_eq!(
            rx.recv().await.unwrap(),
            json!({"type":"state","generation":2,"state":"snapshot"})
        );
        views.send_replace((2, json!("late")));
        *live.lock().await = None;
        tokio::time::sleep(STATE_PUMP_DELAY * 3).await;
        assert!(rx.try_recv().is_err(), "a state was written while down");
        pump.abort();
    }

    /// A hub on `listener` that answers every request as the user's and closes each
    /// `control.subscribe` connection when `drop` is notified.
    fn dropping_hub(listener: UnixListener, drop: Arc<tokio::sync::Notify>) {
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let drop = drop.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut read = tokio::io::BufReader::new(read);
                    while let Ok(Some(request)) = read_frame::<_, Request>(&mut read).await {
                        let subscribe = request.method == "control.subscribe";
                        let answer = Response::ok(request.id, json!({"identity": "user:test"}));
                        if write_frame(&mut write, &answer).await.is_err() {
                            break;
                        }
                        if subscribe {
                            drop.notified().await;
                            return;
                        }
                    }
                });
            }
        });
    }

    /// Each hub connection is a generation, counted up from 1: its `connected: true`, the
    /// states projected from it, and the `connected: false` of its loss carry it.
    #[tokio::test]
    async fn each_hub_connection_is_a_new_generation() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let drop = Arc::new(tokio::sync::Notify::new());
        dropping_hub(UnixListener::bind(&socket).unwrap(), drop.clone());
        let (tx, mut rx) = mpsc::channel(256);
        let (state, mut views) = watch::channel((0, Value::Null));
        let (ready, _) = watch::channel(());
        let live: Live = Default::default();
        let task = tokio::spawn(control(
            socket,
            tx,
            state,
            Default::default(),
            ready.subscribe(),
            live.clone(),
        ));
        let within = Duration::from_secs(5);
        async fn next(rx: &mut mpsc::Receiver<Value>) -> Value {
            tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .unwrap()
                .unwrap()
        }
        let up = next(&mut rx).await;
        assert_eq!(
            (up["connected"].clone(), up["generation"].clone()),
            (json!(true), json!(1))
        );
        tokio::time::timeout(within, views.wait_for(|v| v.0 == 1))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(*live.lock().await, Some(1));
        drop.notify_waiters();
        let down = next(&mut rx).await;
        assert_eq!(
            (down["connected"].clone(), down["generation"].clone()),
            (json!(false), json!(1))
        );
        ready.send_replace(());
        let up = next(&mut rx).await;
        assert_eq!(
            (up["connected"].clone(), up["generation"].clone()),
            (json!(true), json!(2))
        );
        tokio::time::timeout(within, views.wait_for(|v| v.0 == 2))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(*live.lock().await, Some(2));
        task.abort();
    }

    /// Each loop tries a hub that keeps failing once per delay, and once more at once for each
    /// confirmation, never two attempts together.
    #[tokio::test]
    async fn a_failing_hub_is_retried_after_the_delay() {
        async fn check(spawn: fn(PathBuf, watch::Receiver<()>) -> JoinHandle<()>) {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("hub.sock");
            let mut accepted = failing_hub(UnixListener::bind(&socket).unwrap());
            let (ready, _) = watch::channel(());
            let task = spawn(socket, ready.subscribe());
            async fn next(
                accepted: &mut mpsc::UnboundedReceiver<Instant>,
                within: Duration,
            ) -> Option<Instant> {
                tokio::time::timeout(within, accepted.recv())
                    .await
                    .ok()
                    .flatten()
            }
            next(&mut accepted, Duration::from_secs(1)).await.unwrap();
            tokio::time::sleep(Duration::from_millis(300)).await;
            let confirmed = Instant::now();
            ready.send_replace(());
            let early = next(&mut accepted, Duration::from_secs(1)).await.unwrap();
            assert!(early - confirmed < RETRY_DELAY / 4);
            assert!(next(&mut accepted, RETRY_DELAY * 3 / 4).await.is_none());
            let late = next(&mut accepted, Duration::from_secs(1)).await.unwrap();
            assert!(late - early >= RETRY_DELAY, "{:?}", late - early);
            task.abort();
        }
        tokio::join!(check(control_loop), check(looking_loop));
    }
}

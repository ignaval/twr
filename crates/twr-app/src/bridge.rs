//! Private stdio bridge. Uses the same peer-credential check, protocol handshake, fold hash,
//! and reducers as twr's CLI. Losing this process never stops the independent hub.
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{num::NonZeroU64, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore},
    time::Instant,
};
use twr_core::{
    client::{Client, PendingSend},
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
    /// `"hub":"<hub session>"` beside `id`, `method` and `params`: sent only over a connection
    /// to that very hub process ([`acquire`], [`same_hub`]), the one whose `connection` and
    /// `state` lines carried it; to no other, never.
    #[serde(default)]
    hub: Option<String>,
    /// Time from receipt through processing the hub reply, in milliseconds. Implies one delivery attempt.
    #[serde(default, deserialize_with = "positive_deadline")]
    deadline_ms: Option<NonZeroU64>,
    /// Assigned in the stdin reader before a subscribe can start.
    #[serde(skip)]
    subscribe_sequence: u64,
}

const MAX_DEADLINE_MS: u64 = 600_000;
const MAX_CALLS: usize = 64;

fn positive_deadline<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<NonZeroU64>, D::Error> {
    NonZeroU64::deserialize(d).map(Some)
}

impl Call {
    fn forwards_to_hub(&self) -> bool {
        self.method == "desktop.subscribe"
            || (!self.method.starts_with("desktop.") && self.method != "notify.looking")
    }

    fn deadline(&self, received: Instant) -> Option<Instant> {
        self.deadline_ms
            .map(|ms| received + Duration::from_millis(ms.get().min(MAX_DEADLINE_MS)))
    }
}

async fn before_deadline<T>(
    deadline: Option<Instant>,
    send: &PendingSend,
    work: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let Some(deadline) = deadline else {
        return work.await;
    };
    tokio::pin!(work);
    let expired = || {
        if send.write_started() {
            anyhow::anyhow!("delivery unknown: deadline exceeded")
        } else {
            anyhow::anyhow!("not sent: deadline exceeded")
        }
    };
    if Instant::now() >= deadline {
        return Err(expired());
    }
    tokio::select! {
        biased;
        () = tokio::time::sleep_until(deadline) => Err(expired()),
        result = &mut work => if Instant::now() >= deadline { Err(expired()) } else { result },
    }
}

/// Forwarded calls registered before the bridge reads the next stdin line.
#[derive(Clone, Default)]
struct PendingCalls(Arc<std::sync::Mutex<std::collections::HashMap<u64, Arc<PendingSend>>>>);

struct PendingCall {
    calls: PendingCalls,
    id: u64,
    send: Arc<PendingSend>,
}

impl PendingCalls {
    fn register(&self, id: u64, deadline: Option<Instant>) -> Result<PendingCall> {
        use std::collections::hash_map::Entry;
        let mut calls = self.0.lock().unwrap();
        let Entry::Vacant(entry) = calls.entry(id) else {
            anyhow::bail!("not sent: a request with this ID is still pending");
        };
        let send = entry.insert(Arc::new(PendingSend::new(deadline))).clone();
        Ok(PendingCall {
            calls: self.clone(),
            id,
            send,
        })
    }

    fn cancel(&self, params: &Value) -> Result<Value> {
        let id = params["id"].as_u64().context("Request ID required")?;
        let calls = self.0.lock().unwrap();
        Ok(json!({"cancelled": calls.get(&id).is_some_and(|send| send.cancel())}))
    }
}

impl Drop for PendingCall {
    fn drop(&mut self) {
        self.calls.0.lock().unwrap().remove(&self.id);
    }
}

/// An authenticated RPC connection to a hub: the hub session its `hello` named (none: a hub
/// from before `hub_session`), and the control epoch it was made in ([`Pool`]).
struct Rpc {
    c: Client,
    hub: Option<String>,
    epoch: u64,
}

impl Rpc {
    /// A new connection to the hub at `socket`, stamped with `epoch`.
    async fn open(socket: &std::path::Path, epoch: u64) -> Result<Rpc> {
        let (c, hello) = connect(socket).await?;
        Ok(Rpc {
            c,
            hub: hub_session(&hello),
            epoch,
        })
    }
}

/// The hub session a `hello` (or `hub.info`) names: the identity of that one hub process.
fn hub_session(answer: &Value) -> Option<String> {
    answer["hub_session"].as_str().map(str::to_owned)
}

// Each bridge serves one workspace. Reuse authenticated RPC connections; keep
// streams on their own sockets and permit concurrent long operations.
/// Idle RPC connections to reuse, at most [`Pool::MAX`]. Each is stamped with the control
/// epoch it was made in, which [`control`] renews ([`Pool::renew`]) each time its connection
/// comes up or is lost: one of an older epoch (made before the hub was lost or replaced, and
/// in use meanwhile) is dropped, never put back nor handed out again.
struct Pool {
    idle: std::sync::Mutex<Vec<Rpc>>,
    epoch: std::sync::atomic::AtomicU64,
}

impl Pool {
    const MAX: usize = 8;

    const fn new() -> Pool {
        Pool {
            idle: std::sync::Mutex::new(Vec::new()),
            epoch: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// The epoch a connection made now is stamped with.
    fn epoch(&self) -> u64 {
        self.epoch.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A new epoch: every connection idle or in use now is of an older one.
    fn renew(&self) {
        self.epoch.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.idle.lock().unwrap().clear();
    }

    /// An idle connection of this epoch, if one is.
    fn take(&self) -> Option<Rpc> {
        let mut idle = self.idle.lock().unwrap();
        let epoch = self.epoch();
        while let Some(rpc) = idle.pop() {
            if rpc.epoch == epoch {
                return Some(rpc);
            }
        }
        None
    }

    /// `rpc`, done with and fit for another request, kept while it is of this epoch and
    /// there is room; else dropped.
    fn put(&self, rpc: Rpc) {
        let mut idle = self.idle.lock().unwrap();
        if rpc.epoch == self.epoch() && idle.len() < Pool::MAX {
            idle.push(rpc);
        }
    }
}

static RPC_POOL: Pool = Pool::new();
static DEVICE_TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();

async fn client(socket: &std::path::Path) -> Result<Client> {
    Ok(connect(socket).await?.0)
}

/// A new authenticated connection to the hub at `socket`, and its `hello` answer.
async fn connect(socket: &std::path::Path) -> Result<(Client, Value)> {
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
    Ok((c, hello))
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

/// The projected state of the hub connection it is of, by that connection's generation and
/// the hub session it reached ([`control`]).
#[derive(Clone, Default)]
struct View {
    generation: u64,
    hub: Option<String>,
    state: Value,
}

impl View {
    /// A `type` line (`connection`, `state`) of this view's connection, `hub` with it when its
    /// hub named its session.
    fn line(&self, mut line: Value) -> Value {
        line["generation"] = json!(self.generation);
        if let Some(hub) = &self.hub {
            line["hub"] = json!(hub);
        }
        line
    }
}

/// The generation of the hub connection that is up now (none: between two), shared by
/// [`control`] and [`pump_state`]. Each holds it while it writes: a `state` line goes out only
/// while its connection is the one up, so no line of an older connection comes after a later
/// connection's `connected: true`, nor after its own `connected: false`.
type Live = Arc<tokio::sync::Mutex<Option<u64>>>;

/// How long the state pump gathers changes before it writes the latest.
const STATE_PUMP_DELAY: Duration = Duration::from_millis(40);

/// Writes the latest state (`{"type":"state","generation":N,"hub":…,"state":…}`) at most every
/// [`STATE_PUMP_DELAY`], while its connection is the one up ([`Live`]): one of a connection
/// gone, or replaced meanwhile, is dropped (the new connection sends its own snapshot).
async fn pump_state(mut views: watch::Receiver<View>, live: Live, out: mpsc::Sender<Value>) {
    while views.changed().await.is_ok() {
        tokio::time::sleep(STATE_PUMP_DELAY).await;
        let view = views.borrow_and_update().clone();
        let live = live.lock().await;
        if *live != Some(view.generation) {
            continue;
        }
        if out
            .send(view.line(json!({"type":"state","state":view.state})))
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
/// 0 before the first). `connected: true` and its states carry its hub's session (`hub`), as
/// that connection's `hello` named it. Each change renews the RPC pool's epoch ([`Pool`]).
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
            let (mut c, hello) = connect(&socket).await?;
            let mut hub = hub_session(&hello);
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
                    let (again, hello) = connect(&socket).await?;
                    c = again;
                    hub = hub_session(&hello);
                    sub = c
                        .subscribe("control.subscribe", json!({"since":0,"compact":true}))
                        .await?;
                }
            }
            generation += 1;
            let view = View { generation, hub, state: Value::Null };
            {
                let mut up = live.lock().await;
                RPC_POOL.renew();
                *up = Some(generation);
                tx.send(view.line(json!({"type":"connection","connected":true})))
                    .await?;
            }
            let shown = |state: &Value| View { state: state.clone(), ..view.clone() };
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
            state.send_replace(shown(&displayed));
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
                    if next != displayed { displayed = next; state.send_replace(shown(&displayed)); }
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
                state.send_replace(shown(&displayed));
                tx.send(json!({"type":"control","event":item.event,"gseq":item.gseq}))
                    .await?;
            }
            anyhow::bail!("Hub connection closed; reconnecting")
        }
        .await;
        if let Err(e) = result {
            let mut up = live.lock().await;
            RPC_POOL.renew();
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

/// The one visible transcript, with subscription attempts ordered by arrival on stdin.
#[derive(Default)]
struct Transcript {
    preflight: tokio::sync::Mutex<()>,
    active: std::sync::Mutex<ActiveStream>,
}

#[derive(Default)]
struct ActiveStream {
    sequence: u64,
    stream: Option<Stream>,
}

type Streams = Arc<Transcript>;

struct Stream {
    task: tokio::task::JoinHandle<()>,
    replaced: Value,
    // Serializes the actual enqueue with replacement. Capacity is obtained independently.
    ended: Arc<std::sync::Mutex<bool>>,
}

impl Stream {
    fn replace(self, permit: mpsc::Permit<'_, Value>) {
        let mut ended = self.ended.lock().unwrap();
        if !*ended {
            *ended = true;
            permit.send(self.replaced);
        }
        self.task.abort();
    }
}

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
///   later-arriving `desktop.subscribe` takes over. If it commits first, this terminal
///   message can precede the older subscription's ack. A client that sees its current
///   subscription replaced subscribes again. The other terminal message is
///   `{"type":"thread","thread","subscription","ended":"error","error":"…"}` when its hub
///   connection failed, followed for older clients by
///   `{"type":"transcript-error","thread","subscription","error"}` as before. (These have no
///   `event`: an older client that reads only `event`s passes over them.)
async fn subscribe(
    call: Call,
    socket: &std::path::Path,
    tx: &mpsc::Sender<Value>,
    streams: &Streams,
    pending: Option<PendingCall>,
    slot: OwnedSemaphorePermit,
    deadline: Option<Instant>,
) {
    let default_send = PendingSend::default();
    let send = pending.as_ref().map_or(&default_send, |p| &*p.send);
    let prepared = before_deadline(deadline, send, async {
        let thread = call.params["thread"].as_str().context("Thread required")?;
        let since = call.params["since"].as_u64().unwrap_or(0);
        let subscription = call.params["subscription"]
            .as_str()
            .context("Subscription ID required")?;
        let (_preflight, rpc) = send
            .before_send(async {
                let preflight = streams.preflight.lock().await;
                let rpc = Rpc::open(socket, RPC_POOL.epoch()).await?;
                same_hub(&rpc, call.hub.as_deref())?;
                Ok((preflight, rpc))
            })
            .await?;
        let hydrate = send.before_send(client(socket)).await?;
        let sub = rpc
            .c
            .subscribe_guarded(
                "thread.subscribe",
                json!({"thread":thread,"since_seq":since}),
                send,
            )
            .await?;
        Ok((thread, subscription, sub, hydrate))
    })
    .await;
    drop(slot);

    let prepared = async {
        let (thread, subscription, sub, hydrate) = prepared?;
        // Reserve the end and reply together. If this times out, dropping the pending
        // hub stream closes its socket while the visible transcript keeps running.
        let permits =
            before_deadline(deadline, send, async { Ok(tx.reserve_many(2).await?) }).await?;
        Ok((thread, subscription, sub, hydrate, permits))
    }
    .await;
    let wrote = send.write_started();
    let send = pending.as_ref().map(|p| p.send.clone());
    drop(pending);
    let prepared = send
        .as_deref()
        .map_or(Ok(()), PendingSend::check)
        .and(prepared);
    let (thread, subscription, mut sub, mut hydrate, mut permits) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            let error = if wrote { error } else { unsent(error) };
            let _ = tx.send(reply(call.id, Err(error))).await;
            return;
        }
    };

    let mut ack = json!({"ok":true});
    if let Some(head) = sub.ack().get("head").and_then(Value::as_u64) {
        ack["head"] = json!(head);
    }
    let replaced = stream_ended(thread, subscription, "replaced", None);
    let mut active = streams.active.lock().unwrap();
    if call.subscribe_sequence <= active.sequence {
        // A later arrival committed first. This subscription is already replaced.
        permits.next().unwrap().send(replaced);
        permits.next().unwrap().send(reply(call.id, Ok(ack)));
        return;
    }
    if let Some(old) = active.stream.take() {
        old.replace(permits.next().unwrap());
    }
    permits.next().unwrap().send(reply(call.id, Ok(ack)));

    let thread = thread.to_owned();
    let subscription = subscription.to_owned();
    let stream_tx = tx.clone();
    let stream_socket = socket.to_path_buf();
    let ended = Arc::new(std::sync::Mutex::new(false));
    let stream_ended_flag = ended.clone();
    let task = tokio::spawn(async move {
        let events: Result<()> = async {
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
                let line = json!({"type":"thread","thread":thread,"subscription":subscription,"event":event});
                let permit = stream_tx.reserve().await?;
                let ended = stream_ended_flag.lock().unwrap();
                if *ended {
                    return Ok(());
                }
                permit.send(line);
            }
            anyhow::bail!("Transcript connection closed")
        }
        .await;
        if let Err(e) = events {
            let Ok(mut permits) = stream_tx.reserve_many(2).await else {
                return;
            };
            let mut ended = stream_ended_flag.lock().unwrap();
            if !*ended {
                *ended = true;
                let error = e.to_string();
                permits.next().unwrap().send(stream_ended(
                    &thread,
                    &subscription,
                    "error",
                    Some(&error),
                ));
                permits.next().unwrap().send(json!({"type":"transcript-error","thread":thread,"subscription":subscription,"error":error}));
            }
        }
    });
    active.sequence = call.subscribe_sequence;
    active.stream = Some(Stream {
        task,
        replaced,
        ended,
    });
}

#[allow(clippy::too_many_arguments)]
async fn run_call(
    call: Call,
    pending: Option<PendingCall>,
    deadline: Option<Instant>,
    slot: OwnedSemaphorePermit,
    socket: PathBuf,
    paths: Arc<Paths>,
    tx: mpsc::Sender<Value>,
    streams: Streams,
    presentation: Arc<std::sync::Mutex<crate::Presentation>>,
    looking: watch::Sender<bool>,
    hub_ready: watch::Sender<()>,
) {
    if call.method == "desktop.subscribe" && std::env::var_os("TWR_BRIDGE_READ_ONLY").is_none() {
        return subscribe(call, &socket, &tx, &streams, pending, slot, deadline).await;
    }
    let default_send = PendingSend::default();
    let send = pending.as_ref().map_or(&default_send, |p| &*p.send);
    let once = call.once || deadline.is_some();
    let forwards = call.forwards_to_hub();
    let result: Result<Value> = async {
        send.check()?;
        if std::env::var_os("TWR_BRIDGE_READ_ONLY").is_some() {
            anyhow::ensure!(matches!(call.method.as_str(), "hub.info" | "attention.list" | "thread.list"), "inbox connections only read workspace summaries");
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
        crate::validate_call(&call.method, &call.params)?;
        if matches!(call.method.as_str(), "attention.respond" | "attention.dismiss") {
            let id = call.params["attn_id"].as_str().context("Request ID required")?;
            anyhow::ensure!(!presentation.lock().unwrap().incomplete.contains(id), "Load and review the full request before answering it.");
        }
        let requested_turn = call.params["turn"].as_u64();
        let (c, result, reusable) = before_deadline(deadline, send, async {
            let mut c = acquire(&RPC_POOL, &socket, call.hub.as_deref(), send).await?;
            let mut params = call.params;
            if call.method == "memory.save" && params["rev"].as_str().is_none() {
                match send.before_send(c.c.call("memory.read", json!({"name":params["name"]}))).await {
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
            let mut result = deliver(&mut c, &socket, &call.method, params, once, call.hub.as_deref(), send).await?;
            // A hydration that failed or timed out may leave a reply unread on `c`: not reused.
            let mut reusable = true;
            // Hydrate historical transcript/event payloads as well as live subscriptions.
            if matches!(call.method.as_str(), "thread.events" | "thread.transcript") {
                if let Some(events) = result["events"].as_array_mut() {
                    let original=std::mem::take(events);
                    let total=original.len();
                    let mut bytes=0;
                    for mut ev in original {
                        if reusable && twr_core::blob::has_capped(&ev["data"]) {
                            let hydrated = tokio::time::timeout(Duration::from_secs(5), twr_core::blob::hydrate_deep(&mut ev["data"], &mut c.c)).await;
                            reusable = matches!(hydrated, Ok(Ok(_)));
                        }
                        crate::present_event(&mut ev);
                        let size=serde_json::to_vec(&ev)?.len();
                        if !events.is_empty() && bytes+size>1024*1024 {break;}
                        bytes+=size;
                        events.push(ev);
                    }
                    if events.len()<total {
                        let next=events.last().and_then(|e|e["seq"].as_u64()).context("Transcript event sequence missing")?;
                        let turns: std::collections::HashSet<_> = events.iter()
                            .filter_map(|e| e["turn"].as_u64()).chain(requested_turn).collect();
                        if let Some(phased) = result["phased_turns"].as_array_mut() {
                            phased.retain(|t| t.as_u64().is_some_and(|t| turns.contains(&t)));
                        }
                        result["more"]=json!(true);
                        result["next"]=json!(next);
                        result["last_seq"]=json!(next);
                    }
                }
            }
            Ok((c, result, reusable))
        }).await?;
        if reusable { RPC_POOL.put(c); }
        Ok(result)
    }.await;
    // Remove the id before checking the final mark: an accepted cancellation wins even
    // when the attempt ended before it could write (e.g. a failed hello).
    let wrote = send.write_started();
    let send = pending.as_ref().map(|p| p.send.clone());
    drop(pending);
    let result = send
        .as_deref()
        .map_or(Ok(()), PendingSend::check)
        .and(result)
        .map_err(|e| if forwards && !wrote { unsent(e) } else { e });
    drop(slot);
    let _ = tx.send(reply(call.id, result)).await;
}

fn reply(id: u64, result: Result<Value>) -> Value {
    match result {
        Ok(v) => json!({"id":id,"result":v}),
        Err(e) => {
            json!({"id":id,"error":format!("{e:#}"),"rpc_error":e.downcast_ref::<twr_core::proto::RpcError>()})
        }
    }
}

/// Calls `method` with `params` on `c`, a connection to the hub at `socket`. A read whose
/// reply was lost, or a mutation the hub proved it never executed (it closed the connection
/// first: [`twr_core::client::HubClosed::resendable`], as a hub that is stopping does), is sent
/// again on a new connection (then `c`); an uncertain mutation never is. A `once` request is
/// never sent again. Once its guarded write has started, a refusal is returned as an error
/// from the hub. With `hub`, a new connection is used only when it reached that hub
/// ([`same_hub`]).
async fn deliver(
    c: &mut Rpc,
    socket: &std::path::Path,
    method: &str,
    params: Value,
    once: bool,
    hub: Option<&str>,
    send: &PendingSend,
) -> Result<Value> {
    same_hub(c, hub)?;
    let error = match c.c.call_guarded(method, params.clone(), send).await {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    send.check()?;
    if once {
        if send.write_started() {
            if let Some(refusal) = error
                .downcast_ref::<twr_core::client::HubClosed>()
                .and_then(|closed| closed.said.as_ref())
            {
                return Err(refusal.clone().into());
            }
        }
        return Err(error);
    }
    let resend = error
        .downcast_ref::<twr_core::client::HubClosed>()
        .is_some_and(twr_core::client::HubClosed::resendable)
        || (error.downcast_ref::<twr_core::proto::RpcError>().is_none()
            && twr_core::devices::method_scope(method) == Some("read"));
    if !resend {
        return Err(error);
    }
    *c = send
        .before_send(async {
            let rpc = Rpc::open(socket, c.epoch).await?;
            same_hub(&rpc, hub)?;
            Ok(rpc)
        })
        .await?;
    c.c.call_guarded(method, params, send).await
}

/// A connection for a request, `hub` its hub session if it names one: an idle one of this
/// epoch to that hub ([`Pool::take`]; another hub's is dropped), else a new one, checked on
/// its own `hello` before anything is sent over it ([`same_hub`]). No connection: the error
/// says `not sent` ([`unsent`]). An accepted cancellation also
/// ends acquisition with a `not sent` error.
async fn acquire(
    pool: &Pool,
    socket: &std::path::Path,
    hub: Option<&str>,
    send: &PendingSend,
) -> Result<Rpc> {
    send.before_send(async {
        while let Some(rpc) = pool.take() {
            if same_hub(&rpc, hub).is_ok() {
                return Ok(rpc);
            }
        }
        let rpc = Rpc::open(socket, pool.epoch()).await.map_err(unsent)?;
        if let Err(e) = same_hub(&rpc, hub) {
            pool.put(rpc);
            return Err(e);
        }
        Ok(rpc)
    })
    .await
}

/// Whether `rpc` is a connection to the hub session `hub` (none: to any hub). A request bound
/// to a hub that is not this connection's is never written to it: the error says `not sent`
/// and `hub changed`, so its sender knows no other hub got it.
fn same_hub(rpc: &Rpc, hub: Option<&str>) -> Result<()> {
    match hub {
        Some(want) if rpc.hub.as_deref() != Some(want) => anyhow::bail!(
            "not sent: hub changed (the request was for hub {want}; the hub answering now is {})",
            rpc.hub.as_deref().unwrap_or("one that names no session")
        ),
        _ => Ok(()),
    }
}

/// Mark a request whose write did not start.
fn unsent(error: anyhow::Error) -> anyhow::Error {
    if format!("{error:#}").starts_with("not sent: ") {
        error
    } else {
        error.context("not sent")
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
    // Reserve room for cancellation acknowledgments even when RPC replies and events fill up.
    let (cancel_tx, mut cancel_rx) = mpsc::channel(MAX_CALLS);
    let (state_tx, state_rx) = watch::channel(View::default());
    let live: Live = Default::default();
    let writer = tokio::spawn(async move {
        let mut out = tokio::io::stdout();
        loop {
            let value = tokio::select! {
                Some(value) = rx.recv() => value,
                Some(value) = cancel_rx.recv() => value,
                else => break,
            };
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
    let streams = Streams::default();
    let (looking_tx, looking_rx) = watch::channel(false);
    let looking = (!read_only).then(|| {
        tokio::spawn(looking_link(
            socket.clone(),
            looking_rx,
            hub_ready.subscribe(),
        ))
    });
    let result = read_calls(
        lines,
        socket,
        paths,
        tx.clone(),
        cancel_tx,
        streams.clone(),
        presentation,
        looking_tx,
        hub_ready,
    )
    .await;
    if let Some(task) = control {
        task.abort();
    }
    if let Some(task) = looking {
        task.abort();
    }
    if let Some(task) = state_pump {
        task.abort();
    }
    if let Some(stream) = streams.active.lock().unwrap().stream.take() {
        stream.task.abort();
    }
    drop(tx);
    writer.abort();
    result
}

#[allow(clippy::too_many_arguments)]
async fn read_calls(
    mut lines: tokio::io::Lines<impl tokio::io::AsyncBufRead + Unpin>,
    socket: PathBuf,
    paths: Arc<Paths>,
    tx: mpsc::Sender<Value>,
    cancel_tx: mpsc::Sender<Value>,
    streams: Streams,
    presentation: Arc<std::sync::Mutex<crate::Presentation>>,
    looking_tx: watch::Sender<bool>,
    hub_ready: watch::Sender<()>,
) -> Result<()> {
    let mut calls = tokio::task::JoinSet::new();
    let pending = PendingCalls::default();
    let slots = Arc::new(Semaphore::new(MAX_CALLS));
    let mut subscribe_sequence = 0;
    while let Some(line) = lines.next_line().await? {
        let received = Instant::now();
        while calls.try_join_next().is_some() {}
        if line.len() > 16 * 1024 * 1024 {
            let _ =
                tx.try_send(json!({"type":"error","error":"not sent: desktop request too large"}));
            continue;
        }
        match serde_json::from_str::<Call>(&line) {
            Ok(mut call) => {
                if call.method == "desktop.subscribe" {
                    subscribe_sequence += 1;
                    call.subscribe_sequence = subscribe_sequence;
                }
                if call.method == "desktop.cancel" {
                    let result = pending.cancel(&call.params);
                    let _ = cancel_tx.try_send(reply(call.id, result));
                    continue;
                }
                // Bound both the work in flight and completed calls waiting to reply.
                // Neither limit can delay the next cancellation. Immediate replies are
                // best-effort when the host stops reading and fills the output queue.
                let slot = (calls.len() < 2 * MAX_CALLS)
                    .then(|| slots.clone().try_acquire_owned().ok())
                    .flatten();
                let Some(slot) = slot else {
                    let _ = tx.try_send(
                        json!({"id":call.id,"error":"not sent: too many pending operations"}),
                    );
                    continue;
                };
                let deadline = call.deadline(received);
                let request = if call.forwards_to_hub() {
                    match pending.register(call.id, deadline) {
                        Ok(request) => Some(request),
                        Err(e) => {
                            let _ = tx.try_send(reply(call.id, Err(e)));
                            continue;
                        }
                    }
                } else {
                    None
                };
                calls.spawn(run_call(
                    call,
                    request,
                    deadline,
                    slot,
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
                let _ = tx.try_send(
                    json!({"type":"error","error":format!("not sent: invalid desktop request: {e}")}),
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{net::UnixListener, task::JoinHandle};
    use twr_core::proto::{read_frame, write_frame, Request, Response};

    #[tokio::test]
    async fn bridge_local_errors_do_not_promise_a_request_was_unsent() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("missing.sock");
        let (mut input, stdin) = tokio::io::duplex(1024);
        let (tx, mut replies) = mpsc::channel(4);
        let (cancel_tx, mut cancellations) = mpsc::channel(4);
        let reader = tokio::spawn(read_calls(
            BufReader::new(stdin).lines(),
            socket,
            Arc::new(Paths::with_home(dir.path())),
            tx,
            cancel_tx,
            Default::default(),
            Default::default(),
            watch::channel(false).0,
            watch::channel(()).0,
        ));
        for request in [
            json!({"id":1,"method":"desktop.config.save","deadline_ms":1000}),
            json!({"id":2,"method":"desktop.cancel"}),
            json!({"id":3,"method":"hub.info","hub":"local-error-test"}),
        ] {
            input
                .write_all(format!("{request}\n").as_bytes())
                .await
                .unwrap();
        }
        let cancel = message(&mut cancellations).await;
        assert_eq!(cancel["id"], 2);
        assert!(!cancel["error"].as_str().unwrap().starts_with("not sent: "));
        let mut results = [message(&mut replies).await, message(&mut replies).await];
        results.sort_unstable_by_key(|reply| reply["id"].as_u64());
        assert_eq!(results[0]["error"], "Configuration text required");
        assert!(results[1]["error"]
            .as_str()
            .unwrap()
            .starts_with("not sent: "));
        drop(input);
        reader.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn bridge_forwards_final_lookup_and_speech_follow() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let requests = [
            (
                "thread.first_final",
                json!({"thread":"c1","turn":1,"item":"A"}),
                json!({"seq":42}),
            ),
            (
                "speech.request",
                json!({"thread":"c1","follow":true,"turn":1,"after":42,"attachment":"a"}),
                json!({"following":true}),
            ),
            (
                "speech.status",
                Value::Null,
                json!({"features":["follow","attachment","follow-after"]}),
            ),
        ];
        let expected = requests.clone();
        let hub = tokio::spawn(async move {
            for (id, (method, params, answer)) in (1..).zip(expected) {
                let (stream, _) = listener.accept().await.unwrap();
                let (read, mut write) = stream.into_split();
                let mut read = BufReader::new(read);
                let hello = read_frame::<_, Request>(&mut read).await.unwrap().unwrap();
                assert_eq!(hello.method, "hello");
                let session = format!("final-lookup-test-{id}");
                let hello = Response::ok(
                    hello.id,
                    json!({"identity":"user:test","hub_session":session}),
                );
                write_frame(&mut write, &hello).await.unwrap();
                let request = read_frame::<_, Request>(&mut read).await.unwrap().unwrap();
                assert_eq!(request.method, method);
                assert_eq!(request.params, params);
                write_frame(&mut write, &Response::ok(request.id, answer))
                    .await
                    .unwrap();
            }
        });
        let (mut input, stdin) = tokio::io::duplex(1024);
        let (tx, mut replies) = mpsc::channel(4);
        let reader = tokio::spawn(read_calls(
            BufReader::new(stdin).lines(),
            socket,
            Arc::new(Paths::with_home(dir.path())),
            tx,
            mpsc::channel(4).0,
            Default::default(),
            Default::default(),
            watch::channel(false).0,
            watch::channel(()).0,
        ));
        for (id, (method, params, answer)) in (1..).zip(requests) {
            let session = format!("final-lookup-test-{id}");
            let request = json!({"id":id,"method":method,"params":params,"hub":session});
            input
                .write_all(format!("{request}\n").as_bytes())
                .await
                .unwrap();
            assert_eq!(
                message(&mut replies).await,
                json!({"id":id,"result":answer})
            );
        }
        input
            .write_all(b"{\"id\":4,\"method\":\"thread.unsupported\"}\n")
            .await
            .unwrap();
        assert_eq!(
            message(&mut replies).await,
            json!({"id":4,"error":"not sent: Unsupported desktop operation: thread.unsupported","rpc_error":null})
        );
        drop(input);
        reader.await.unwrap().unwrap();
        hub.await.unwrap();
    }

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
    /// connections answer every request as the user's. The requests each connection read.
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
                        log.lock().unwrap()[n].push(request.method.clone());
                        if stopping && request.method != "hello" {
                            let gone = twr_core::proto::RpcError::new(
                                twr_core::proto::codes::STOPPING,
                                "the hub is stopping",
                            );
                            let _ = write_frame(&mut write, &Response::err(0, gone)).await;
                            return;
                        }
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

    #[tokio::test]
    async fn desktop_cancel_during_hello_leaves_the_request_unsent() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let pending = PendingCalls::default();
        let original = pending.register(17, None).unwrap();
        assert_eq!(
            pending.cancel(&json!({"id": 99})).unwrap(),
            json!({"cancelled": false})
        );
        let call = tokio::spawn(async move {
            let mut rpc = acquire(&Pool::new(), &socket, Some("A"), &original.send).await?;
            deliver(
                &mut rpc,
                &socket,
                "say",
                json!({"text": "hi"}),
                true,
                Some("A"),
                &original.send,
            )
            .await
        });

        let (stream, _) = listener.accept().await.unwrap();
        let (read, _write) = stream.into_split();
        let mut read = BufReader::new(read);
        let hello: Request = read_frame(&mut read).await.unwrap().unwrap();
        assert_eq!(hello.method, "hello");
        assert_eq!(
            pending.cancel(&json!({"id": 17})).unwrap(),
            json!({"cancelled": true})
        );
        let error = tokio::time::timeout(Duration::from_secs(1), call)
            .await
            .expect("cancellation completes while the hub is still stalled in hello")
            .unwrap()
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("not sent") && error.contains("cancelled"),
            "{error}"
        );
        assert!(read_frame::<_, Request>(&mut read).await.unwrap().is_none());
        assert_eq!(
            pending.cancel(&json!({"id": 17})).unwrap(),
            json!({"cancelled": false})
        );
    }

    #[tokio::test]
    async fn desktop_cancel_during_hello_bypasses_blocked_output() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let (mut input, stdin) = tokio::io::duplex(1024);
        let (tx, mut replies) = mpsc::channel(1);
        let (cancel_tx, mut cancellations) = mpsc::channel(2);
        tx.send(json!("backpressure")).await.unwrap();
        let reader = tokio::spawn(read_calls(
            BufReader::new(stdin).lines(),
            socket,
            Arc::new(Paths::with_home(dir.path())),
            tx,
            cancel_tx,
            Default::default(),
            Default::default(),
            watch::channel(false).0,
            watch::channel(()).0,
        ));
        let run = async {
            let say = json!({
                "id": 17, "method": "say", "once": true, "hub": "cancel-with-backpressure",
                "params": {"text": "hi"},
            });
            input
                .write_all(format!("{say}\n").as_bytes())
                .await
                .unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            let (read, _write) = stream.into_split();
            let mut read = BufReader::new(read);
            let hello: Request = read_frame(&mut read).await.unwrap().unwrap();
            assert_eq!(hello.method, "hello");

            // Fill both the reply task budget and the acknowledgment queue before
            // sending the cancellation that must reach the pending say.
            for id in 100..100 + 3 * MAX_CALLS {
                input
                    .write_all(format!("{{\"id\":{id},\"method\":\"desktop.paths\"}}\n").as_bytes())
                    .await
                    .unwrap();
                tokio::task::yield_now().await;
            }
            for (id, target) in [(18, 99), (19, 99), (20, 17)] {
                let cancel = json!({"id":id,"method":"desktop.cancel","params":{"id":target}});
                input
                    .write_all(format!("{cancel}\n").as_bytes())
                    .await
                    .unwrap();
            }
            assert!(read_frame::<_, Request>(&mut read).await.unwrap().is_none());
            assert_eq!(cancellations.recv().await.unwrap()["id"], 18);
            assert_eq!(cancellations.recv().await.unwrap()["id"], 19);
            assert_eq!(replies.recv().await, Some(json!("backpressure")));
            loop {
                let result = replies.recv().await.unwrap();
                if result["id"] == 17 {
                    assert_eq!(result["error"], "not sent: request cancelled");
                    break;
                }
            }
        };
        let result = tokio::time::timeout(Duration::from_secs(5), run).await;
        reader.abort();
        let _ = reader.await;
        result.unwrap();
    }

    #[tokio::test]
    async fn desktop_cancel_after_the_write_preserves_the_reply() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let pending = PendingCalls::default();
        let original = pending.register(17, None).unwrap();
        let call = tokio::spawn(async move {
            let mut rpc = acquire(&Pool::new(), &socket, Some("A"), &original.send).await?;
            deliver(
                &mut rpc,
                &socket,
                "say",
                json!({"text": "hi"}),
                true,
                Some("A"),
                &original.send,
            )
            .await
        });

        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut read = BufReader::new(read);
        let hello: Request = read_frame(&mut read).await.unwrap().unwrap();
        assert_eq!(hello.method, "hello");
        write_frame(
            &mut write,
            &Response::ok(
                hello.id,
                json!({"identity": "user:test", "hub_session": "A"}),
            ),
        )
        .await
        .unwrap();
        let say: Request = read_frame(&mut read).await.unwrap().unwrap();
        assert_eq!(say.method, "say");
        assert_eq!(
            pending.cancel(&json!({"id": 17})).unwrap(),
            json!({"cancelled": false})
        );
        let result = json!({"spoken": true});
        write_frame(&mut write, &Response::ok(say.id, result.clone()))
            .await
            .unwrap();
        assert_eq!(call.await.unwrap().unwrap(), result);
    }

    #[test]
    fn deadline_field_only_accepts_positive_integers_and_is_capped() {
        let parse = |value| {
            serde_json::from_value::<Call>(json!({
                "id": 1, "method": "hub.info", "deadline_ms": value
            }))
        };
        for invalid in [json!(0), json!(-1), json!(1.5), json!("10"), Value::Null] {
            assert!(parse(invalid).is_err());
        }
        let now = Instant::now();
        let call = parse(json!(MAX_DEADLINE_MS + 1)).unwrap();
        assert_eq!(call.deadline(now), Some(now + Duration::from_secs(600)));
    }

    #[tokio::test]
    async fn deadlines_drop_stalled_connections_and_release_call_slots() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let pending = PendingCalls::default();
        let slots = Arc::new(Semaphore::new(MAX_CALLS));
        let (tx, mut replies) = mpsc::channel(256);
        let spawn = |id, method, received, ms| {
            let slot = slots.clone().try_acquire_owned()?;
            let call: Call = serde_json::from_value(json!({
                "id": id, "method": method, "hub": "deadline-test", "deadline_ms": ms,
            }))
            .unwrap();
            let deadline = call.deadline(received);
            let request = pending.register(id, deadline).unwrap();
            Ok::<_, tokio::sync::TryAcquireError>(tokio::spawn(run_call(
                call,
                Some(request),
                deadline,
                slot,
                socket.clone(),
                Arc::new(Paths::with_home(dir.path())),
                tx.clone(),
                Default::default(),
                Default::default(),
                watch::channel(false).0,
                watch::channel(()).0,
            )))
        };
        let hello = |id| {
            Response::ok(
                id,
                json!({
                    "identity": "user:test", "hub_session": "deadline-test"
                }),
            )
        };

        let begun = Instant::now();
        let before_write = spawn(0, "thread.list", begun, 200).unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let (read, _write) = stream.into_split();
        let mut read = BufReader::new(read);
        let request: Request = read_frame(&mut read).await.unwrap().unwrap();
        assert_eq!(request.method, "hello");
        let error = message(&mut replies).await;
        assert_eq!(error["id"], 0);
        assert_eq!(error["error"], "not sent: deadline exceeded");
        assert!(begun.elapsed() >= Duration::from_millis(200));
        assert!(read_frame::<_, Request>(&mut read).await.unwrap().is_none());
        before_write.await.unwrap();

        // The hub receives all 64 writes, then never answers any of them.
        let begun = Instant::now();
        let stalled: Vec<_> = (1..=MAX_CALLS as u64)
            .map(|id| spawn(id, "thread.list", begun, 1000).unwrap())
            .collect();
        assert!(spawn(65, "hub.info", begun, 1000).is_err());
        let mut sockets = Vec::new();
        for _ in 0..MAX_CALLS {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let mut read = BufReader::new(read);
            let request: Request = read_frame(&mut read).await.unwrap().unwrap();
            assert_eq!(request.method, "hello");
            write_frame(&mut write, &hello(request.id)).await.unwrap();
            let request: Request = read_frame(&mut read).await.unwrap().unwrap();
            assert_eq!(request.method, "thread.list");
            sockets.push((read, write));
        }
        assert_eq!(
            pending.cancel(&json!({"id": 1})).unwrap(),
            json!({"cancelled": false})
        );
        let first = message(&mut replies).await;
        assert_eq!(first["error"], "delivery unknown: deadline exceeded");
        assert!(begun.elapsed() >= Duration::from_secs(1));

        // The first error already released its slot. This call can use a new connection.
        let next = spawn(66, "hub.info", Instant::now(), 1000).unwrap();
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut read = BufReader::new(read);
        let request: Request = read_frame(&mut read).await.unwrap().unwrap();
        assert_eq!(request.method, "hello");
        write_frame(&mut write, &hello(request.id)).await.unwrap();
        let request: Request = read_frame(&mut read).await.unwrap().unwrap();
        assert_eq!(request.method, "hub.info");
        write_frame(&mut write, &Response::ok(request.id, json!({"ok": true})))
            .await
            .unwrap();
        let mut errors = std::collections::BTreeSet::from([first["id"].as_u64().unwrap()]);
        for _ in 0..MAX_CALLS {
            let reply = message(&mut replies).await;
            let id = reply["id"].as_u64().unwrap();
            if id == 66 {
                assert_eq!(reply["result"], json!({"ok": true}));
            } else {
                assert_eq!(reply["error"], "delivery unknown: deadline exceeded");
                assert!(errors.insert(id), "duplicate reply for {id}");
            }
        }
        assert_eq!(errors, (1..=MAX_CALLS as u64).collect());
        for task in stalled {
            task.await.unwrap();
        }
        next.await.unwrap();
        for (mut read, _write) in sockets {
            assert!(read_frame::<_, Request>(&mut read).await.unwrap().is_none());
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err(),
            "no stalled request was tried again"
        );
    }

    #[tokio::test]
    async fn an_expired_call_releases_its_slot_while_stdout_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let slots = Arc::new(Semaphore::new(1));
        let slot = slots.clone().try_acquire_owned().unwrap();
        let (tx, mut replies) = mpsc::channel(1);
        tx.send(json!("backpressure")).await.unwrap();
        let pending = PendingCalls::default();
        let deadline = Some(Instant::now() - Duration::from_millis(1));
        let call = run_call(
            serde_json::from_value(json!({"id": 1, "method": "hub.info", "deadline_ms": 1}))
                .unwrap(),
            Some(pending.register(1, deadline).unwrap()),
            deadline,
            slot,
            dir.path().join("hub.sock"),
            Arc::new(Paths::with_home(dir.path())),
            tx,
            Default::default(),
            Default::default(),
            watch::channel(false).0,
            watch::channel(()).0,
        );
        tokio::pin!(call);
        tokio::select! {
            biased;
            () = &mut call => panic!("the reply should still be waiting for stdout"),
            () = std::future::ready(()) => {}
        }
        assert_eq!(slots.available_permits(), 1);
        assert_eq!(replies.recv().await, Some(json!("backpressure")));
        call.await;
        assert_eq!(
            message(&mut replies).await["error"],
            "not sent: deadline exceeded"
        );
    }

    #[tokio::test]
    async fn transcript_deadline_includes_hydration_and_drops_the_socket() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let pending = PendingCalls::default();
        let slots = Arc::new(Semaphore::new(1));
        let (tx, mut replies) = mpsc::channel(1);
        for (id, method) in ["thread.transcript", "thread.events"]
            .into_iter()
            .enumerate()
        {
            let id = id as u64;
            let call: Call = serde_json::from_value(json!({
                "id": id, "method": method, "hub": "hydration", "deadline_ms": 500,
                "params": {"thread": "test"},
            }))
            .unwrap();
            let deadline = call.deadline(Instant::now());
            let task = tokio::spawn(run_call(
                call,
                Some(pending.register(id, deadline).unwrap()),
                deadline,
                slots.clone().try_acquire_owned().unwrap(),
                socket.clone(),
                Arc::new(Paths::with_home(dir.path())),
                tx.clone(),
                Default::default(),
                Default::default(),
                watch::channel(false).0,
                watch::channel(()).0,
            ));

            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let mut read = BufReader::new(read);
            let hello: Request = read_frame(&mut read).await.unwrap().unwrap();
            assert_eq!(hello.method, "hello");
            write_frame(
                &mut write,
                &Response::ok(
                    hello.id,
                    json!({"identity": "user:test", "hub_session": "hydration"}),
                ),
            )
            .await
            .unwrap();
            let request: Request = read_frame(&mut read).await.unwrap().unwrap();
            assert_eq!(request.method, method);
            write_frame(
                &mut write,
                &Response::ok(request.id, json!({"events": [{
                    "seq": 1, "kind": "agent.text",
                    "data": {"text": "preview", "text_ref": twr_core::blob::blob_ref(b"full text"), "_capped": ["text"]},
                }]})),
            )
            .await
            .unwrap();
            let fetch: Request = read_frame(&mut read).await.unwrap().unwrap();
            assert_eq!(fetch.method, "blob.get");
            // The first response arrived, but the hub never answers this blob request.
            let response = tokio::time::timeout(Duration::from_secs(2), replies.recv())
                .await
                .expect("the call deadline is shorter than the per-blob timeout")
                .unwrap();
            assert_eq!(response["id"], id);
            assert_eq!(response["error"], "delivery unknown: deadline exceeded");
            assert_eq!(slots.available_permits(), 1);
            assert!(read_frame::<_, Request>(&mut read).await.unwrap().is_none());
            task.await.unwrap();
        }
    }

    /// A request on a connection whose hub was stopping, and that never executed it: sent
    /// again on a new connection (a replacement hub) unless it is `once`, which gets the hub's
    /// refusal and never reaches another connection.
    #[tokio::test]
    async fn a_once_request_is_never_sent_again() {
        for once in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("hub.sock");
            let got = stopping_hub(UnixListener::bind(&socket).unwrap());
            let mut c = Rpc::open(&socket, 0).await.unwrap();
            let result = deliver(
                &mut c,
                &socket,
                "say",
                json!({"text": "hi"}),
                once,
                None,
                &PendingSend::default(),
            )
            .await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            let got = got.lock().unwrap().clone();
            if once {
                let response = reply(9, result);
                assert_eq!(
                    response["rpc_error"],
                    json!({"code": twr_core::proto::codes::STOPPING, "message": "the hub is stopping"})
                );
                assert_eq!(got, [vec!["hello", "say"]], "no other connection");
            } else {
                result.unwrap();
                assert_eq!(
                    got,
                    [vec!["hello", "say"], vec!["hello", "say"]],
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
        let mut c = Rpc::open(&socket, 0).await.unwrap();
        let e = deliver(
            &mut c,
            &socket,
            "say",
            json!({}),
            true,
            None,
            &PendingSend::default(),
        )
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
        assert_eq!(call.hub, None);
        let call: Call =
            serde_json::from_str(r#"{"id":1,"method":"m","params":{},"hub":"h1"}"#).unwrap();
        assert_eq!(call.hub.as_deref(), Some("h1"));
    }

    /// A hub on `socket` whose `hello` names `session`, answering every request as the user's
    /// and logging each method; its listener stops (the hub is gone) once `gone` is notified.
    fn session_hub(
        socket: &std::path::Path,
        session: &'static str,
        gone: Arc<tokio::sync::Notify>,
    ) -> mpsc::UnboundedReceiver<String> {
        let listener = UnixListener::bind(socket).unwrap();
        let (log, methods) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let stream = tokio::select! {
                    accepted = listener.accept() => match accepted {
                        Ok((stream, _)) => stream,
                        Err(_) => return,
                    },
                    _ = gone.notified() => return,
                };
                let log = log.clone();
                let gone = gone.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut read = tokio::io::BufReader::new(read);
                    loop {
                        let request = tokio::select! {
                            request = read_frame::<_, Request>(&mut read) => match request {
                                Ok(Some(request)) => request,
                                _ => return,
                            },
                            _ = gone.notified() => return,
                        };
                        let _ = log.send(request.method);
                        let answer = Response::ok(
                            request.id,
                            json!({"identity": "user:test", "hub_session": session}),
                        );
                        if write_frame(&mut write, &answer).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        methods
    }

    fn drain(methods: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
        std::iter::from_fn(|| methods.try_recv().ok()).collect()
    }

    /// A request for hub A, after A was replaced by hub B on the same socket (between the
    /// client's check and its send): never written to B, and the error says `not sent` and
    /// `hub changed`; the same request for B, or with no `hub`, is sent. A pooled connection
    /// to A, alive or not, is never used for B.
    #[tokio::test]
    async fn a_request_bound_to_a_replaced_hub_is_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let pool = Pool::new();
        let gone_a = Arc::new(tokio::sync::Notify::new());
        let mut a = session_hub(&socket, "A", gone_a.clone());
        // Same hub: sent; its connection is pooled.
        let mut c = acquire(&pool, &socket, Some("A"), &PendingSend::default())
            .await
            .unwrap();
        deliver(
            &mut c,
            &socket,
            "say",
            json!({}),
            true,
            Some("A"),
            &PendingSend::default(),
        )
        .await
        .unwrap();
        pool.put(c);
        assert_eq!(drain(&mut a), ["hello", "say"]);
        // A exits; B takes the socket.
        gone_a.notify_waiters();
        tokio::time::sleep(Duration::from_millis(50)).await;
        std::fs::remove_file(&socket).unwrap();
        let mut b = session_hub(&socket, "B", Arc::new(tokio::sync::Notify::new()));
        // A's pooled connection (the control loop had not seen A go yet): the request goes
        // over it, to A, which is gone, and fails; never to B.
        let mut c = acquire(&pool, &socket, Some("A"), &PendingSend::default())
            .await
            .unwrap();
        assert_eq!(c.hub.as_deref(), Some("A"));
        deliver(
            &mut c,
            &socket,
            "say",
            json!({}),
            true,
            Some("A"),
            &PendingSend::default(),
        )
        .await
        .unwrap_err();
        // A new connection reaches B: nothing is written to it.
        let e = format!(
            "{:#}",
            acquire(&pool, &socket, Some("A"), &PendingSend::default())
                .await
                .err()
                .expect("not sent")
        );
        assert!(e.contains("not sent") && e.contains("hub changed"), "{e}");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(drain(&mut b), ["hello"], "B never got the request");
        assert!(drain(&mut a).is_empty());
        // For B (or for any hub): sent to B, never over A's pooled connection.
        for hub in [Some("B"), None] {
            let mut c = acquire(&pool, &socket, hub, &PendingSend::default())
                .await
                .unwrap();
            assert_eq!(c.hub.as_deref(), Some("B"));
            deliver(
                &mut c,
                &socket,
                "say",
                json!({}),
                true,
                hub,
                &PendingSend::default(),
            )
            .await
            .unwrap();
            pool.put(c);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(drain(&mut b), ["say", "say"], "on B's pooled connection");
        assert!(drain(&mut a).is_empty());
    }

    /// A resend (a read whose reply was lost) on a new connection is also bound to the hub:
    /// a new connection to another hub is not used.
    #[tokio::test]
    async fn a_resend_is_bound_to_the_hub_too() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let gone_a = Arc::new(tokio::sync::Notify::new());
        let mut a = session_hub(&socket, "A", gone_a.clone());
        let mut c = Rpc::open(&socket, 0).await.unwrap();
        gone_a.notify_waiters();
        tokio::time::sleep(Duration::from_millis(50)).await;
        std::fs::remove_file(&socket).unwrap();
        let mut b = session_hub(&socket, "B", Arc::new(tokio::sync::Notify::new()));
        let e = deliver(
            &mut c,
            &socket,
            "thread.list",
            json!({}),
            false,
            Some("A"),
            &PendingSend::default(),
        )
        .await
        .unwrap_err();
        let e = format!("{e:#}");
        assert!(e.contains("not sent") && e.contains("hub changed"), "{e}");
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(drain(&mut a), ["hello"]);
        assert_eq!(drain(&mut b), ["hello"]);
    }

    /// A pooled connection of an older control epoch (made before the control connection was
    /// lost or came up again, in use meanwhile) is dropped, neither put back nor handed out.
    #[tokio::test]
    async fn a_pooled_connection_of_an_older_epoch_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let _hub = session_hub(&socket, "A", Arc::new(tokio::sync::Notify::new()));
        let pool = Pool::new();
        let idle = Rpc::open(&socket, pool.epoch()).await.unwrap();
        let in_use = Rpc::open(&socket, pool.epoch()).await.unwrap();
        pool.put(idle);
        pool.renew();
        assert!(pool.take().is_none(), "the idle one was dropped");
        pool.put(in_use);
        assert!(pool.take().is_none(), "the one in use is not put back");
        let fresh = Rpc::open(&socket, pool.epoch()).await.unwrap();
        pool.put(fresh);
        assert!(pool.take().is_some(), "one of this epoch is kept");
        for _ in 0..Pool::MAX + 1 {
            pool.put(Rpc::open(&socket, pool.epoch()).await.unwrap());
        }
        assert_eq!(pool.idle.lock().unwrap().len(), Pool::MAX);
    }

    async fn message(rx: &mut mpsc::Receiver<Value>) -> Value {
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("a message")
            .unwrap()
    }

    fn subscription_call(id: u64, thread: &str, subscription: &str) -> Call {
        serde_json::from_value(json!({
            "id": id,
            "method": "desktop.subscribe",
            "params": {"thread": thread, "subscription": subscription},
        }))
        .map(|mut call: Call| {
            call.subscribe_sequence = id;
            call
        })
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
        let slots = Arc::new(Semaphore::new(1));
        for (id, thread, sub, previous) in [
            (1, "B", "2", None),
            (2, "A", "1", Some(("B", "2"))),
            (3, "B", "3", Some(("A", "1"))),
        ] {
            subscribe(
                subscription_call(id, thread, sub),
                &socket,
                &tx,
                &streams,
                None,
                slots.clone().try_acquire_owned().unwrap(),
                None,
            )
            .await;
            if let Some((thread, sub)) = previous {
                assert_eq!(
                    message(&mut rx).await,
                    stream_ended(thread, sub, "replaced", None)
                );
            }
            assert_eq!(
                message(&mut rx).await,
                json!({"id":id,"result":{"ok":true,"head":7}})
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(rx.try_recv().is_err(), "nothing more");
        let stream = streams.active.lock().unwrap().stream.take().unwrap();
        stream.task.abort();
    }

    #[tokio::test]
    async fn an_older_arrival_cannot_replace_a_newer_subscription_that_started_first() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        subscribing_hub(UnixListener::bind(&socket).unwrap(), Some(7));
        let (tx, mut rx) = mpsc::channel(8);
        let streams: Streams = Default::default();
        let slots = Arc::new(Semaphore::new(1));
        let older = subscription_call(1, "A", "older");
        let newer = subscription_call(2, "B", "newer");
        for call in [newer, older] {
            subscribe(
                call,
                &socket,
                &tx,
                &streams,
                None,
                slots.clone().try_acquire_owned().unwrap(),
                None,
            )
            .await;
        }
        assert_eq!(
            message(&mut rx).await,
            json!({"id":2,"result":{"ok":true,"head":7}})
        );
        assert_eq!(
            message(&mut rx).await,
            stream_ended("A", "older", "replaced", None)
        );
        assert_eq!(
            message(&mut rx).await,
            json!({"id":1,"result":{"ok":true,"head":7}})
        );
        assert!(rx.try_recv().is_err());
        let stream = streams.active.lock().unwrap().stream.take().unwrap();
        assert_eq!(stream.replaced["subscription"], "newer");
        stream.task.abort();
    }

    #[tokio::test]
    async fn admission_errors_report_that_no_request_was_sent() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let (mut input, stdin) = tokio::io::duplex(8192);
        let (tx, mut replies) = mpsc::channel(8);
        let reader = tokio::spawn(read_calls(
            BufReader::new(stdin).lines(),
            socket,
            Arc::new(Paths::with_home(dir.path())),
            tx,
            mpsc::channel(1).0,
            Default::default(),
            Default::default(),
            watch::channel(false).0,
            watch::channel(()).0,
        ));
        let verify = async {
            let say = |id| {
                format!("{{\"id\":{id},\"method\":\"say\",\"hub\":\"admission-test\",\"params\":{{\"text\":\"hi\"}}}}\n")
            };
            input.write_all(say(1).as_bytes()).await.unwrap();
            let (stream, _) = listener.accept().await.unwrap();
            let mut stalled_hello = BufReader::new(stream);
            assert_eq!(
                read_frame::<_, Request>(&mut stalled_hello)
                    .await
                    .unwrap()
                    .unwrap()
                    .method,
                "hello"
            );
            input.write_all(say(1).as_bytes()).await.unwrap();
            assert_eq!(
                message(&mut replies).await["error"],
                "not sent: a request with this ID is still pending"
            );
            for id in 2..=MAX_CALLS + 1 {
                input.write_all(say(id).as_bytes()).await.unwrap();
            }
            let rejection = message(&mut replies).await;
            assert_eq!(rejection["id"], MAX_CALLS + 1);
            assert_eq!(rejection["error"], "not sent: too many pending operations");
        };
        let result = tokio::time::timeout(Duration::from_secs(5), verify).await;
        reader.abort();
        let _ = reader.await;
        result.unwrap();
    }

    #[tokio::test]
    async fn an_acked_replacement_expires_without_ending_the_old_stream_when_stdout_is_full() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let hub = tokio::spawn(async move {
            let hello = |id| Response::ok(id, json!({"identity":"user:test"}));
            let mut transcripts = Vec::new();
            let mut hydrators = Vec::new();
            for thread in ["A", "B"] {
                let (rpc, _) = listener.accept().await.unwrap();
                let mut rpc = BufReader::new(rpc);
                let request: Request = read_frame(&mut rpc).await.unwrap().unwrap();
                assert_eq!(request.method, "hello");
                write_frame(rpc.get_mut(), &hello(request.id))
                    .await
                    .unwrap();

                let (hydrate, _) = listener.accept().await.unwrap();
                let mut hydrate = BufReader::new(hydrate);
                let request: Request = read_frame(&mut hydrate).await.unwrap().unwrap();
                assert_eq!(request.method, "hello");
                write_frame(hydrate.get_mut(), &hello(request.id))
                    .await
                    .unwrap();
                hydrators.push(hydrate);

                let request: Request = read_frame(&mut rpc).await.unwrap().unwrap();
                assert_eq!(request.method, "thread.subscribe");
                assert_eq!(request.params["thread"], thread);
                write_frame(rpc.get_mut(), &Response::ok(request.id, json!({"head": 7})))
                    .await
                    .unwrap();
                transcripts.push(rpc);
            }
            let mut replacement = transcripts.pop().unwrap();
            assert!(read_frame::<_, Request>(&mut replacement)
                .await
                .unwrap()
                .is_none());
            (transcripts.pop().unwrap(), hydrators)
        });
        let (tx, mut rx) = mpsc::channel(2);
        let streams: Streams = Default::default();
        let slots = Arc::new(Semaphore::new(1));
        subscribe(
            subscription_call(1, "A", "old"),
            &socket,
            &tx,
            &streams,
            None,
            slots.clone().try_acquire_owned().unwrap(),
            None,
        )
        .await;
        assert_eq!(
            message(&mut rx).await,
            json!({"id":1,"result":{"ok":true,"head":7}})
        );
        tx.send(json!("backpressure 1")).await.unwrap();
        tx.send(json!("backpressure 2")).await.unwrap();

        let deadline = Instant::now() + Duration::from_secs(1);
        let pending = PendingCalls::default();
        let replacement = tokio::spawn(run_call(
            subscription_call(2, "B", "new"),
            Some(pending.register(2, Some(deadline)).unwrap()),
            Some(deadline),
            slots.clone().try_acquire_owned().unwrap(),
            socket,
            Arc::new(Paths::with_home(dir.path())),
            tx,
            streams.clone(),
            Default::default(),
            watch::channel(false).0,
            watch::channel(()).0,
        ));
        let free = tokio::time::timeout_at(deadline, slots.acquire())
            .await
            .unwrap()
            .unwrap();
        assert!(
            Instant::now() < deadline,
            "the slot is free while output is still blocked"
        );
        assert!(streams.preflight.try_lock().is_ok());
        assert!(streams.active.try_lock().is_ok());
        drop(free);

        let (mut old, _hydrators) = tokio::time::timeout(Duration::from_secs(5), hub)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(slots.available_permits(), 1);
        assert!(
            !replacement.is_finished(),
            "the error reply is still waiting for stdout"
        );
        assert!(
            tokio::time::timeout(
                Duration::from_millis(20),
                read_frame::<_, Request>(&mut old)
            )
            .await
            .is_err(),
            "the old hub stream stays open"
        );
        assert_eq!(message(&mut rx).await, json!("backpressure 1"));
        assert_eq!(message(&mut rx).await, json!("backpressure 2"));
        assert_eq!(
            message(&mut rx).await["error"],
            "delivery unknown: deadline exceeded"
        );
        replacement.await.unwrap();
        assert!(rx.try_recv().is_err());
        let stream = streams.active.lock().unwrap().stream.take().unwrap();
        assert_eq!(stream.replaced["subscription"], "old");
        stream.task.abort();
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
        let slots = Arc::new(Semaphore::new(1));
        subscribe(
            subscription_call(1, "broken", "1"),
            &socket,
            &tx,
            &streams,
            None,
            slots.clone().try_acquire_owned().unwrap(),
            None,
        )
        .await;
        assert_eq!(message(&mut rx).await, json!({"id":1,"result":{"ok":true}}));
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
            subscription_call(2, "A", "2"),
            &socket,
            &tx,
            &streams,
            None,
            slots.try_acquire_owned().unwrap(),
            None,
        )
        .await;
        assert_eq!(message(&mut rx).await, json!({"id":2,"result":{"ok":true}}));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(rx.try_recv().is_err(), "one end only");
        let stream = streams.active.lock().unwrap().stream.take().unwrap();
        stream.task.abort();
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
        let (state, _) = watch::channel(View::default());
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
        let (state, mut first_state) = watch::channel(View::default());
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
    /// Each state written carries its connection's generation and hub session.
    #[tokio::test(start_paused = true)]
    async fn a_state_of_a_connection_gone_is_never_written() {
        fn view(generation: u64, state: &str) -> View {
            View {
                generation,
                hub: Some(format!("hub-{generation}")),
                state: json!(state),
            }
        }
        let (tx, mut rx) = mpsc::channel(16);
        let (views, pending) = watch::channel(View::default());
        let live: Live = Default::default();
        let pump = tokio::spawn(pump_state(pending, live.clone(), tx));
        *live.lock().await = Some(1);
        views.send_replace(view(1, "first"));
        assert_eq!(
            rx.recv().await.unwrap(),
            json!({"type":"state","generation":1,"hub":"hub-1","state":"first"})
        );
        views.send_replace(view(1, "stale"));
        *live.lock().await = None;
        *live.lock().await = Some(2);
        tokio::time::sleep(STATE_PUMP_DELAY * 3).await;
        assert!(
            rx.try_recv().is_err(),
            "a state of connection 1 was written"
        );
        views.send_replace(view(2, "snapshot"));
        assert_eq!(
            rx.recv().await.unwrap(),
            json!({"type":"state","generation":2,"hub":"hub-2","state":"snapshot"})
        );
        views.send_replace(view(2, "late"));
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
                        let answer = Response::ok(
                            request.id,
                            json!({"identity": "user:test", "hub_session": "hub-a"}),
                        );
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
    /// states projected from it, and the `connected: false` of its loss carry it; the first
    /// two, the session of the hub that connection reached (`hub`).
    #[tokio::test]
    async fn each_hub_connection_is_a_new_generation() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("hub.sock");
        let drop = Arc::new(tokio::sync::Notify::new());
        dropping_hub(UnixListener::bind(&socket).unwrap(), drop.clone());
        let (tx, mut rx) = mpsc::channel(256);
        let (state, mut views) = watch::channel(View::default());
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
            (
                up["connected"].clone(),
                up["generation"].clone(),
                up["hub"].clone()
            ),
            (json!(true), json!(1), json!("hub-a"))
        );
        tokio::time::timeout(
            within,
            views.wait_for(|v| v.generation == 1 && v.hub.as_deref() == Some("hub-a")),
        )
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
            (
                up["connected"].clone(),
                up["generation"].clone(),
                up["hub"].clone()
            ),
            (json!(true), json!(2), json!("hub-a"))
        );
        tokio::time::timeout(
            within,
            views.wait_for(|v| v.generation == 2 && v.hub.as_deref() == Some("hub-a")),
        )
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

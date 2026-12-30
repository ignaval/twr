//! A recognizer kept warm: `twr voice serve --stdio`.
//!
//! `twr voice transcribe` runs whisper.cpp's CLI once per recording, and the CLI loads the
//! model each time: on a fast machine most of the time a short command takes. `serve` answers
//! the same requests from one long-lived process. For the whisper engine it supervises
//! whisper.cpp's own `whisper-server` (the packages that ship `whisper-cli` ship it beside
//! it), which keeps the model loaded, and it recognizes with the CLI, exactly as
//! `transcribe` does, whenever that server is not ready, missing or failing. The `command`
//! engine runs the user's program per recording, as `transcribe` does.
//!
//! Each request reads `[voice]` again, so a change of model or language applies to the next
//! recording; a server for another model (or CLI) is stopped and a new one started.
//!
//! ## Protocol
//!
//! One JSON object per line on stdin and on stdout. The first line out is
//! `{"type":"ready","protocol":1,"features":["local_only", "adaptive"]}` (`features`: what requests may ask
//! beyond protocol 1; an older `twr` names none, and ignores `local_only`). Requests carry an `id` (any JSON value) echoed in their
//! answer; answers may come out of order. At most [`MAX_IN_FLIGHT`] are answered at once, and
//! only a few answers wait for stdout to be read: past that the next request waits in stdin.
//!
//! - `{"id":1,"op":"transcribe","wav":"<base64 WAV>","hint":["api","docs"]}`: the recording
//!   `twr voice transcribe` takes (16 kHz mono 16-bit PCM WAV, at most two minutes) and the
//!   words of `--expect` (an array, or one string). Answers `{"id":1,"text":"..."}` (empty:
//!   nothing was said) with `via` (`whisper-server`, `whisper-cli`, `command` or `silence`),
//!   or `{"id":1,"error":"..."}` with the error `transcribe` would print. With
//!   `"local_only":true` it is recognized only if the recognizer `[voice]` names as the
//!   request is taken keeps the audio on this machine (`whisper`); with another (a `command`,
//!   which may send it anywhere) it answers `{"id":1,"error":"... not local ..."}` and runs
//!   nothing, as `twr voice transcribe --local-only` does.
//!   With the advertised `adaptive` feature, local manual requests may set
//!   `"adaptive":true` plus `"local_only":true` for Small followed by optional Turbo.
//!   `"preview":true` limits this to Small. A `via` of `withheld` means the models
//!   disagreed and the empty result must not be dispatched or retried.
//! - `{"id":2,"op":"warm"}`: starts the server now (a host calls it when it starts
//!   listening) and answers once it is ready, or can't be: `{"id":2,"warm":true}`, or
//!   `{"id":2,"warm":false,"reason":"..."}`.
//!
//! The end of stdin ends it once the requests under way are answered; SIGTERM ends it at once,
//! also while those are still being answered after stdin ended, and so does stdout failing
//! (whoever read the answers is gone: a broken pipe) or, with nothing written, its reader
//! closing its end (`twr voice serve` watches stdout with [`hung_up`]). Either way the
//! server's process group is stopped.
//!
//! ## The server
//!
//! It is started on first use (`warm` or a recording), listens on 127.0.0.1 on a free port,
//! and answers only under a random 128-bit path prefix (`--request-path`), so another local
//! process (a web page in a browser included: its replies allow any origin) can't use it
//! without the secret. It is stopped after [`IDLE`] without a request. It serves nothing else
//! but one file (its `--public` directory, private to this user, holds only [the
//! proof](Server::proven)), reads the recording from memory (no file), and is run under a
//! small `sh` watchdog that stops it when this process ends, however it ends. It is given
//! exactly the CLI's settings: the model, the threads, beam search of 5 (the CLI's default),
//! no timestamps, and per recording the language and the prompt.
//!
//! The port is found free and released before the server binds it, so another program could
//! take it first. Nothing is sent under the secret, and no recording, until whoever answers on
//! the port has served the proof: a random file under a random name in that private
//! directory, which only a process of this user (the server we started) can read. Another
//! user's program on the port gets only that request, and recognition goes to the CLI. (A
//! program of this user is not kept out: it could read the file, as it could debug us.)
//!
//! The proof holds for one connection: what is sent under the secret (the health check, a
//! recording) goes on the very TCP connection that served it, kept alive ([`Conn`]; whisper.cpp
//! 1.9.5's server keeps one open between requests), never on a new one, which whoever holds
//! the port by then would answer (the server gone, another program bound in its place). A
//! server that closes that connection after the proof gets nothing under the secret: the
//! recording goes to the CLI.
//!
//! The server recognizes one recording at a time; a recording waiting for the one before it
//! is not charged for that wait. Once its turn comes it is given its own time: [`SERVER_WAIT`]
//! (and more for a longer one), or [`SLOW_FACTOR`] times what recognizing took here lately
//! (the server's own answers, the CLI's runs for that model), whichever is longer, never so
//! much that the CLI is not left twice what it took (half the recognition's time until it ran
//! here). A server that does not answer by then is stopped and the CLI recognizes the
//! recording in the time left, so a hung server costs a few seconds, never the recording.
//! What the CLI then takes tells slow from hung: a server that had at least [`HUNG_FACTOR`]
//! times the CLI's time is hung, and counts as a failure (after three in a row only the CLI
//! is used); one that had less was only given too little (a large model, or no GPU), and is
//! started again and given more next time. A slow model on a slow machine thus costs its first
//! recording a few seconds, once.
//!
//! The time is shared only when it can cover both: the server's budget what recognizing is
//! expected to take (its few seconds until anything was learned), and the CLI's share more
//! than the CLI took here ([`split_fits`]). Otherwise (a short `timeout_secs`, a slow model)
//! the CLI has the whole time, as `transcribe`, rather than both running out of it. A CLI that
//! runs out of time after the server did is noted as taking at least what it had, and the
//! server too: the next recording is not split the same way.
//!
//! By default it is used only where `twr voice transcribe` shows whisper its whole 30-second window:
//! with `[voice] language = "auto"` (and never asked for a smaller one). With a language
//! named, the CLI and its window fitted to each recording (`-ac`, [`engine::audio_context`])
//! are kept. whisper-server takes `audio_ctx` per request, but in whisper.cpp 1.9.5 what it
//! recognizes then depends on the windows of the requests before it: after a larger window,
//! a recording came out otherwise than in a fresh process ("Add Milk" for "Admil", "Clored"
//! for "Claude"), so it could not answer as the CLI does. With the window always whole its
//! answers were the CLI's own, word for word, on 40 commands. A whole window for a language
//! named would be faster with Metal but slower than the fitted CLI on CPU threads (0.73 s
//! for 0.34 s on an Apple M6 with `-ng`), and answer otherwise.

use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use twr_core::config::VoiceConfig;

use crate::engine::{self, Kind};

/// The protocol's version, in the first line out.
pub const PROTOCOL: u32 = 1;
/// whisper.cpp's server, looked for beside its CLI.
pub const SERVER_PROGRAM: &str = "whisper-server";
/// How long the server is kept without a request.
pub const IDLE: Duration = Duration::from_secs(5 * 60);
/// How long the server may take to load its model.
pub const STARTUP: Duration = Duration::from_secs(60);
/// The least the server is given for one recording: this, and [`SERVER_WAIT_PER_SECOND`] per
/// second of it ([`server_budget`]; more once recognizing was seen to take longer here). A
/// warm server answered a command in 70-200 ms with Metal where it was measured, 0.9 s for
/// `base` and 2.7 s for `small` on CPU threads (Apple M6, `-ng -t 8`), 5.7 s for `small` on
/// two; one that took the recording and does not answer in time is stopped, and the CLI
/// recognizes the recording within the time left ([`Warm::transcribe`]).
pub const SERVER_WAIT: Duration = Duration::from_secs(3);
/// [`SERVER_WAIT`] more per second of the recording (each 30-second window is computed in
/// turn).
pub const SERVER_WAIT_PER_SECOND: Duration = Duration::from_millis(250);
/// Failures of one server (one model, one CLI) in a row before only the CLI is used: failed
/// starts, errors, and recordings it was hung on ([`HUNG_FACTOR`]). A recording it was only
/// slow for is not one.
const MAX_FAILURES: u32 = 3;
/// The server is given this many times what recognizing a recording took here lately (its own
/// answers, else the CLI's runs, per 30-second window): slower than that, it is taken to be
/// stuck.
pub const SLOW_FACTOR: u32 = 3;
/// A server that did not answer in its time although it had this many times what the CLI then
/// took for the same recording (and half a second) is hung, not slow: the CLI loads the model
/// for each recording, the server has it loaded.
pub const HUNG_FACTOR: u32 = 2;
/// A recognizer that failed within this of the time it was given ran out of it.
const TIMED_OUT_SLACK: Duration = Duration::from_millis(100);
/// The longest request line: a two-minute recording in base64, and room for the rest.
const MAX_LINE: usize = crate::wav::MAX_BYTES.div_ceil(3) * 4 + 64 * 1024;
/// The most bytes of a server's reply kept.
const MAX_REPLY: u64 = 1024 * 1024;
/// Requests answered at once, at most: past it the next line is not read until one is
/// answered (each holds its recording, up to [`MAX_LINE`]).
pub const MAX_IN_FLIGHT: usize = 4;
/// Answers waiting for stdout, at most: past it the requests answered wait, and so (through
/// [`MAX_IN_FLIGHT`]) does the reading of stdin, while whoever runs this does not read what it
/// wrote.
const MAX_ANSWERS: usize = MAX_IN_FLIGHT + 4;

/// The watchdog `whisper-server` runs under (`sh -c`, the program and its arguments after
/// it, never through the shell's parsing), the leader of a process group of its own (as
/// [`Server`]s are started): it holds the read end of a pipe whose write end only this process
/// has, and stops the server when that pipe ends (this process ended, even killed: SIGTERM,
/// then SIGKILL two seconds later, each to its own group, whose id can't be another's while
/// the one sending is in it; never to the server's pid, which the shell may have reaped by
/// then, and which another process may have taken), or ends itself when the server does.
///
/// It outlives the server: SIGTERM to the group ([`Server::stop`]) only stops the server, the
/// watchdog waiting on (its pipe reader ignores it), so the watchdog is reaped only once the
/// server was, and while the server is there its group can still be killed.
const WATCHDOG: &str = r#"exec 3<&0 0</dev/null
trap ':' TERM
trap ':' USR1
"$@" 3<&- &
p=$!
# The server inherited the default TERM action. Keep our wait uninterrupted.
trap '' TERM
{
    trap '' TERM
    trap 'exit 0' USR1
    read -r _ <&3
    kill -TERM 0 2>/dev/null
    sleep 2
    kill -KILL 0
} &
w=$!
wait "$p" 2>/dev/null
s=$?
# The server has exited. Interrupt the pipe reader by signalling our own group,
# which still belongs to us even if the reader has already exited.
kill -USR1 0 2>/dev/null
wait "$w" 2>/dev/null
exit "$s""#;

/// How `serve` runs.
#[derive(Debug, Clone)]
pub struct Options {
    /// How long the server is kept without a request ([`IDLE`]).
    pub idle: Duration,
    /// How long it may take to start ([`STARTUP`]).
    pub startup: Duration,
    /// false: never a server, the CLI per recording (`--no-server`, for comparison).
    pub server: bool,
    /// Experiment with the same whole server window even for a named language.
    /// Never vary audio_ctx per request (see module docs).
    pub warm_fixed: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            idle: IDLE,
            startup: STARTUP,
            server: true,
            warm_fixed: false,
        }
    }
}

/// What a request is answered with: `[voice]`, twr's data directory and `$PATH`, read for
/// each request.
#[derive(Debug, Clone)]
pub struct Setup {
    pub voice: VoiceConfig,
    pub data_dir: PathBuf,
    pub path: Option<OsString>,
}

/// Answers the requests of `input` on `output` ([the protocol](self)) until `input` ends,
/// with the setup `load` reads for each one.
pub async fn run<R, W, F>(input: R, output: W, load: F, options: Options) -> anyhow::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
    F: Fn() -> anyhow::Result<Setup> + Send + Sync + 'static,
{
    run_until(input, output, load, options, std::future::pending()).await
}

/// How long [`run_until`]'s `shutdown` waits for the recognitions under way to be dropped.
pub const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);

/// How often [`hung_up`] looks at its descriptor.
pub const HANGUP_POLL: Duration = Duration::from_millis(200);

/// Resolves once whoever reads `fd` (the write end of a pipe or socket: stdout) is gone, found
/// without writing to it: a client that closed its end and sends nothing would otherwise be
/// noticed only at the next answer, with the server kept up meanwhile. A host passes it (or
/// it, with SIGTERM) as [`run_until`]'s `shutdown`, the same way out at once.
///
/// It polls `fd` every [`HANGUP_POLL`], without waiting, for `POLLHUP` or `POLLERR`, which
/// poll(2) gives whatever was asked: Linux gives `POLLERR` for a pipe whose reader closed and
/// `POLLHUP` for a socket whose peer did; macOS reports either only to a descriptor polled for
/// input, hence `POLLIN` asked (data a socket's peer writes to it, never read, is not a
/// hangup). Never resolves for a descriptor that can't hang up (a file, `/dev/null`) or isn't
/// open (`POLLNVAL`: writing to it fails instead).
pub async fn hung_up(fd: std::os::fd::RawFd) {
    let mut tick = tokio::time::interval(HANGUP_POLL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let mut p = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid `pollfd`, no wait.
        if unsafe { libc::poll(&mut p, 1, 0) } < 0 {
            continue;
        }
        if p.revents & libc::POLLNVAL != 0 {
            return std::future::pending().await;
        }
        if p.revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            return;
        }
    }
}

/// [`run`], until `input` ends or `shutdown` resolves (SIGTERM), or writing to `output`
/// fails (its reader gone): then at once, unanswered.
/// It returns only once each recognition under way was dropped (at most [`SHUTDOWN_WAIT`]):
/// a CLI's process group killed and its private copy of the recording removed, and the
/// server's group killed. A process that exits right after it (a runtime shut down in the
/// background) leaves nothing behind.
pub async fn run_until<R, W, F, S>(
    input: R,
    output: W,
    load: F,
    options: Options,
    shutdown: S,
) -> anyhow::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
    F: Fn() -> anyhow::Result<Setup> + Send + Sync + 'static,
    S: std::future::Future<Output = ()>,
{
    // Before any watchdog is spawned: the system must not reap one ([`Leader::signal`]).
    keep_zombies();
    // Only adaptive manual requests can start the second server. Its idle
    // shutdown, watchdog and inference time budget are independent.
    let turbo = Arc::new(Warm::new(options.clone()));
    let warm = Arc::new(Warm::new(options));
    // Stops the server however this ends: answered, failed, or dropped (SIGTERM).
    let _stop = [StopOnDrop(warm.clone()), StopOnDrop(turbo.clone())];
    let load = Arc::new(load);
    let (tx, mut rx) = mpsc::channel::<Value>(MAX_ANSWERS);
    // Told when output fails (its reader gone: a broken pipe), never when it ends answered.
    let (lost, output_lost) = tokio::sync::oneshot::channel::<()>();
    let writer = tokio::spawn(async move {
        let mut output = output;
        while let Some(v) = rx.recv().await {
            let mut line = v.to_string();
            line.push('\n');
            if output.write_all(line.as_bytes()).await.is_err() || output.flush().await.is_err() {
                let _ = lost.send(());
                break;
            }
        }
    });
    // Nobody reads the answers any more: nothing asked can be answered, so this ends at once,
    // as for SIGTERM, rather than waiting on stdin (which may never end) with the server up.
    let shutdown = async move {
        let output_lost = async {
            if output_lost.await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            () = shutdown => {}
            () = output_lost => {}
        }
    };
    let _ = tx
        .send(
            json!({"type": "ready", "protocol": PROTOCOL, "features": ["local_only", "adaptive"]}),
        )
        .await;
    let first = warm.clone();
    let second = turbo.clone();
    let idle = tokio::spawn(async move {
        tokio::join!(first.idle_loop(), second.idle_loop());
    });
    let mut tasks = JoinSet::new();
    let slots = Arc::new(tokio::sync::Semaphore::new(MAX_IN_FLIGHT));
    let mut input = BufReader::new(input);
    let mut line = Vec::new();
    let served = async {
        loop {
            // A slot before the next line is read: with every one taken (or the answers not read)
            // stdin waits, and so does whoever writes to it.
            let slot = Arc::clone(&slots)
                .acquire_owned()
                .await
                .expect("the semaphore is never closed");
            line.clear();
            let n = (&mut input)
                .take(MAX_LINE as u64 + 1)
                .read_until(b'\n', &mut line)
                .await
                .context("reading a request")?;
            if n == 0 {
                break;
            }
            if line.len() > MAX_LINE && !line.ends_with(b"\n") {
                // The rest of the line is skipped, a bounded piece at a time.
                loop {
                    let mut rest = Vec::new();
                    let n = (&mut input)
                        .take(64 * 1024)
                        .read_until(b'\n', &mut rest)
                        .await
                        .context("reading a request")?;
                    if n == 0 || rest.ends_with(b"\n") {
                        break;
                    }
                }
                let _ = tx
                    .send(json!({"id": null, "error": "the request is too long"}))
                    .await;
                continue;
            }
            while tasks.try_join_next().is_some() {}
            let request = match serde_json::from_slice::<Value>(trim(&line)) {
                Ok(v) if v.is_object() => v,
                Ok(_) if trim(&line).is_empty() => continue,
                _ => {
                    let _ = tx
                        .send(json!({"id": null, "error": "the request is not a JSON object"}))
                        .await;
                    continue;
                }
            };
            let (warm, load, tx) = (warm.clone(), load.clone(), tx.clone());
            let turbo = turbo.clone();
            tasks.spawn(async move {
                let answer = answer(&warm, &turbo, &*load, request).await;
                // The slot is held until the answer is queued for stdout.
                let _ = tx.send(answer).await;
                drop(slot);
            });
        }
        anyhow::Ok(())
    };
    // Watched until this returns: while requests are read, and while those under way are
    // answered once input ended (a client closes stdin, then signals).
    tokio::pin!(shutdown);
    tokio::select! {
        r = served => r?,
        () = &mut shutdown => {
            shut_down(&idle, &mut tasks, _stop).await;
            return Ok(());
        }
    }
    // The end of input: what was asked is answered, then the server is stopped.
    let drained = async {
        while tasks.join_next().await.is_some() {}
        idle.abort();
        tokio::join!(warm.stop_server(), turbo.stop_server());
        drop(tx);
        let _ = writer.await;
    };
    tokio::select! {
        () = drained => {}
        () = &mut shutdown => shut_down(&idle, &mut tasks, _stop).await,
    }
    Ok(())
}

/// [`run_until`]'s way out at once (`shutdown` resolved).
async fn shut_down(
    idle: &tokio::task::JoinHandle<()>,
    tasks: &mut JoinSet<()>,
    stop: [StopOnDrop; 2],
) {
    // Each recognition dropped where it is (its CLI's group killed, its copy of the
    // recording removed), and waited for: aborted tasks are dropped on the runtime's
    // threads, which a process exiting now would not wait for.
    idle.abort();
    let _ = tokio::time::timeout(SHUTDOWN_WAIT, tasks.shutdown()).await;
    // The server's group, killed (not asked: this is the way out at once).
    drop(stop);
}

fn trim(line: &[u8]) -> &[u8] {
    line.trim_ascii()
}

fn manual_model(setup: &Setup, name: &str) -> anyhow::Result<Setup> {
    let spec = engine::MODELS
        .iter()
        .find(|m| m.name == name)
        .context("Unknown manual model")?;
    let mut selected = setup.clone();
    selected.voice.model = selected
        .data_dir
        .join(spec.path)
        .to_string_lossy()
        .into_owned();
    selected.voice.language = "auto".to_string();
    Ok(selected)
}

async fn adaptive(
    warm: &Arc<Warm>,
    turbo: &Arc<Warm>,
    setup: &Setup,
    wav: &[u8],
    hint: &[String],
    preview: bool,
) -> anyhow::Result<(String, &'static str)> {
    use crate::adaptive::{choose, retry, Choice};
    // Respect a changed engine even between the preview and the final.
    engine::require_local(&engine::resolve(
        &setup.voice,
        &setup.data_dir,
        setup.path.as_deref(),
    )?)?;
    let small = manual_model(setup, "small")?;
    let large = manual_model(setup, "large-v3-turbo-q5_0")?;
    for config in [&small, &large] {
        if !Path::new(&config.voice.model).is_file() {
            bail!("Install Small and Turbo before enabling adaptive recognition.")
        }
    }
    let (first, _) = warm.transcribe(&small, wav, hint, true).await?;
    if preview || !retry(&first) {
        return Ok((first, "small"));
    }
    let (second, _) = turbo.transcribe(&large, wav, hint, true).await?;
    Ok(match choose(&first, &second) {
        Choice::Small => (first, "checked-small"),
        Choice::Turbo => (second, "checked-turbo"),
        Choice::Withhold => (String::new(), "withheld"),
    })
}

async fn answer<F>(warm: &Arc<Warm>, turbo: &Arc<Warm>, load: &F, request: Value) -> Value
where
    F: Fn() -> anyhow::Result<Setup>,
{
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    match request.get("op").and_then(Value::as_str) {
        Some("transcribe") => {
            let result = async {
                let wav = request
                    .get("wav")
                    .and_then(Value::as_str)
                    .context("the request has no recording (`wav`)")?;
                let wav = base64(wav).context("the recording is not base64")?;
                let hint: Vec<String> = match request.get("hint") {
                    Some(Value::String(s)) => vec![s.clone()],
                    Some(Value::Array(a)) => a
                        .iter()
                        .filter_map(|w| w.as_str().map(str::to_owned))
                        .collect(),
                    _ => Vec::new(),
                };
                let local_only = request.get("local_only").and_then(Value::as_bool) == Some(true);
                let setup = load()?;
                if request.get("adaptive") == Some(&Value::Bool(true)) {
                    if !local_only {
                        bail!("Adaptive recognition requires local_only")
                    }
                    let preview = request.get("preview") == Some(&Value::Bool(true));
                    return tokio::time::timeout(
                        Duration::from_secs(setup.voice.timeout_secs),
                        adaptive(warm, turbo, &setup, &wav, &hint, preview),
                    )
                    .await
                    .context("Adaptive recognition timed out")?;
                }
                warm.transcribe(&setup, &wav, &hint, local_only).await
            }
            .await;
            match result {
                Ok((text, via)) => json!({"id": id, "text": text, "via": via}),
                Err(e) => json!({"id": id, "error": format!("{e:#}")}),
            }
        }
        Some("warm") => match load() {
            Ok(setup) => match warm.warm(&setup).await {
                Ok(()) => json!({"id": id, "warm": true}),
                Err(why) => json!({"id": id, "warm": false, "reason": why}),
            },
            Err(e) => json!({"id": id, "warm": false, "reason": format!("{e:#}")}),
        },
        Some(op) => json!({"id": id, "error": format!("unknown op {op:?}")}),
        None => json!({"id": id, "error": "the request has no op"}),
    }
}

/// What a server is for: one is kept per CLI and model (the language and the words to
/// expect go with each recording).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    program: PathBuf,
    model: PathBuf,
    /// The CLI it stands in for, for the timeout's message.
    cli: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Phase {
    Starting,
    Ready,
    Failed(String),
}

/// The watchdog of a server ([`WATCHDOG`]), a child of this process and the leader of the
/// server's process group: the one owner of what signals that group and of what reaps the
/// watchdog. Both happen under `child`'s lock, and the watchdog is reaped (taken out of it)
/// only there, so a signal goes out only while the watchdog, alive or a zombie, still holds
/// the group's id: never to a group whose id was freed and taken over. Its end is seen
/// without reaping it (`waitid` with `WNOWAIT`, on a thread of its own: [`Leader::start`]),
/// then it is reaped under the lock.
struct Leader {
    /// The watchdog's pid, its group's id.
    pgid: i32,
    /// The watchdog, until reaped.
    child: Mutex<Option<tokio::process::Child>>,
    /// Set (under the lock) once it was reaped: its group id is not signalled any more.
    exited: Arc<AtomicBool>,
}

impl Leader {
    /// Takes `child` over (the leader of its own process group): a thread waits until it
    /// exits, reaps it, and gives `ended` how it ended. A thread that can't be made is an
    /// error, its group killed first.
    fn start(
        child: tokio::process::Child,
        ended: impl FnOnce(String) + Send + 'static,
    ) -> anyhow::Result<Arc<Leader>> {
        let pgid = child
            .id()
            .and_then(|p| i32::try_from(p).ok())
            .context("the server's process id")?;
        let leader = Arc::new(Leader {
            pgid,
            child: Mutex::new(Some(child)),
            exited: Arc::new(AtomicBool::new(false)),
        });
        let watched = leader.clone();
        let made = std::thread::Builder::new()
            .name("twr-voice-watchdog".into())
            .spawn(move || ended(watched.reap_once_exited()));
        if let Err(e) = made {
            leader.signal(libc::SIGKILL);
            return Err(anyhow::Error::new(e).context("watching the server"));
        }
        Ok(leader)
    }

    /// Waits (blocking) until the watchdog exited, without reaping it, then reaps it under the
    /// lock: how it ended.
    fn reap_once_exited(&self) -> String {
        let waited = loop {
            // SAFETY: a zeroed siginfo_t is a valid out-parameter; `WNOWAIT` leaves the child
            // as it is (a zombie, once it exited).
            let r = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                libc::waitid(
                    libc::P_PID,
                    self.pgid as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOWAIT,
                )
            };
            if r == 0 {
                break Ok(());
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                break Err(e);
            }
        };
        let mut slot = self.child.lock().unwrap_or_else(|p| p.into_inner());
        let why = match (slot.take(), waited) {
            (Some(mut child), Ok(())) => loop {
                // A zombie: reaped at once.
                match child.try_wait() {
                    Ok(Some(status)) => break format!("it exited ({status})"),
                    Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                    Err(e) => {
                        // Not ours to wait for any more: never signalled, nor handed to
                        // anything that would wait for (or signal) its pid.
                        std::mem::forget(child);
                        break format!("waiting for it: {e}");
                    }
                }
            },
            (Some(child), Err(e)) => {
                std::mem::forget(child);
                format!("waiting for it: {e}")
            }
            (None, _) => "it was reaped".into(),
        };
        self.exited.store(true, Ordering::SeqCst);
        why
    }

    /// Sends `sig` to its group, while the watchdog is not reaped (under the lock that
    /// reaping takes) and is still this process's child, alive or a zombie (the system did
    /// not reap it: [`keep_zombies`]): whether it was sent.
    fn signal(&self, sig: i32) -> bool {
        let child = self.child.lock().unwrap_or_else(|p| p.into_inner());
        if child.is_none() || !unreaped_child(self.pgid) {
            return false;
        }
        // SAFETY: a negative pid signals the process group led by our child, which is not
        // reaped (it is in the slot, and only taken out of it, under this lock, to be reaped;
        // and the system keeps it as a zombie until then: just checked), so the id still
        // names it.
        unsafe { libc::kill(-self.pgid, sig) == 0 }
    }
}

/// Whether `pid` is a child of this process not reaped yet (alive, or a zombie whose pid, and
/// group id, nothing else can take): looked at without waiting or reaping (`waitid` with
/// `WNOHANG | WNOWAIT`). Not: reaped (by the system, SIGCHLD ignored) or never ours.
fn unreaped_child(pid: i32) -> bool {
    let Ok(id) = libc::id_t::try_from(pid) else {
        return false;
    };
    loop {
        // SAFETY: a zeroed siginfo_t is a valid out-parameter; `WNOWAIT` leaves the child as
        // it is, `WNOHANG` returns at once.
        let r = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(
                libc::P_PID,
                id,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if r == 0 {
            return true;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return false;
        }
    }
}

/// Makes sure the system keeps each child of this process that exits a zombie until it is
/// reaped: SIGCHLD ignored, or `SA_NOCLDWAIT` (both inheritable, and kept by Tokio's pidfd
/// spawns on Linux, which install no handler), would have it reaped as it exits, its pid and
/// group id free for another process while a [`Leader`] still takes them as its watchdog's.
/// Ignored, SIGCHLD is set to its default (which ignores it as well, keeping zombies); a
/// handler is kept, without `SA_NOCLDWAIT`. `twr voice serve` does it as it starts
/// ([`run_until`]) and before each watchdog is spawned.
pub fn keep_zombies() {
    // SAFETY: reads, then sets, this process's disposition of SIGCHLD; a zeroed sigaction is
    // a valid out-parameter.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut old) != 0 {
            return;
        }
        let ignored = old.sa_sigaction == libc::SIG_IGN;
        if !ignored && old.sa_flags & libc::SA_NOCLDWAIT == 0 {
            return;
        }
        let mut new = old;
        if ignored {
            new.sa_sigaction = libc::SIG_DFL;
        }
        new.sa_flags &= !libc::SA_NOCLDWAIT;
        libc::sigaction(libc::SIGCHLD, &new, std::ptr::null_mut());
    }
}

/// A `whisper-server` under its watchdog, in a process group of its own.
struct Server {
    key: Key,
    id: u64,
    port: u16,
    /// The secret path prefix, `/` and 32 hex digits.
    prefix: String,
    pgid: i32,
    /// Its watchdog, which alone signals its group ([`Leader::signal`]).
    leader: Arc<Leader>,
    /// Set once its watchdog was reaped: its group id is not signalled any more.
    exited: Arc<AtomicBool>,
    phase: watch::Sender<Phase>,
    /// The watchdog's pipe: ends with this process.
    _pipe: tokio::process::ChildStdin,
    /// Its `--public` directory, private to this user: only the proof's file is in it.
    _public: tempfile::TempDir,
    /// The proof's file name (`/` and 32 hex digits) and what it holds (32 more).
    proof: (String, String),
    /// The end of what it wrote on stderr, for why it failed.
    stderr: Arc<Mutex<String>>,
    /// Held while it recognizes a recording: whisper-server recognizes one at a time, so a
    /// recording's time starts once it has it, not while it waits for the one before.
    lane: tokio::sync::Mutex<()>,
}

impl Server {
    fn signal(&self, sig: i32) {
        self.leader.signal(sig);
    }

    /// Stops it: SIGTERM, then SIGKILL to the group if the server is still there after two
    /// seconds; it returns once the watchdog was reaped, which ([`WATCHDOG`]) is only once
    /// the server was.
    async fn stop(&self) {
        self.signal(libc::SIGTERM);
        if self.until_exited(Duration::from_secs(2)).await {
            return;
        }
        self.signal(libc::SIGKILL);
        if !self.until_exited(Duration::from_secs(5)).await {
            eprintln!(
                "twr voice serve: {SERVER_PROGRAM} (process group {}) did not end",
                self.pgid
            );
        }
    }

    /// Waits up to `limit` for the watchdog to be reaped: whether it was.
    async fn until_exited(&self, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        while !self.exited.load(Ordering::SeqCst) {
            if Instant::now() >= until {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        true
    }

    /// A connection to its port on which what answers proved to be the server we started:
    /// it serves the proof, a file only a process of this user can read (its private
    /// `--public` directory), under a name nobody else was told. Asked without the secret
    /// path: another program that took the port first learns nothing from the request.
    /// What goes under the secret then goes on this connection ([`Conn`]). `Err`: nothing
    /// answered (yet), or not with a status; `Ok(None)`: something else answers there.
    async fn proven(&self, deadline: Instant) -> anyhow::Result<Option<Conn>> {
        let (name, content) = &self.proof;
        let mut conn = Conn::open(self.port, deadline).await?;
        let (status, body) = conn.request("GET", name, None, true, deadline).await?;
        if status == 503 {
            // whisper.cpp's server while it loads its model, in some versions.
            bail!("it is loading");
        }
        Ok((status == 200 && body == content.as_bytes()).then_some(conn))
    }

    /// Ready, and not ended.
    fn usable(&self) -> bool {
        !self.exited.load(Ordering::SeqCst) && *self.phase.borrow() == Phase::Ready
    }

    fn why(&self) -> String {
        let tail = self.stderr.lock().map(|s| s.clone()).unwrap_or_default();
        let last = tail
            .lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with("whisper_") && !l.starts_with("ggml_"))
            .unwrap_or("")
            .to_string();
        last
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.signal(libc::SIGKILL);
    }
}

#[derive(Default)]
struct State {
    server: Option<Arc<Server>>,
    /// Failed starts of `failed`'s server in a row, and when to try again.
    failures: u32,
    failed: Option<Key>,
    retry_at: Option<Instant>,
    /// What recognizing took here, per server ([`Pace`]): the few used last.
    pace: Paces,
}

/// How many servers' [`Pace`]s are kept: the one in use and a few before it (a model switched
/// back to soon), not one per model and CLI ever used.
const PACE_KEYS: usize = 4;

/// [`Pace`] per server, at most [`PACE_KEYS`]: the one noted least lately goes first.
#[derive(Debug, Default)]
struct Paces(std::collections::VecDeque<(Key, Pace)>);

impl Paces {
    fn get(&self, key: &Key) -> Option<Pace> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, p)| *p)
    }

    /// Changes `key`'s by `f` (from none yet), which makes it the one noted last.
    fn update(&mut self, key: &Key, f: impl FnOnce(&mut Pace)) {
        let mut pace = match self.0.iter().position(|(k, _)| k == key) {
            Some(i) => self.0.remove(i).map(|(_, p)| p).unwrap_or_default(),
            None => Pace::default(),
        };
        f(&mut pace);
        self.0.push_back((key.clone(), pace));
        while self.0.len() > PACE_KEYS {
            self.0.pop_front();
        }
    }
}

/// What recognizing a 30-second window took lately, for one model: by its server, and by the
/// CLI (the model's loading included). Each rises at once with a slower recording and falls by
/// halves with faster ones.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Pace {
    server: Option<Duration>,
    cli: Option<Duration>,
}

impl Pace {
    /// What a recording of `seconds` is expected to take: the slower of the two.
    fn expected(&self, seconds: f32) -> Option<Duration> {
        let per = match (self.server, self.cli) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }?;
        Some(per * windows(seconds))
    }

    /// A recognition of a recording of `seconds` took longer than `had` (it was given no
    /// more): `slot` is at least that from now on.
    fn at_least(slot: &mut Option<Duration>, had: Duration, seconds: f32) {
        let per = had / windows(seconds);
        *slot = Some(slot.map_or(per, |s| s.max(per)));
    }

    /// `took` for a recording of `seconds` noted in `slot`.
    fn note(slot: &mut Option<Duration>, took: Duration, seconds: f32) {
        let per = took / windows(seconds);
        *slot = Some(match *slot {
            Some(old) if old > per => (old + per) / 2,
            _ => per,
        });
    }
}

/// The 30-second windows whisper computes for a recording of `seconds` (one at least).
fn windows(seconds: f32) -> u32 {
    if seconds.is_finite() && seconds > 0.0 {
        ((seconds / 30.0).ceil() as u32).clamp(1, 20)
    } else {
        1
    }
}

/// The server of `serve`, started, kept and stopped.
struct Warm {
    options: Options,
    state: Mutex<State>,
    /// Requests being recognized by the server: it is not idle meanwhile.
    busy: AtomicUsize,
    last_used: Mutex<Instant>,
    ids: AtomicU64,
}

struct StopOnDrop(Arc<Warm>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        // Its Drop kills the group; a request under way keeps its own reference only until
        // it is dropped too.
        if let Ok(mut st) = self.0.state.lock() {
            if let Some(s) = st.server.take() {
                s.signal(libc::SIGKILL);
            }
        }
    }
}

/// The server beside `cli`, from the same package: by its path, then by the file it links to.
pub fn server_program(cli: &Path) -> Option<PathBuf> {
    let beside = |p: &Path| {
        let s = p.parent()?.join(SERVER_PROGRAM);
        is_executable(&s).then_some(s)
    };
    beside(cli).or_else(|| beside(&std::fs::canonicalize(cli).ok()?))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

impl Warm {
    fn new(options: Options) -> Self {
        Warm {
            options,
            state: Mutex::new(State::default()),
            busy: AtomicUsize::new(0),
            last_used: Mutex::new(Instant::now()),
            ids: AtomicU64::new(0),
        }
    }

    fn touch(&self) {
        if let Ok(mut t) = self.last_used.lock() {
            *t = Instant::now();
        }
    }

    fn key(&self, kind: &Kind) -> Result<Key, String> {
        let Kind::Whisper {
            program,
            model,
            language,
        } = kind
        else {
            return Err("the command engine runs your program for each recording".into());
        };
        if !self.options.server {
            return Err("no server (--no-server)".into());
        }
        if language != "auto" && !self.options.warm_fixed {
            return Err(format!(
                "with [voice] language = {language:?}, whisper-cli's window fitted to each \
                 recording is used (docs/voice.md)"
            ));
        }
        let server = server_program(program)
            .ok_or_else(|| format!("no {SERVER_PROGRAM} beside {}", program.display()))?;
        Ok(Key {
            program: server,
            model: model.clone(),
            cli: label(program),
        })
    }

    /// The server for `key` if it is ready; else it is started (unless it failed lately) and
    /// `None`: this recording goes to the CLI.
    fn ready(self: &Arc<Self>, key: &Key) -> Option<Arc<Server>> {
        let mut st = self.state.lock().ok()?;
        let now = st.server.as_ref().map(|s| {
            let phase = s.phase.borrow().clone();
            (&s.key == key, phase, s.exited.load(Ordering::SeqCst))
        });
        match now {
            Some((true, Phase::Ready, false)) => return st.server.clone(),
            Some((true, Phase::Starting, false)) => return None,
            Some((same, phase, exited)) => {
                // Another model or CLI ([voice] changed), or one that ended: stopped.
                let old = st.server.take().unwrap();
                if same && (exited || matches!(phase, Phase::Failed(_))) {
                    self.count_failure(&mut st, key);
                }
                tokio::spawn(async move { old.stop().await });
            }
            None => {}
        }
        self.start(&mut st, key);
        None
    }

    fn count_failure(&self, st: &mut State, key: &Key) {
        if st.failed.as_ref() != Some(key) {
            st.failed = Some(key.clone());
            st.failures = 0;
        }
        st.failures += 1;
        st.retry_at = Some(Instant::now() + Duration::from_secs(5) * st.failures);
    }

    fn start(self: &Arc<Self>, st: &mut State, key: &Key) {
        if st.server.is_some() {
            return;
        }
        if st.failed.as_ref() == Some(key) {
            if st.failures >= MAX_FAILURES {
                return;
            }
            if st.retry_at.is_some_and(|at| Instant::now() < at) {
                return;
            }
        }
        match self.spawn(key) {
            Ok(server) => {
                let server = Arc::new(server);
                st.server = Some(server.clone());
                self.touch();
                let warm = self.clone();
                tokio::spawn(async move { warm.until_ready(server).await });
            }
            Err(e) => {
                eprintln!("twr voice serve: {SERVER_PROGRAM} not started: {e:#}");
                self.count_failure(st, key);
            }
        }
    }

    fn spawn(&self, key: &Key) -> anyhow::Result<Server> {
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .and_then(|l| l.local_addr())
            .context("finding a free port")?
            .port();
        let prefix = format!("/{}", secret()?);
        // Only this user (and the server it starts) can read in it.
        let public = tempfile::Builder::new()
            .prefix("twr-voice-server-")
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()
            .context("making the server's directory")?;
        let proof = (format!("/{}", secret()?), secret()?);
        {
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt as _;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(public.path().join(&proof.0[1..]))
                .and_then(|mut f| f.write_all(proof.1.as_bytes()))
                .context("writing the server's proof")?;
        }
        let mut args: Vec<OsString> = vec![
            "-m".into(),
            key.model.clone().into(),
            "-bs".into(),
            "5".into(),
            "-bo".into(),
            "5".into(),
            "-nt".into(),
            "--host".into(),
            "127.0.0.1".into(),
            "--port".into(),
            port.to_string().into(),
            "--request-path".into(),
            prefix.clone().into(),
            "--public".into(),
            public.path().into(),
        ];
        if let Some(n) = engine::threads() {
            args.extend(["-t".into(), n.to_string().into()]);
        }
        keep_zombies();
        let mut command = tokio::process::Command::new("/bin/sh");
        // SAFETY: only async-signal-safe calls in the child. The shell needs to trap USR1
        // even if the voice process inherited it ignored or blocked.
        unsafe {
            command.pre_exec(|| {
                let mut signals: libc::sigset_t = std::mem::zeroed();
                if libc::sigemptyset(&mut signals) == -1
                    || libc::sigaddset(&mut signals, libc::SIGUSR1) == -1
                    || libc::signal(libc::SIGUSR1, libc::SIG_DFL) == libc::SIG_ERR
                    || libc::sigprocmask(libc::SIG_UNBLOCK, &signals, std::ptr::null_mut()) == -1
                {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command
            .arg("-c")
            .arg(WATCHDOG)
            .arg("twr-whisper-server")
            .arg(&key.program)
            .args(&args)
            .current_dir(public.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .with_context(|| format!("running {}", key.program.display()))?;
        let pipe = child.stdin.take().context("the server's watchdog pipe")?;
        let stderr = Arc::new(Mutex::new(String::new()));
        if let Some(mut err) = child.stderr.take() {
            let tail = stderr.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n) = err.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut t) = tail.lock() {
                        t.push_str(&String::from_utf8_lossy(&buf[..n]));
                        if t.len() > 8192 {
                            let cut = t.len() - 4096;
                            let cut = (cut..t.len()).find(|&i| t.is_char_boundary(i)).unwrap();
                            t.drain(..cut);
                        }
                    }
                }
            });
        }
        let (phase, _) = watch::channel(Phase::Starting);
        let leader = {
            let phase = phase.clone();
            // Its end, once its watchdog was reaped (and its group is never signalled again).
            Leader::start(child, move |why| {
                phase.send_if_modified(|p| {
                    if matches!(p, Phase::Failed(_)) {
                        return false;
                    }
                    *p = Phase::Failed(why.clone());
                    true
                });
            })?
        };
        Ok(Server {
            key: key.clone(),
            id: self.ids.fetch_add(1, Ordering::SeqCst),
            port,
            prefix,
            pgid: leader.pgid,
            exited: leader.exited.clone(),
            leader,
            phase,
            _pipe: pipe,
            _public: public,
            proof,
            stderr,
            lane: tokio::sync::Mutex::new(()),
        })
    }

    /// Waits for `server` to prove it is the one we started ([`Server::proven`]), then to
    /// answer its health check; marks it ready, or failed. Its failures are forgotten only
    /// once it recognized a recording ([`Warm::succeeded`]).
    async fn until_ready(self: Arc<Self>, server: Arc<Server>) {
        let until = Instant::now() + self.options.startup;
        let mut exits = server.phase.subscribe();
        let mut impostor = false;
        loop {
            if server.exited.load(Ordering::SeqCst) {
                break;
            }
            let step = Instant::now() + Duration::from_secs(2);
            // Proved, then asked its health on the same connection (the secret goes nowhere
            // else).
            let proven = match server.proven(step).await {
                Ok(Some(conn)) => Some(conn),
                Ok(None) => {
                    impostor = true;
                    break;
                }
                Err(_) => None,
            };
            if let Some(mut conn) = proven {
                let health = format!("{}/health", server.prefix);
                if let Ok((200, _)) = conn.request("GET", &health, None, false, step).await {
                    if server.exited.load(Ordering::SeqCst) {
                        break;
                    }
                    let ready = server.phase.send_if_modified(|p| {
                        let starting = *p == Phase::Starting;
                        if starting {
                            *p = Phase::Ready;
                        }
                        starting
                    });
                    if ready {
                        eprintln!(
                            "twr voice serve: {SERVER_PROGRAM} ready ({})",
                            server.key.model.display()
                        );
                    }
                    return;
                }
            }
            if Instant::now() >= until {
                break;
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                _ = exits.changed() => {}
            }
        }
        let why = if impostor {
            format!(
                "another program answers on its port ({}); it is not used",
                server.port
            )
        } else {
            match &*server.phase.borrow() {
                Phase::Failed(w) => w.clone(),
                _ => format!("not ready after {} seconds", self.options.startup.as_secs()),
            }
        };
        // What it said is of no help when another program is there instead.
        let detail = if impostor {
            String::new()
        } else {
            server.why()
        };
        eprintln!(
            "twr voice serve: {SERVER_PROGRAM} failed to start: {why}{}{detail}; recognizing with {}",
            if detail.is_empty() { "" } else { ": " },
            server.key.cli
        );
        self.fail(&server, why);
    }

    /// `key`'s server recognized a recording: its failures before are forgotten.
    fn succeeded(&self, key: &Key) {
        if let Ok(mut st) = self.state.lock() {
            if st.failed.as_ref() == Some(key) {
                st.failed = None;
                st.failures = 0;
                st.retry_at = None;
            }
        }
    }

    /// `server` failed: it is stopped, and started again later (unless it failed too often).
    fn fail(&self, server: &Arc<Server>, why: String) {
        self.retire(server, why, true);
    }

    /// `server` is stopped; with `failed`, that counts as one of its failures ([`MAX_FAILURES`],
    /// and a moment before it is started again), else it is started again on next use.
    fn retire(&self, server: &Arc<Server>, why: String, failed: bool) {
        server.phase.send_if_modified(|p| {
            if matches!(p, Phase::Failed(_)) {
                return false;
            }
            *p = Phase::Failed(why.clone());
            true
        });
        let mut taken = None;
        if let Ok(mut st) = self.state.lock() {
            if st.server.as_ref().is_some_and(|s| s.id == server.id) {
                taken = st.server.take();
                if failed {
                    self.count_failure(&mut st, &server.key);
                }
            }
        }
        if let Some(s) = taken {
            tokio::spawn(async move { s.stop().await });
        }
    }

    async fn stop_server(&self) {
        let server = self.state.lock().ok().and_then(|mut st| st.server.take());
        if let Some(s) = server {
            s.stop().await;
        }
    }

    async fn idle_loop(self: Arc<Self>) {
        let tick =
            (self.options.idle / 4).clamp(Duration::from_millis(10), Duration::from_secs(15));
        loop {
            tokio::time::sleep(tick).await;
            let idle = self
                .last_used
                .lock()
                .map(|t| t.elapsed() >= self.options.idle)
                .unwrap_or(false);
            if idle && self.busy.load(Ordering::SeqCst) == 0 {
                // One still starting is left to start (or fail): it is not idle yet.
                let server = self.state.lock().ok().and_then(|mut st| {
                    let starting = st
                        .server
                        .as_ref()
                        .is_some_and(|s| *s.phase.borrow() == Phase::Starting);
                    if starting {
                        None
                    } else {
                        st.server.take()
                    }
                });
                if let Some(s) = server {
                    eprintln!(
                        "twr voice serve: {SERVER_PROGRAM} stopped after {} s without a recording",
                        self.options.idle.as_secs()
                    );
                    s.stop().await;
                }
            }
        }
    }

    /// `warm`: the server for `setup`, started and ready; else why there is none.
    async fn warm(self: &Arc<Self>, setup: &Setup) -> Result<(), String> {
        let kind = engine::resolve(&setup.voice, &setup.data_dir, setup.path.as_deref())
            .map_err(|e| format!("{e:#}"))?;
        let key = self.key(&kind)?;
        self.touch();
        if self.ready(&key).is_some() {
            return Ok(());
        }
        let server = self
            .state
            .lock()
            .ok()
            .and_then(|st| st.server.clone())
            .filter(|s| s.key == key);
        let Some(server) = server else {
            return Err(format!(
                "{SERVER_PROGRAM} failed to start; recognizing with {}",
                key.cli
            ));
        };
        let mut phase = server.phase.subscribe();
        let wait = async {
            phase
                .wait_for(|p| *p != Phase::Starting)
                .await
                .map(|p| p.clone())
        };
        let limit = self.options.startup + Duration::from_secs(1);
        match tokio::time::timeout(limit, wait).await {
            Ok(Ok(Phase::Ready)) => Ok(()),
            Ok(Ok(Phase::Failed(why))) => Err(format!("{SERVER_PROGRAM} failed: {why}")),
            _ => Err(format!("{SERVER_PROGRAM} did not start")),
        }
    }

    /// What recognizing took here for `key` lately.
    fn pace(&self, key: &Key) -> Pace {
        self.state
            .lock()
            .ok()
            .and_then(|st| st.pace.get(key))
            .unwrap_or_default()
    }

    fn with_pace(&self, key: &Key, f: impl FnOnce(&mut Pace)) {
        if let Ok(mut st) = self.state.lock() {
            st.pace.update(key, f);
        }
    }

    /// The text of `recording`, as `twr voice transcribe` says it with `setup`, and what
    /// recognized it. `local_only`: only by a recognizer that keeps the audio on this machine
    /// (the one `setup` names now), else an error and nothing run.
    async fn transcribe(
        self: &Arc<Self>,
        setup: &Setup,
        recording: &[u8],
        hint: &[String],
        local_only: bool,
    ) -> anyhow::Result<(String, &'static str)> {
        let kind = engine::resolve(&setup.voice, &setup.data_dir, setup.path.as_deref())?;
        if local_only {
            engine::require_local(&kind)?;
        }
        let timeout = Duration::from_secs(setup.voice.timeout_secs);
        let deadline = Instant::now() + timeout;
        let words = engine::hint_words(hint);
        let rec = crate::wav::check(recording)?;
        if rec.peak < engine::SILENCE_PEAK {
            return Ok((String::new(), "silence"));
        }
        // Only where the CLI shows whisper its whole window (see the module's docs).
        let whole = |language: &str| engine::audio_context(rec.seconds, language).is_none();
        // The server for this model, where the CLI's time is the same work as its own (noted
        // for its budget), and how long it had for this recording if it took it and did not
        // answer in time.
        let mut paced: Option<Key> = None;
        let mut missed: Option<Duration> = None;
        if let (Kind::Whisper { language, .. }, Ok(key)) = (&kind, self.key(&kind)) {
            self.touch();
            let server = if self.options.warm_fixed || whole(language) {
                paced = Some(key.clone());
                // Only when the time can be shared: else the CLI has it all, as `transcribe`.
                split_fits(rec.seconds, timeout, self.pace(&key))
                    .then(|| self.ready(&key))
                    .flatten()
            } else {
                None
            };
            if let Some(server) = server {
                self.busy.fetch_add(1, Ordering::SeqCst);
                let pace = self.pace(&key);
                let budget = server_budget(rec.seconds, timeout, pace);
                // The server's time ends here at the latest: the rest is the CLI's.
                let latest = deadline
                    .checked_sub(cli_reserve(rec.seconds, timeout, pace))
                    .unwrap_or_else(Instant::now);
                // Its turn is waited for (the recording before it, a speculative one) only
                // while it could still have its whole time before `latest`; else the CLI.
                let wait = latest
                    .saturating_duration_since(Instant::now())
                    .saturating_sub(budget);
                let turn = tokio::time::timeout(wait, server.lane.lock()).await.ok();
                let mut outcome = None;
                if let Some(turn) = turn.filter(|_| server.usable()) {
                    let fields = [
                        ("response_format", "json".to_string()),
                        ("language", language.clone()),
                        ("prompt", engine::prompt(&words).unwrap_or_default()),
                        // The whole window, as the CLI without `-ac`.
                        ("audio_ctx", "0".to_string()),
                        ("no_timestamps", "true".to_string()),
                    ];
                    let began = Instant::now();
                    let by = (began + budget).min(latest);
                    // The port is still the server's: what holds it now proves it is, and the
                    // recording goes on that same connection (one that died since and another
                    // program in its place would not prove it; nor can another program answer
                    // on a connection the server accepted).
                    let result = match server.proven(by).await {
                        Ok(Some(mut conn)) => infer(&server, &mut conn, &fields, recording, by)
                            .await
                            .map_err(|e| {
                                // It has the recording, and is still at it.
                                let slow = e.downcast_ref::<Late>().is_some_and(|l| l.sent);
                                (e, slow)
                            }),
                        Ok(None) => Err((
                            anyhow!("another program answers on its port ({})", server.port),
                            false,
                        )),
                        Err(e) => Err((e, false)),
                    };
                    // Its turn is held until it is retired, should it be: the next recording
                    // then goes to the CLI, not to it.
                    outcome = Some((result, began.elapsed(), turn));
                }
                self.busy.fetch_sub(1, Ordering::SeqCst);
                self.touch();
                match outcome {
                    Some((Ok(raw), took, _turn)) => {
                        self.with_pace(&key, |p| Pace::note(&mut p.server, took, rec.seconds));
                        self.succeeded(&key);
                        return Ok((crate::text::clean(&raw), "whisper-server"));
                    }
                    // It took the recording and did not answer in its time: stopped, and the
                    // CLI has the recording. Whether that counts as a failure is told by what
                    // the CLI takes (below).
                    Some((Err((e, true)), took, _turn)) => {
                        eprintln!(
                            "twr voice serve: {SERVER_PROGRAM} gave no text in {:.1} s; \
                             stopped, recognizing with {}",
                            took.as_secs_f32(),
                            key.cli
                        );
                        self.retire(&server, format!("{e:#}"), false);
                        missed = Some(took);
                    }
                    // Failed: stopped, and the CLI has the recording.
                    Some((Err((e, false)), _, _turn)) => {
                        eprintln!(
                            "twr voice serve: {SERVER_PROGRAM} failed ({e:#}); recognizing with {}",
                            key.cli
                        );
                        self.fail(&server, format!("{e:#}"));
                    }
                    // Its turn did not come in time, or it was retired meanwhile.
                    None => {}
                }
            }
        }
        // `twr voice transcribe`'s own way, within what is left of the same time.
        let left = deadline.saturating_duration_since(Instant::now());
        let via = match &kind {
            Kind::Whisper { .. } => "whisper-cli",
            Kind::Command(_) => "command",
        };
        if left.is_zero() {
            let program = match &kind {
                Kind::Whisper { program, .. } => label(program),
                Kind::Command(argv) => label(Path::new(&argv[0])),
            };
            bail!("{program}: no text after {} seconds", timeout.as_secs());
        }
        let began = Instant::now();
        let result = engine::transcribe(&kind, recording, left, &words).await;
        let took = began.elapsed();
        if let Some(key) = paced {
            match &result {
                Ok(_) => {
                    self.with_pace(&key, |p| Pace::note(&mut p.cli, took, rec.seconds));
                    if let Some(missed) = missed {
                        self.judge(&key, missed, took, rec.seconds);
                    }
                }
                // Out of time: it takes longer than it had, and so may the server that missed
                // before it (nothing says it hung). Both are noted as at least that: the next
                // recording's time is shared by it, or the CLI's whole ([`split_fits`]).
                Err(_) if took + TIMED_OUT_SLACK >= left => {
                    self.with_pace(&key, |p| {
                        Pace::at_least(&mut p.cli, left, rec.seconds);
                        if let Some(missed) = missed {
                            Pace::at_least(&mut p.server, missed, rec.seconds);
                        }
                    });
                    if missed.is_some() {
                        eprintln!(
                            "twr voice serve: {} gave no text in {:.1} s either: the next \
                             recording's time is given as it needs",
                            key.cli,
                            left.as_secs_f32()
                        );
                    }
                }
                Err(_) => {}
            }
        }
        Ok((result?, via))
    }

    /// `key`'s server did not answer a recording in `missed`; the CLI then recognized it in
    /// `cli`. Hung if it had [`HUNG_FACTOR`] times that (a failure); else slow: it is given
    /// more from now on.
    fn judge(&self, key: &Key, missed: Duration, cli: Duration, seconds: f32) {
        if missed >= cli * HUNG_FACTOR + Duration::from_millis(500) {
            eprintln!(
                "twr voice serve: {SERVER_PROGRAM} is hung ({} took {:.1} s)",
                key.cli,
                cli.as_secs_f32()
            );
            if let Ok(mut st) = self.state.lock() {
                self.count_failure(&mut st, key);
            }
        } else {
            // Slower than it was given time for: at least what it had, from now on.
            self.with_pace(key, |p| {
                let per = missed / windows(seconds);
                p.server = Some(p.server.map_or(per, |s| s.max(per)));
            });
            eprintln!(
                "twr voice serve: {SERVER_PROGRAM} is slow ({} took {:.1} s): given more time",
                key.cli,
                cli.as_secs_f32()
            );
        }
    }
}

/// How long the server is given for a recording of `seconds` when recognizing may take
/// `timeout` and took `pace` here lately: [`SERVER_WAIT`] (and more for a longer recording),
/// or [`SLOW_FACTOR`] times what it is expected to take, whichever is longer; never more than
/// leaves the CLI its [`cli_reserve`].
fn server_budget(seconds: f32, timeout: Duration, pace: Pace) -> Duration {
    let learned = pace
        .expected(seconds)
        .map_or(Duration::ZERO, |e| e * SLOW_FACTOR);
    server_wait(seconds)
        .max(learned)
        .min(timeout.saturating_sub(cli_reserve(seconds, timeout, pace)))
}

/// [`SERVER_WAIT`], and [`SERVER_WAIT_PER_SECOND`] more per second of a recording of
/// `seconds`: what the server is given before anything was learned here.
fn server_wait(seconds: f32) -> Duration {
    SERVER_WAIT
        + SERVER_WAIT_PER_SECOND.mul_f32(if seconds.is_finite() {
            seconds.clamp(0.0, 600.0)
        } else {
            0.0
        })
}

/// Whether `timeout` can be shared between the server and, should it not answer, the CLI for
/// a recording of `seconds`: the server's budget covers what recognizing it is expected to
/// take here (its usual [`server_wait`] until anything was learned), and what is kept for
/// the CLI is more than the CLI took here (when it ran). Otherwise both could run out of
/// time (`timeout_secs = 5`, a model taking 3 s either way): the CLI then has the whole time,
/// as `twr voice transcribe`.
fn split_fits(seconds: f32, timeout: Duration, pace: Pace) -> bool {
    let need = pace
        .expected(seconds)
        .unwrap_or_else(|| server_wait(seconds));
    let cli = pace.cli.map_or(Duration::ZERO, |c| c * windows(seconds));
    server_budget(seconds, timeout, pace) >= need && cli_reserve(seconds, timeout, pace) > cli
}

/// What is kept for the CLI, should the server not answer: twice what the CLI took here for a
/// recording that long ([`SERVER_WAIT`] at least), half the recognition's time at most, and
/// half of it until the CLI ran here.
fn cli_reserve(seconds: f32, timeout: Duration, pace: Pace) -> Duration {
    match pace.cli {
        Some(per) => (per * windows(seconds) * 2)
            .max(SERVER_WAIT)
            .min(timeout / 2),
        None => timeout / 2,
    }
}

fn label(program: &Path) -> String {
    program
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| program.display().to_string())
}

/// 128 random bits, in hex.
fn secret() -> anyhow::Result<String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .context("reading /dev/urandom")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// One recognition by `server`, on `conn` (where it proved itself): its reply's `text`.
async fn infer(
    server: &Server,
    conn: &mut Conn,
    fields: &[(&str, String)],
    recording: &[u8],
    deadline: Instant,
) -> anyhow::Result<String> {
    let boundary = format!("twr-{}", secret()?);
    let mut body = Vec::with_capacity(recording.len() + 1024);
    for (name, value) in fields {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; \
             filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(recording);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let path = format!("{}/inference", server.prefix);
    let content_type = format!("multipart/form-data; boundary={boundary}");
    let (status, reply) = conn
        .request("POST", &path, Some((&content_type, &body)), false, deadline)
        .await?;
    let reply: Value =
        serde_json::from_slice(&reply).map_err(|_| anyhow!("its reply ({status}) is not JSON"))?;
    if let Some(e) = reply.get("error").and_then(Value::as_str) {
        bail!("{e} ({status})");
    }
    if status != 200 {
        bail!("it answered {status}");
    }
    reply
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .context("its reply has no text")
}

/// No reply by the deadline; `sent`: the request had been sent whole (the server has it).
#[derive(Debug)]
struct Late {
    sent: bool,
}

impl std::fmt::Display for Late {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no reply in time")
    }
}

impl std::error::Error for Late {}

/// The longest head of a reply read.
const MAX_HEAD: usize = 64 * 1024;

/// An HTTP/1.1 connection to 127.0.0.1, kept alive between requests: whoever answered one
/// request on it answers the next ones (an established connection is the process's that
/// accepted it, whoever binds the port later). Replies are read by their `Content-Length`;
/// one without, or one that says `Connection: close`, leaves it closed, and a request on a
/// closed connection is never sent.
struct Conn {
    io: BufReader<TcpStream>,
    port: u16,
    /// Another request may go on it.
    open: bool,
}

impl Conn {
    /// Connects to 127.0.0.1:`port` by `deadline`.
    async fn open(port: u16, deadline: Instant) -> anyhow::Result<Conn> {
        let left = deadline.saturating_duration_since(Instant::now());
        let stream = tokio::time::timeout(left, TcpStream::connect(("127.0.0.1", port)))
            .await
            .map_err(|_| anyhow!("no reply in time"))?
            .context("connecting")?;
        Ok(Conn {
            io: BufReader::new(stream),
            port,
            open: true,
        })
    }

    /// One request on it, until `deadline`: the reply's status and body. With `keep`, the
    /// connection is asked to stay open for another (`Connection: keep-alive`), else to close.
    /// `Err` when it is closed (by either side) before its reply was read whole.
    async fn request(
        &mut self,
        method: &str,
        path: &str,
        body: Option<(&str, &[u8])>,
        keep: bool,
        deadline: Instant,
    ) -> anyhow::Result<(u16, Vec<u8>)> {
        if !self.open {
            bail!("the connection it proved itself on was closed");
        }
        // Whatever happens, it is used again only once the reply was read whole.
        self.open = false;
        let port = self.port;
        // Set once the request is sent whole: a reply late after it is the server's own time.
        let mut sent = false;
        let work = async {
            let connection = if keep { "keep-alive" } else { "close" };
            let mut head = format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: {connection}\r\n"
            );
            if let Some((content_type, bytes)) = body {
                head.push_str(&format!(
                    "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
                    bytes.len()
                ));
            }
            head.push_str("\r\n");
            let conn = self.io.get_mut();
            conn.write_all(head.as_bytes()).await.context("sending")?;
            if let Some((_, bytes)) = body {
                conn.write_all(bytes).await.context("sending")?;
            }
            conn.flush().await.context("sending")?;
            sent = true;
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let n = (&mut self.io)
                    .take((MAX_HEAD - head.len()) as u64)
                    .read_until(b'\n', &mut head)
                    .await
                    .context("reading its reply")?;
                if n == 0 {
                    bail!(if head.len() >= MAX_HEAD {
                        "its reply's head is too long"
                    } else {
                        "it closed the connection"
                    });
                }
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            let status: u16 = head
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse().ok())
                .context("its reply has no status")?;
            let header = |name: &str| {
                head.lines().skip(1).find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case(name)
                        .then(|| v.trim().to_ascii_lowercase())
                })
            };
            let closes = header("connection").is_some_and(|v| v.contains("close"));
            if header("transfer-encoding").is_some_and(|v| v != "identity") {
                bail!("its reply is chunked");
            }
            let mut body = Vec::new();
            let reusable = match header("content-length") {
                Some(n) => {
                    let n: u64 = n.parse().context("its reply's length")?;
                    if n > MAX_REPLY {
                        bail!("its reply is too long ({n} bytes)");
                    }
                    (&mut self.io)
                        .take(n)
                        .read_to_end(&mut body)
                        .await
                        .context("reading its reply")?;
                    if body.len() as u64 != n {
                        bail!("it closed the connection");
                    }
                    !closes
                }
                // Until it closes.
                None => {
                    (&mut self.io)
                        .take(MAX_REPLY)
                        .read_to_end(&mut body)
                        .await
                        .context("reading its reply")?;
                    false
                }
            };
            anyhow::Ok((status, body, reusable))
        };
        let left = deadline.saturating_duration_since(Instant::now());
        let done = tokio::time::timeout(left, work).await;
        let (status, body, reusable) = done.map_err(|_| Late { sent })??;
        self.open = keep && reusable;
        Ok((status, body))
    }
}

/// Standard base64 (padding optional, whitespace ignored).
fn base64(s: &str) -> anyhow::Result<Vec<u8>> {
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    let mut padding = false;
    for c in s.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'=' {
            padding = true;
            continue;
        }
        if padding {
            bail!("data after padding");
        }
        let v = value(c).context("a character outside base64")?;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if bits >= 6 {
        bail!("cut short");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::{encode, RATE};
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncBufReadExt, BufReader as TokioBufReader};
    use tokio::net::TcpListener;

    #[test]
    fn base64_decodes_what_browsers_encode() {
        assert_eq!(base64("UklGRg==").unwrap(), b"RIFF");
        assert_eq!(base64("UklGRiQ").unwrap(), b"RIFF$");
        assert_eq!(base64("aGk=\n").unwrap(), b"hi");
        assert!(base64("a$b=").is_err());
        assert!(base64("a").is_err());
    }

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn b64(bytes: &[u8]) -> String {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().fold(0u32, |a, b| (a << 8) | *b as u32) << (8 * (3 - chunk.len()));
            for i in 0..=chunk.len() {
                out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
            out.extend(std::iter::repeat_n('=', 3 - chunk.len()));
        }
        out
    }

    fn speech() -> Vec<u8> {
        let samples: Vec<i16> = (0..RATE as usize)
            .map(|i| if i % 32 < 16 { 8000 } else { -8000 })
            .collect();
        encode(&samples)
    }

    /// A machine with a fake whisper-cli and (optionally) a fake whisper-server beside it.
    /// The fake server records its arguments and pid and sleeps: the test answers on the
    /// port it was given ([`FakeServer`]).
    struct Rig {
        dir: tempfile::TempDir,
        bin: PathBuf,
        model: PathBuf,
    }

    impl Rig {
        fn new(server: bool) -> Rig {
            let dir = tempfile::tempdir().unwrap();
            let bin = dir.path().join("bin");
            std::fs::create_dir(&bin).unwrap();
            // The CLI says where its text came from, and counts its runs.
            script(
                &bin,
                "whisper-cli",
                "echo run >> \"$0.runs\"; printf '%s\\n' \"$@\" > \"$0.args\"; printf ' Said by the cli.\\n'",
            );
            if server {
                script(
                    &bin,
                    "whisper-server",
                    // Its pid first: once its arguments are there, so is its pid.
                    "echo $$ > \"$0.pid\"; printf '%s\\n' \"$@\" > \"$0.args.tmp\"; mv \"$0.args.tmp\" \"$0.args\"; exec sleep 300",
                );
            }
            let model = dir.path().join("m.bin");
            std::fs::write(&model, b"m").unwrap();
            Rig { dir, bin, model }
        }
        fn setup(&self) -> Setup {
            let voice = VoiceConfig {
                whisper: self.bin.join("whisper-cli").to_string_lossy().into_owned(),
                model: self.model.to_string_lossy().into_owned(),
                language: "auto".into(),
                timeout_secs: 10,
                ..VoiceConfig::default()
            };
            Setup {
                voice,
                data_dir: self.dir.path().to_path_buf(),
                path: Some(self.bin.as_os_str().to_owned()),
            }
        }
        fn cli_runs(&self) -> usize {
            std::fs::read_to_string(self.bin.join("whisper-cli.runs"))
                .map(|s| s.lines().count())
                .unwrap_or(0)
        }
        fn server_args(&self) -> Option<Vec<String>> {
            std::fs::read_to_string(self.bin.join("whisper-server.args"))
                .ok()
                .map(|s| s.lines().map(str::to_owned).collect())
        }
        async fn wait_server_args(&self) -> Vec<String> {
            for _ in 0..200 {
                if let Some(a) = self.server_args() {
                    return a;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the server was not started");
        }
        fn server_pid(&self) -> i32 {
            std::fs::read_to_string(self.bin.join("whisper-server.pid"))
                .unwrap()
                .trim()
                .parse()
                .unwrap()
        }
    }

    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only checks that the process exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    async fn gone(pid: i32) -> bool {
        for _ in 0..300 {
            if !alive(pid) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }

    fn arg(args: &[String], name: &str) -> String {
        let at = args.iter().position(|a| a == name).unwrap();
        args[at + 1].clone()
    }

    /// What the fake server got: the path and the form's fields.
    #[derive(Debug, Clone)]
    struct Got {
        path: String,
        fields: Vec<(String, Vec<u8>)>,
    }

    /// Answers on the port of `args` like whisper-server: its `--public` files, health, then
    /// `reply` per inference.
    async fn fake_server(
        args: &[String],
        reply: impl Fn(&Got) -> (u16, String) + Send + Sync + 'static,
    ) -> mpsc::UnboundedReceiver<Got> {
        fake_server_on(args, true, |_, _| {}, reply).await
    }

    /// [`fake_server`] that keeps its connections open between requests (`keep`) or closes
    /// each after one reply, and tells `seen` each request's connection (from 0) and path.
    async fn fake_server_on(
        args: &[String],
        keep: bool,
        seen: impl Fn(usize, &str) + Send + Sync + 'static,
        reply: impl Fn(&Got) -> (u16, String) + Send + Sync + 'static,
    ) -> mpsc::UnboundedReceiver<Got> {
        let port: u16 = arg(args, "--port").parse().unwrap();
        let prefix = arg(args, "--request-path");
        let public = PathBuf::from(arg(args, "--public"));
        let (tx, rx) = mpsc::unbounded_channel();
        listen_on(port, keep, move |conn, head, path, body| {
            seen(conn, path);
            let file = path
                .strip_prefix('/')
                .filter(|f| !f.is_empty() && !f.contains('/'))
                .and_then(|f| std::fs::read_to_string(public.join(f)).ok());
            if let Some(content) = file {
                (200, content)
            } else if path == format!("{prefix}/health") {
                (200, "{\"status\":\"ok\"}".to_string())
            } else if path == format!("{prefix}/inference") {
                let got = Got {
                    path: path.to_string(),
                    fields: multipart(head, body),
                };
                let r = reply(&got);
                let _ = tx.send(got);
                r
            } else {
                (404, "File Not Found".to_string())
            }
        })
        .await;
        rx
    }

    /// Answers HTTP/1.1 requests on 127.0.0.1:`port` with `reply` (its head, path, body),
    /// keeping each connection open between requests, as whisper-server does.
    async fn listen(
        port: u16,
        reply: impl Fn(&str, &str, &[u8]) -> (u16, String) + Send + Sync + 'static,
    ) {
        listen_on(port, true, move |_, head, path, body| {
            reply(head, path, body)
        })
        .await
    }

    /// [`listen`], each connection kept open between requests (`keep`, until the client asks
    /// to close) or closed after one reply; `reply` is told which connection (from 0).
    async fn listen_on(
        port: u16,
        keep: bool,
        reply: impl Fn(usize, &str, &str, &[u8]) -> (u16, String) + Send + Sync + 'static,
    ) {
        let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        let reply = Arc::new(reply);
        let serial = Arc::new(tokio::sync::Mutex::new(()));
        tokio::spawn(async move {
            for id in 0.. {
                let Ok((conn, _)) = listener.accept().await else {
                    break;
                };
                let (reply, serial) = (reply.clone(), serial.clone());
                tokio::spawn(async move {
                    let mut conn = TokioBufReader::new(conn);
                    loop {
                        let mut head = String::new();
                        let mut length = 0usize;
                        loop {
                            let mut line = String::new();
                            if conn.read_line(&mut line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            if let Some(v) =
                                line.to_ascii_lowercase().strip_prefix("content-length:")
                            {
                                length = v.trim().parse().unwrap();
                            }
                            if line == "\r\n" {
                                break;
                            }
                            head.push_str(&line);
                        }
                        let mut body = vec![0; length];
                        if conn.read_exact(&mut body).await.is_err() {
                            return;
                        }
                        let path = head.split_whitespace().nth(1).unwrap().to_string();
                        let (status, mut text) = reply(id, &head, &path, &body);
                        // Status 0: it never answers (hung), the connection held open.
                        if status == 0 {
                            std::future::pending::<()>().await;
                        }
                        // A reply [`delayed`]: after that long, one at a time.
                        if let Some((ms, rest)) = text
                            .strip_prefix(DELAY)
                            .and_then(|t| t.split_once('\0'))
                            .map(|(ms, rest)| (ms.parse::<u64>().unwrap(), rest.to_string()))
                        {
                            let _one = serial.lock().await;
                            tokio::time::sleep(Duration::from_millis(ms)).await;
                            text = rest;
                        }
                        let more = keep && !head.to_ascii_lowercase().contains("connection: close");
                        let connection = if more {
                            "Keep-Alive: timeout=5, max=100"
                        } else {
                            "Connection: close"
                        };
                        let out = format!(
                            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n{connection}\r\n\r\n{text}",
                            text.len()
                        );
                        if conn.get_mut().write_all(out.as_bytes()).await.is_err() || !more {
                            let _ = conn.get_mut().shutdown().await;
                            return;
                        }
                    }
                });
            }
        });
    }

    const DELAY: &str = "\0delay:";

    /// A 200 reply of `text` the fake server sends `ms` after the request, recognizing one
    /// at a time as whisper-server does.
    fn delayed(ms: u64, text: &str) -> (u16, String) {
        (200, format!("{DELAY}{ms}\0{text}"))
    }

    fn multipart(head: &str, body: &[u8]) -> Vec<(String, Vec<u8>)> {
        let boundary = head
            .split("boundary=")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .trim();
        let sep = format!("--{boundary}");
        let mut out = Vec::new();
        let text = body;
        let mut at = 0;
        let find = |hay: &[u8], needle: &[u8], from: usize| {
            hay[from..]
                .windows(needle.len())
                .position(|w| w == needle)
                .map(|p| p + from)
        };
        while let Some(start) = find(text, sep.as_bytes(), at) {
            let part = start + sep.len();
            if text[part..].starts_with(b"--") {
                break;
            }
            let head_end = find(text, b"\r\n\r\n", part).unwrap();
            let h = String::from_utf8_lossy(&text[part..head_end]).into_owned();
            let name = h
                .split("name=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_string();
            let next = find(text, sep.as_bytes(), head_end).unwrap();
            out.push((name, text[head_end + 4..next - 2].to_vec()));
            at = next;
        }
        out
    }

    fn field(got: &Got, name: &str) -> String {
        String::from_utf8_lossy(&got.fields.iter().find(|(n, _)| n == name).unwrap().1).into_owned()
    }

    /// The protocol driven through a pipe: requests in, answers out.
    struct Client {
        tx: tokio::io::DuplexStream,
        rx: tokio::io::Lines<TokioBufReader<tokio::io::DuplexStream>>,
        done: tokio::task::JoinHandle<anyhow::Result<()>>,
    }

    impl Client {
        fn start(setup: impl Fn() -> Setup + Send + Sync + 'static, options: Options) -> Client {
            let (tx, input) = tokio::io::duplex(1 << 22);
            let (output, rx) = tokio::io::duplex(1 << 22);
            let done = tokio::spawn(run(input, output, move || Ok(setup()), options));
            Client {
                tx,
                rx: TokioBufReader::new(rx).lines(),
                done,
            }
        }
        async fn send(&mut self, v: Value) {
            self.tx
                .write_all(format!("{v}\n").as_bytes())
                .await
                .unwrap();
        }
        async fn next(&mut self) -> Value {
            let line = tokio::time::timeout(Duration::from_secs(10), self.rx.next_line())
                .await
                .expect("an answer")
                .unwrap()
                .unwrap();
            serde_json::from_str(&line).unwrap()
        }
        async fn transcribe(&mut self, id: u32, wav: &[u8], hint: Value) -> Value {
            self.send(json!({"id": id, "op": "transcribe", "wav": b64(wav), "hint": hint}))
                .await;
            self.next().await
        }
    }

    #[tokio::test]
    async fn a_warm_server_recognizes_with_the_clis_settings() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let mut c = Client::start(move || r.setup(), Options::default());
        assert_eq!(
            c.next().await,
            json!({"type": "ready", "protocol": 1, "features": ["local_only", "adaptive"]})
        );
        c.send(json!({"id": "w", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let mut got = fake_server(&args, |_| {
            (200, "{\"text\":\" Stop the api worker.\\n\"}".into())
        })
        .await;
        assert_eq!(c.next().await, json!({"id": "w", "warm": true}));
        // The model, beam search of 5 as the CLI's default, no timestamps, and only here.
        assert_eq!(arg(&args, "-m"), rig.model.to_str().unwrap());
        assert_eq!(arg(&args, "-bs"), "5");
        assert_eq!(arg(&args, "-bo"), "5");
        assert!(args.contains(&"-nt".to_string()));
        assert_eq!(arg(&args, "--host"), "127.0.0.1");
        let prefix = arg(&args, "--request-path");
        assert_eq!(prefix.len(), 33, "{prefix}");
        assert!(prefix[1..].bytes().all(|b| b.is_ascii_hexdigit()));
        // It serves nothing but its proof: one file, of this user only, in a directory of
        // this user only.
        let public = PathBuf::from(arg(&args, "--public"));
        let files: Vec<_> = std::fs::read_dir(&public)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1, "{files:?}");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&files[0]), 0o600);
        assert_eq!(mode(&public), 0o700);
        assert!(!files[0].to_string_lossy().contains(&prefix[1..]));

        let a = c
            .transcribe(1, &speech(), json!(["api docs", "-x", "api"]))
            .await;
        assert_eq!(
            a,
            json!({"id": 1, "text": "Stop the api worker.", "via": "whisper-server"})
        );
        let got = got.recv().await.unwrap();
        assert_eq!(got.path, format!("{prefix}/inference"));
        assert_eq!(field(&got, "language"), "auto");
        assert_eq!(field(&got, "prompt"), "api, docs.", "the CLI's --prompt");
        assert_eq!(
            field(&got, "audio_ctx"),
            "0",
            "the whole window, as the CLI's"
        );
        assert_eq!(field(&got, "no_timestamps"), "true");
        assert_eq!(field(&got, "response_format"), "json");
        assert_eq!(
            &got.fields.iter().find(|(n, _)| n == "file").unwrap().1[..],
            &speech()[..]
        );
        assert_eq!(rig.cli_runs(), 0);

        // Silence, and what transcribe refuses, are answered as it would.
        let quiet = encode(&vec![3; RATE as usize]);
        assert_eq!(
            c.transcribe(2, &quiet, json!([])).await,
            json!({"id": 2, "text": "", "via": "silence"})
        );
        let e = c.transcribe(3, b"junk", json!([])).await;
        assert!(e["error"].as_str().unwrap().contains("not a WAV"), "{e}");
        c.send(json!({"id": 4, "op": "nope"})).await;
        assert!(c.next().await["error"]
            .as_str()
            .unwrap()
            .contains("unknown op"));
        c.tx.write_all(b"not json\n").await.unwrap();
        assert_eq!(c.next().await["id"], Value::Null);

        // The end of input stops the server's whole process group.
        let pid = rig.server_pid();
        assert!(alive(pid));
        drop(c.tx);
        c.done.await.unwrap().unwrap();
        assert!(gone(pid).await, "whisper-server is stopped");
        assert!(!public.exists(), "its directory is removed");
    }

    /// A proven server that takes the recording and never answers is given its own few
    /// seconds, not the recognition's whole time: then it is stopped, and the CLI recognizes
    /// the recording in the time left. The next one starts a new server.
    #[tokio::test]
    async fn a_server_that_never_answers_leaves_the_cli_its_time() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let mut c = Client::start(move || r.setup(), Options::default());
        c.next().await;
        c.send(json!({"id": "w", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let pid = rig.server_pid();
        let _got = fake_server(&args, |_| (0, String::new())).await;
        assert_eq!(c.next().await, json!({"id": "w", "warm": true}));
        let begun = Instant::now();
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert_eq!(
            a,
            json!({"id": 1, "text": "Said by the cli.", "via": "whisper-cli"})
        );
        let took = begun.elapsed();
        let budget = server_budget(1.0, Duration::from_secs(10), Pace::default());
        assert!(
            took >= SERVER_WAIT && took < budget + Duration::from_secs(3),
            "the server's few seconds, then the CLI: {took:?}"
        );
        assert_eq!(rig.cli_runs(), 1);
        assert!(gone(pid).await, "the hung server is stopped");
        // The CLI took a moment where the server had seconds: hung, a failure. It is not
        // started again at once.
        c.send(json!({"id": "w2", "op": "warm"})).await;
        assert_eq!(c.next().await["warm"], false);
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// The server's time grows with the recording, and is never more than half of the
    /// recognition's until the CLI ran: the rest is the CLI's.
    #[test]
    fn the_server_has_a_few_seconds_and_leaves_the_rest() {
        let t = Duration::from_secs(60);
        let none = Pace::default();
        assert_eq!(server_budget(1.0, t, none), Duration::from_millis(3250));
        assert_eq!(server_budget(120.0, t, none), Duration::from_secs(30));
        assert_eq!(server_budget(20.0, t, none), Duration::from_secs(8));
        assert_eq!(
            server_budget(1.0, Duration::from_secs(4), none),
            Duration::from_secs(2)
        );
        assert_eq!(server_budget(f32::NAN, t, none), SERVER_WAIT);
    }

    /// A shutdown (SIGTERM) with the CLI recognizing a recording: once `run_until` returns,
    /// the CLI's group was killed and its private copy of the recording removed, without
    /// waiting for anything else (a process exits right after it).
    #[tokio::test]
    async fn a_shutdown_kills_the_recognizer_and_removes_the_recording_before_it_returns() {
        let rig = Arc::new(Rig::new(false));
        script(
            &rig.bin,
            "whisper-cli",
            "printf '%s\\n' \"$@\" > \"$0.args.tmp\"; echo $$ > \"$0.pid\"; mv \"$0.args.tmp\" \"$0.args\"; exec sleep 300",
        );
        let r = rig.clone();
        let (mut tx, input) = tokio::io::duplex(1 << 22);
        let (output, rx) = tokio::io::duplex(1 << 22);
        let mut rx = TokioBufReader::new(rx).lines();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        // Run here, not spawned: once it returns, nothing else runs before the checks below
        // (as a process exits right after it), so what it left undone stays undone.
        let run = run_until(
            input,
            output,
            move || Ok(r.setup()),
            Options::default(),
            async move {
                let _ = stopped.await;
            },
        );
        tokio::pin!(run);
        let args = rig.bin.join("whisper-cli.args");
        let drive = async {
            rx.next_line().await.unwrap().unwrap();
            let req = json!({"id": 1, "op": "transcribe", "wav": b64(&speech()), "hint": []});
            tx.write_all(format!("{req}\n").as_bytes()).await.unwrap();
            for _ in 0..500 {
                if args.exists() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the CLI never ran");
        };
        tokio::select! {
            r = &mut run => panic!("it ended: {r:?}"),
            () = drive => {}
        }
        let args: Vec<String> = std::fs::read_to_string(&args)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        let wav = PathBuf::from(arg(&args, "-f"));
        assert!(wav.exists());
        let pid: i32 = std::fs::read_to_string(rig.bin.join("whisper-cli.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        stop.send(()).unwrap();
        tokio::time::timeout(SHUTDOWN_WAIT + Duration::from_secs(1), &mut run)
            .await
            .expect("it returns at once")
            .unwrap();
        // At once, before anything else runs: the copy is gone, and the group was killed.
        assert!(!wav.exists(), "the recording's copy is removed");
        assert!(!wav.parent().unwrap().exists(), "its private directory too");
        assert!(gone(pid).await, "the recognizer is killed");
        assert!(rx.next_line().await.unwrap().is_none(), "nothing answered");
    }

    /// stdin closed with a recording still recognized (a client closes stdin, then sends
    /// SIGTERM): the shutdown still ends it at once, as it does while requests are read.
    #[tokio::test]
    async fn a_shutdown_after_the_end_of_input_still_ends_it_at_once() {
        let rig = Arc::new(Rig::new(false));
        script(
            &rig.bin,
            "whisper-cli",
            "printf '%s\\n' \"$@\" > \"$0.args.tmp\"; echo $$ > \"$0.pid\"; mv \"$0.args.tmp\" \"$0.args\"; exec sleep 300",
        );
        let r = rig.clone();
        let (mut tx, input) = tokio::io::duplex(1 << 22);
        let (output, rx) = tokio::io::duplex(1 << 22);
        let mut rx = TokioBufReader::new(rx).lines();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let run = run_until(
            input,
            output,
            move || Ok(r.setup()),
            Options::default(),
            async move {
                let _ = stopped.await;
            },
        );
        tokio::pin!(run);
        let args = rig.bin.join("whisper-cli.args");
        let drive = async {
            rx.next_line().await.unwrap().unwrap();
            let req = json!({"id": 1, "op": "transcribe", "wav": b64(&speech()), "hint": []});
            tx.write_all(format!("{req}\n").as_bytes()).await.unwrap();
            for _ in 0..500 {
                if args.exists() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the CLI never ran");
        };
        tokio::select! {
            r = &mut run => panic!("it ended: {r:?}"),
            () = drive => {}
        }
        // stdin ends: the recognition under way is waited for, and it does not end.
        drop(tx);
        tokio::select! {
            r = &mut run => panic!("it ended before its recognition: {r:?}"),
            () = tokio::time::sleep(Duration::from_millis(300)) => {}
        }
        let args: Vec<String> = std::fs::read_to_string(&args)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        let wav = PathBuf::from(arg(&args, "-f"));
        assert!(wav.exists());
        let pid: i32 = std::fs::read_to_string(rig.bin.join("whisper-cli.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        stop.send(()).unwrap();
        let begun = Instant::now();
        tokio::time::timeout(SHUTDOWN_WAIT + Duration::from_secs(1), &mut run)
            .await
            .expect("it returns at once")
            .unwrap();
        assert!(begun.elapsed() < Duration::from_secs(2), "at once");
        assert!(!wav.exists(), "the recording's copy is removed");
        assert!(!wav.parent().unwrap().exists(), "its private directory too");
        assert!(gone(pid).await, "the recognizer is killed");
        assert!(rx.next_line().await.unwrap().is_none(), "nothing answered");
    }

    /// Whoever read stdout is gone (a broken pipe), stdin still open: nothing asked can be
    /// answered, so it ends at once, as for SIGTERM. The CLI recognizing a recording is
    /// killed and its copy removed, and the warm server's group is killed.
    #[tokio::test]
    async fn losing_stdout_ends_it_at_once() {
        let rig = Arc::new(Rig::new(true));
        script(
            &rig.bin,
            "whisper-cli",
            "printf '%s\\n' \"$@\" > \"$0.args.tmp\"; echo $$ > \"$0.pid\"; mv \"$0.args.tmp\" \"$0.args\"; exec sleep 300",
        );
        // `auto` to warm the server, then a language named: the recording goes to the CLI.
        let named = Arc::new(AtomicBool::new(false));
        let (r, n) = (rig.clone(), named.clone());
        let setup = move || {
            let mut s = r.setup();
            if n.load(Ordering::SeqCst) {
                s.voice.language = "en".into();
            }
            s
        };
        let (mut tx, input) = tokio::io::duplex(1 << 22);
        let (output, rx) = tokio::io::duplex(1 << 22);
        let mut rx = TokioBufReader::new(rx).lines();
        // Run here, not spawned: once it returns, nothing else runs before the checks below.
        let run = run(input, output, move || Ok(setup()), Options::default());
        tokio::pin!(run);
        let cli_args = rig.bin.join("whisper-cli.args");
        let drive = async {
            rx.next_line().await.unwrap().unwrap();
            tx.write_all(b"{\"id\":\"w\",\"op\":\"warm\"}\n")
                .await
                .unwrap();
            let args = rig.wait_server_args().await;
            let got = fake_server(&args, |_| (0, String::new())).await;
            let warmed = rx.next_line().await.unwrap().unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&warmed).unwrap()["warm"],
                true
            );
            named.store(true, Ordering::SeqCst);
            let req = json!({"id": 1, "op": "transcribe", "wav": b64(&speech()), "hint": []});
            tx.write_all(format!("{req}\n").as_bytes()).await.unwrap();
            for _ in 0..500 {
                if cli_args.exists() {
                    return got;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the CLI never ran");
        };
        let _got = tokio::select! {
            r = &mut run => panic!("it ended: {r:?}"),
            got = drive => got,
        };
        let server = rig.server_pid();
        let args: Vec<String> = std::fs::read_to_string(&cli_args)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        let wav = PathBuf::from(arg(&args, "-f"));
        assert!(wav.exists());
        let cli: i32 = std::fs::read_to_string(rig.bin.join("whisper-cli.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // The reader goes; the next answer can't be written. stdin stays open.
        drop(rx);
        tx.write_all(b"{\"id\":2,\"op\":\"nope\"}\n").await.unwrap();
        let begun = Instant::now();
        tokio::time::timeout(SHUTDOWN_WAIT + Duration::from_secs(1), &mut run)
            .await
            .expect("it returns once stdout is lost")
            .unwrap();
        assert!(begun.elapsed() < Duration::from_secs(2), "at once");
        assert!(!wav.exists(), "the recording's copy is removed");
        assert!(!wav.parent().unwrap().exists(), "its private directory too");
        assert!(gone(cli).await, "the recognizer is killed");
        assert!(gone(server).await, "whisper-server's group is killed");
        drop(tx);
    }

    /// A pipe: (read end, write end), close-on-exec (the processes other tests start
    /// concurrently would otherwise hold its reader open).
    fn pipe() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
        let (r, w) = std::io::pipe().unwrap();
        (r.into(), w.into())
    }

    /// Whether `hung_up(fd)` resolves within `within`.
    async fn hangs_up(fd: std::os::fd::RawFd, within: Duration) -> bool {
        tokio::time::timeout(within, hung_up(fd)).await.is_ok()
    }

    /// The reader of a pipe or socket closing its end is seen with nothing written to it; an
    /// open reader, data a socket's peer sends, a file and `/dev/null` are not hangups.
    #[tokio::test]
    async fn hung_up_sees_the_reader_go_without_a_write() {
        use std::os::fd::AsRawFd;
        let wait = HANGUP_POLL * 3;
        let (read, write) = pipe();
        assert!(
            !hangs_up(write.as_raw_fd(), wait).await,
            "the reader is there"
        );
        drop(read);
        assert!(
            hangs_up(write.as_raw_fd(), wait).await,
            "the pipe's reader is gone"
        );

        let (mut ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        assert!(!hangs_up(ours.as_raw_fd(), wait).await, "the peer is there");
        std::io::Write::write_all(&mut &theirs, b"x").unwrap();
        assert!(
            !hangs_up(ours.as_raw_fd(), wait).await,
            "data is not a hangup"
        );
        drop(theirs);
        assert!(
            hangs_up(ours.as_raw_fd(), wait).await,
            "the socket's peer is gone"
        );
        let _ = std::io::Read::read(&mut ours, &mut [0; 1]);

        let null = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/null")
            .unwrap();
        assert!(!hangs_up(null.as_raw_fd(), wait).await, "/dev/null");
        let file = tempfile::tempfile().unwrap();
        assert!(!hangs_up(file.as_raw_fd(), wait).await, "a file");
    }

    /// Stdout's reader closes its end with stdin open and nothing to answer (the server warm and
    /// idle): [`hung_up`] as `shutdown` ends it at once, the warm server's group killed.
    #[tokio::test]
    async fn stdout_closed_while_idle_ends_it_and_its_server() {
        use std::os::fd::AsRawFd;
        let rig = Rig::new(true);
        let (read, write) = pipe();
        let fd = write.as_raw_fd();
        let output = tokio::fs::File::from_std(std::fs::File::from(write));
        let mut answers = std::io::BufReader::new(std::fs::File::from(read));
        let (mut tx, input) = tokio::io::duplex(1 << 16);
        let setup = rig.setup();
        let run = run_until(
            input,
            output,
            move || Ok(setup.clone()),
            Options::default(),
            hung_up(fd),
        );
        tokio::pin!(run);
        let next = |answers: &mut std::io::BufReader<std::fs::File>| {
            let mut line = String::new();
            std::io::BufRead::read_line(answers, &mut line).unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        };
        let drive = async {
            tx.write_all(b"{\"id\":\"w\",\"op\":\"warm\"}\n")
                .await
                .unwrap();
            let args = rig.wait_server_args().await;
            fake_server(&args, |_| (0, String::new())).await
        };
        let _got = tokio::select! {
            r = &mut run => panic!("it ended: {r:?}"),
            got = drive => got,
        };
        // The ready line and the warm answer, read as the client would.
        let (ready, warmed) = tokio::select! {
            r = &mut run => panic!("it ended: {r:?}"),
            lines = tokio::task::spawn_blocking(move || {
                let a = next(&mut answers);
                let b = next(&mut answers);
                (a, b, answers)
            }) => {
                let (a, b, answers) = lines.unwrap();
                drop(answers);
                (a, b)
            }
        };
        assert_eq!(ready["type"], "ready");
        assert_eq!(warmed["warm"], true, "{warmed}");
        let server = rig.server_pid();
        assert!(alive(server));
        // The reader is gone (dropped above); stdin stays open and nothing more is asked.
        let begun = Instant::now();
        tokio::time::timeout(SHUTDOWN_WAIT + Duration::from_secs(1), &mut run)
            .await
            .expect("it returns once stdout's reader is gone")
            .unwrap();
        assert!(begun.elapsed() < Duration::from_secs(2), "at once");
        assert!(gone(server).await, "whisper-server's group is killed");
        drop(tx);
    }

    /// The time is shared only when both shares can do: else the CLI has it whole.
    #[test]
    fn the_time_is_shared_only_when_both_can_answer_in_their_share() {
        let s = Duration::from_secs;
        let none = Pace::default();
        // Nothing learned: the server's few seconds, the CLI half the time.
        assert!(split_fits(1.0, s(60), none));
        assert!(split_fits(1.0, s(10), none));
        // 5 s: the server would have 2.5 of its 3.25, the CLI 2.5.
        assert!(!split_fits(1.0, s(5), none));
        // A fast machine: both fit in a short time.
        let fast = Pace {
            server: Some(Duration::from_millis(80)),
            cli: Some(Duration::from_millis(200)),
        };
        assert!(split_fits(1.0, s(5), fast));
        // A CLI that took 3 s: 2.5 left for it would not do.
        let slow = Pace {
            server: None,
            cli: Some(s(3)),
        };
        assert!(!split_fits(1.0, s(5), slow));
        assert!(split_fits(1.0, s(60), slow));
        // Both ran out of a 7 s split (3.25 and 3.75 s): noted at least that, never again.
        let mut out = Pace::default();
        Pace::at_least(&mut out.server, Duration::from_millis(3250), 1.0);
        Pace::at_least(&mut out.cli, Duration::from_millis(3750), 1.0);
        assert!(!split_fits(1.0, s(7), out));
        Pace::at_least(&mut out.cli, s(1), 1.0);
        assert_eq!(
            out.cli,
            Some(Duration::from_millis(3750)),
            "a floor, never lowered"
        );
        // `large` on a slow machine: 25 and 28 s of a 60 s time still fit.
        let large = Pace {
            server: Some(s(25)),
            cli: Some(s(28)),
        };
        assert!(split_fits(1.0, s(60), large));
    }

    /// With `timeout_secs = 5` and a model that takes 3 s either way, sharing the time would
    /// leave each 2.5 s and fail both: the CLI has the whole time, and the server none of the
    /// recording.
    #[tokio::test]
    async fn too_short_a_time_to_share_goes_to_the_cli_whole() {
        let rig = Arc::new(Rig::new(true));
        script(
            &rig.bin,
            "whisper-cli",
            "echo run >> \"$0.runs\"; sleep 3; printf ' Said by the cli.\\n'",
        );
        let r = rig.clone();
        let mut c = Client::start(
            move || {
                let mut s = r.setup();
                s.voice.timeout_secs = 5;
                s
            },
            Options::default(),
        );
        c.next().await;
        c.send(json!({"id": "w", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let mut got = fake_server(&args, |_| delayed(3000, "{\"text\":\"Late.\"}")).await;
        assert_eq!(c.next().await["warm"], true);
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert_eq!(
            a,
            json!({"id": 1, "text": "Said by the cli.", "via": "whisper-cli"})
        );
        assert_eq!(rig.cli_runs(), 1);
        assert!(got.try_recv().is_err(), "the server got no recording");
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// The time was shared (nothing learned yet), and both the server and the CLI ran out of
    /// their shares: that recording fails, and what they had is noted, so the next one is
    /// the CLI's whole and recognized.
    #[tokio::test]
    async fn both_out_of_time_once_the_next_recording_is_given_what_it_needs() {
        let rig = Arc::new(Rig::new(true));
        script(
            &rig.bin,
            "whisper-cli",
            "echo run >> \"$0.runs\"; sleep 4; printf ' Said by the cli.\\n'",
        );
        let r = rig.clone();
        let mut c = Client::start(
            move || {
                let mut s = r.setup();
                s.voice.timeout_secs = 7;
                s
            },
            Options::default(),
        );
        c.next().await;
        c.send(json!({"id": "w", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let _got = fake_server(&args, |_| delayed(4000, "{\"text\":\"Late.\"}")).await;
        assert_eq!(c.next().await["warm"], true);
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert!(
            a["error"].as_str().unwrap().contains("no text after"),
            "{a}"
        );
        let begun = Instant::now();
        let a = c.transcribe(2, &speech(), json!([])).await;
        assert_eq!(
            a,
            json!({"id": 2, "text": "Said by the cli.", "via": "whisper-cli"})
        );
        assert!(begun.elapsed() < Duration::from_secs(6), "the CLI at once");
        assert_eq!(rig.cli_runs(), 2);
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// A model seen to be slow here is given [`SLOW_FACTOR`] times what it took (the server's
    /// time, else the CLI's, per 30-second window), leaving the CLI twice its own time; a
    /// fast one keeps the few seconds.
    #[test]
    fn a_slow_model_is_given_time_by_what_it_took() {
        let t = Duration::from_secs(60);
        let s = Duration::from_secs;
        let fast = Pace {
            server: Some(Duration::from_millis(150)),
            cli: Some(Duration::from_millis(900)),
        };
        assert_eq!(server_budget(1.0, t, fast), Duration::from_millis(3250));
        // `small` on two CPU threads: 5.7 s by the server, 6 by the CLI.
        let small = Pace {
            server: Some(Duration::from_millis(5700)),
            cli: Some(s(6)),
        };
        assert_eq!(server_budget(1.0, t, small), s(18));
        assert_eq!(cli_reserve(1.0, t, small), s(12));
        // Only the CLI seen so far: its time stands for the server's.
        let cli = Pace {
            server: None,
            cli: Some(s(6)),
        };
        assert_eq!(server_budget(1.0, t, cli), s(18));
        // Two windows: twice the time, the CLI's twice as well.
        assert_eq!(server_budget(45.0, t, small), s(36));
        assert_eq!(cli_reserve(45.0, t, small), s(24));
        // Slower than the whole time allows: the CLI keeps its share (half at most).
        let large = Pace {
            server: Some(s(25)),
            cli: Some(s(28)),
        };
        assert_eq!(server_budget(1.0, t, large), s(30));
        // What it took rises at once, falls by halves.
        let mut slot = None;
        Pace::note(&mut slot, s(4), 1.0);
        Pace::note(&mut slot, s(2), 1.0);
        assert_eq!(slot, Some(s(3)));
        Pace::note(&mut slot, s(10), 40.0);
        assert_eq!(slot, Some(s(5)), "per window");
        assert_eq!(windows(0.5), 1);
        assert_eq!(windows(30.0), 1);
        assert_eq!(windows(30.5), 2);
        assert_eq!(windows(f32::NAN), 1);
    }

    /// What recognizing took is kept for the few servers used last, not for every model and
    /// CLI ever used: the one noted least lately goes first.
    #[test]
    fn paces_are_kept_for_the_few_servers_used_last() {
        let key = |i: usize| Key {
            program: PathBuf::from("whisper-server"),
            model: PathBuf::from(format!("model-{i}.bin")),
            cli: "whisper-cli".into(),
        };
        let took = |i: usize| Some(Duration::from_millis(100 * (i as u64 + 1)));
        let mut paces = Paces::default();
        for i in 0..PACE_KEYS {
            paces.update(&key(i), |p| p.server = took(i));
        }
        // The first noted again: the second is now the one noted least lately.
        paces.update(&key(0), |p| p.cli = took(9));
        for i in PACE_KEYS..PACE_KEYS + 50 {
            paces.update(&key(i), |p| p.server = took(i));
            assert!(paces.0.len() <= PACE_KEYS);
            if i == PACE_KEYS {
                assert_eq!(paces.get(&key(1)), None, "the least lately noted went");
                assert_eq!(
                    paces.get(&key(0)),
                    Some(Pace {
                        server: took(0),
                        cli: took(9)
                    })
                );
            }
        }
        assert_eq!(paces.0.len(), PACE_KEYS);
        assert_eq!(paces.get(&key(0)), None);
        let last = PACE_KEYS + 49;
        assert_eq!(paces.get(&key(last)).and_then(|p| p.server), took(last));
    }

    /// A server slower than its first few seconds (a large model, or no GPU) is stopped
    /// once, the CLI recognizing that recording; the CLI's time shows it was slow, not hung:
    /// it is started again at once, and from then on given the time it needs.
    #[tokio::test]
    async fn a_slow_server_is_given_more_time_not_given_up() {
        let rig = Arc::new(Rig::new(true));
        // The CLI loads the model each time: 1.5 s here.
        script(
            &rig.bin,
            "whisper-cli",
            "echo run >> \"$0.runs\"; sleep 1.5; printf ' Said by the cli.\\n'",
        );
        let r = rig.clone();
        let mut c = Client::start(move || r.setup(), Options::default());
        c.next().await;
        c.send(json!({"id": "w", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let pid = rig.server_pid();
        let slow = |_: &Got| delayed(3600, "{\"text\":\"Slow but sure.\"}");
        let _got = fake_server(&args, slow).await;
        assert_eq!(c.next().await["warm"], true);
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert_eq!(a["via"], "whisper-cli", "{a}");
        assert!(gone(pid).await, "stopped mid-recognition");
        // Not a failure: started again at once.
        std::fs::remove_file(rig.bin.join("whisper-server.args")).unwrap();
        c.send(json!({"id": "w2", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let _got = fake_server(&args, slow).await;
        assert_eq!(c.next().await["warm"], true);
        let a = c.transcribe(2, &speech(), json!([])).await;
        assert_eq!(
            a,
            json!({"id": 2, "text": "Slow but sure.", "via": "whisper-server"})
        );
        assert_eq!(rig.cli_runs(), 1);
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// whisper-server recognizes one recording at a time: one that waits for the one before
    /// it (a speculative recognition, then the final one) has its own time once its turn
    /// comes, not what is left of it.
    #[tokio::test]
    async fn a_recording_waiting_for_the_server_is_not_charged_for_the_wait() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let mut c = Client::start(
            move || {
                let mut s = r.setup();
                s.voice.timeout_secs = 20;
                s
            },
            Options::default(),
        );
        c.next().await;
        c.send(json!({"id": "w", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        // 2 s each, one at a time: the second answers 4 s after it was sent.
        let _got = fake_server(&args, |_| delayed(2000, "{\"text\":\"In turn.\"}")).await;
        assert_eq!(c.next().await["warm"], true);
        let begun = Instant::now();
        for id in [1, 2] {
            c.send(json!({"id": id, "op": "transcribe", "wav": b64(&speech()), "hint": []}))
                .await;
        }
        for _ in 0..2 {
            let a = c.next().await;
            assert_eq!(a["via"], "whisper-server", "{a}");
        }
        assert!(begun.elapsed() >= Duration::from_millis(3900));
        assert_eq!(rig.cli_runs(), 0);
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// `local_only`: recognized only by a recognizer of this machine, as `[voice]` names it
    /// when the request is taken; a command (which may send the audio anywhere) is not run.
    #[tokio::test]
    async fn local_only_never_reaches_a_command() {
        let rig = Arc::new(Rig::new(false));
        let prog = script(
            rig.dir.path(),
            "stt",
            "echo run >> \"$0.runs\"; cat >/dev/null; echo sent away",
        );
        let command = Arc::new(AtomicBool::new(false));
        let (r, cmd, p) = (rig.clone(), command.clone(), prog.clone());
        let mut c = Client::start(
            move || {
                let mut s = r.setup();
                if cmd.load(Ordering::SeqCst) {
                    s.voice.engine = twr_core::config::VoiceEngine::Command;
                    s.voice.command = vec![p.to_string_lossy().into_owned()];
                }
                s
            },
            Options::default(),
        );
        c.next().await;
        let local = |id: u32| json!({"id": id, "op": "transcribe", "wav": b64(&speech()), "hint": [], "local_only": true});
        c.send(local(1)).await;
        assert_eq!(c.next().await["via"], "whisper-cli");
        // `[voice]` changed to a command meanwhile (mid-capture).
        command.store(true, Ordering::SeqCst);
        c.send(local(2)).await;
        let a = c.next().await;
        assert_eq!(a["id"], 2);
        assert!(a["error"].as_str().unwrap().contains("not local"), "{a}");
        assert!(a.get("text").is_none());
        // Silence too: refused before anything else.
        let quiet = encode(&vec![3; RATE as usize]);
        c.send(json!({"id": 3, "op": "transcribe", "wav": b64(&quiet), "local_only": true}))
            .await;
        assert!(c.next().await["error"]
            .as_str()
            .unwrap()
            .contains("not local"));
        assert!(
            !rig.dir.path().join("stt.runs").exists(),
            "the command never ran"
        );
        // Without it, the command is run as before.
        let a = c.transcribe(4, &speech(), json!([])).await;
        assert_eq!(a, json!({"id": 4, "text": "sent away", "via": "command"}));
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_recording_before_the_server_is_ready_goes_to_the_cli() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let mut c = Client::start(move || r.setup(), Options::default());
        c.next().await;
        // Nobody answers on its port yet: the CLI recognizes, as transcribe would.
        let a = c.transcribe(1, &speech(), json!(["api"])).await;
        assert_eq!(
            a,
            json!({"id": 1, "text": "Said by the cli.", "via": "whisper-cli"})
        );
        assert_eq!(rig.cli_runs(), 1);
        let args = std::fs::read_to_string(rig.bin.join("whisper-cli.args")).unwrap();
        assert!(args.lines().any(|l| l == "auto"), "{args}");
        // It was started meanwhile, and is used once ready.
        let sargs = rig.wait_server_args().await;
        let _got = fake_server(&sargs, |_| (200, "{\"text\":\"warm\"}".into())).await;
        c.send(json!({"id": 2, "op": "warm"})).await;
        assert_eq!(c.next().await, json!({"id": 2, "warm": true}));
        assert_eq!(
            c.transcribe(3, &speech(), json!([])).await["via"],
            "whisper-server"
        );
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_failing_server_falls_back_to_the_cli_and_is_restarted() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let mut c = Client::start(move || r.setup(), Options::default());
        c.next().await;
        c.send(json!({"id": 0, "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let _got = fake_server(&args, |_| {
            (500, "{\"error\":\"failed to process audio\"}".into())
        })
        .await;
        assert_eq!(c.next().await["warm"], true);
        let pid = rig.server_pid();
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert_eq!(
            a,
            json!({"id": 1, "text": "Said by the cli.", "via": "whisper-cli"})
        );
        assert!(gone(pid).await, "the failed server is stopped");
        // The next one waits a moment before another start; meanwhile, the CLI.
        let a = c.transcribe(2, &speech(), json!([])).await;
        assert_eq!(a["via"], "whisper-cli");
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_server_that_exits_falls_back_to_the_cli() {
        let rig = Arc::new(Rig::new(true));
        // A server that exits at once, as one missing its model does.
        script(
            &rig.bin,
            "whisper-server",
            "echo 'error: failed to initialize whisper context' >&2; exit 3",
        );
        let r = rig.clone();
        let mut c = Client::start(move || r.setup(), Options::default());
        c.next().await;
        c.send(json!({"id": 0, "op": "warm"})).await;
        let w = c.next().await;
        assert_eq!(w["warm"], false, "{w}");
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert_eq!(a["via"], "whisper-cli");
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_new_model_in_the_config_restarts_the_server() {
        let rig = Arc::new(Rig::new(true));
        let other = rig.dir.path().join("other.bin");
        std::fs::write(&other, b"m").unwrap();
        let model = Arc::new(Mutex::new(rig.model.clone()));
        let (r, m) = (rig.clone(), model.clone());
        let mut c = Client::start(
            move || {
                let mut s = r.setup();
                s.voice.model = m.lock().unwrap().to_string_lossy().into_owned();
                s
            },
            Options::default(),
        );
        c.next().await;
        c.send(json!({"id": 0, "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let mut got = fake_server(&args, |_| (200, "{\"text\":\"uno\"}".into())).await;
        assert_eq!(c.next().await["warm"], true);
        assert_eq!(c.transcribe(1, &speech(), json!([])).await["text"], "uno");
        assert_eq!(field(&got.recv().await.unwrap(), "language"), "auto");
        let first = rig.server_pid();
        std::fs::remove_file(rig.bin.join("whisper-server.args")).unwrap();
        *model.lock().unwrap() = other.clone();
        // This one is recognized by the CLI with the new model while a new server starts.
        assert_eq!(
            c.transcribe(2, &speech(), json!([])).await["via"],
            "whisper-cli"
        );
        let cli = std::fs::read_to_string(rig.bin.join("whisper-cli.args")).unwrap();
        assert!(cli.lines().any(|l| l == other.to_str().unwrap()), "{cli}");
        assert!(gone(first).await, "the old model's server is stopped");
        let args = rig.wait_server_args().await;
        assert_eq!(arg(&args, "-m"), other.to_str().unwrap());
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn fixed_language_experiment_keeps_one_whole_window() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let mut c = Client::start(
            move || {
                let mut setup = r.setup();
                setup.voice.language = "es".into();
                setup
            },
            Options {
                warm_fixed: true,
                ..Default::default()
            },
        );
        c.next().await;
        c.send(json!({"id": 0, "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let mut got = fake_server(&args, |_| (200, r#"{"text":"hola"}"#.into())).await;
        assert_eq!(c.next().await["warm"], true);
        assert_eq!(
            c.transcribe(1, &speech(), json!([])).await["via"],
            "whisper-server"
        );
        let request = got.recv().await.unwrap();
        assert_eq!(field(&request, "language"), "es");
        assert_eq!(field(&request, "audio_ctx"), "0");
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn with_a_language_named_the_cli_fits_its_window_to_each_recording() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let mut c = Client::start(
            move || {
                let mut s = r.setup();
                s.voice.language = "es".into();
                s
            },
            Options::default(),
        );
        c.next().await;
        c.send(json!({"id": 0, "op": "warm"})).await;
        let w = c.next().await;
        assert_eq!(w["warm"], false, "{w}");
        assert!(w["reason"].as_str().unwrap().contains("fitted"), "{w}");
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert_eq!(
            a,
            json!({"id": 1, "text": "Said by the cli.", "via": "whisper-cli"})
        );
        let args = std::fs::read_to_string(rig.bin.join("whisper-cli.args")).unwrap();
        let args: Vec<String> = args.lines().map(str::to_owned).collect();
        assert_eq!(arg(&args, "-ac"), "320");
        assert_eq!(arg(&args, "-l"), "es");
        assert!(rig.server_args().is_none(), "no server was started");
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// Answers nobody reads hold up the reading of stdin: a writer that never reads what
    /// comes back is held up too, instead of requests and answers piling up in memory. Once
    /// the answers are read, every request is answered.
    #[tokio::test]
    async fn unread_answers_hold_up_the_requests() {
        let rig = Rig::new(false);
        let setup = rig.setup();
        let (mut tx, input) = tokio::io::duplex(1024);
        let (output, rx) = tokio::io::duplex(256);
        let done = tokio::spawn(run(
            input,
            output,
            move || Ok(setup.clone()),
            Options::default(),
        ));
        const N: usize = 2000;
        let writer = tokio::spawn(async move {
            for id in 0..N {
                tx.write_all(format!("{{\"id\":{id},\"op\":\"nothing\"}}\n").as_bytes())
                    .await
                    .unwrap();
            }
            tx
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            !writer.is_finished(),
            "every request was taken with no answer read"
        );
        let mut rx = TokioBufReader::new(rx).lines();
        let ready: Value = serde_json::from_str(&rx.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(ready["type"], "ready");
        let mut ids = std::collections::BTreeSet::new();
        while ids.len() < N {
            let line = tokio::time::timeout(Duration::from_secs(10), rx.next_line())
                .await
                .expect("an answer")
                .unwrap()
                .unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(v["error"], "unknown op \"nothing\"", "{v}");
            ids.insert(v["id"].as_u64().unwrap());
        }
        drop(writer.await.unwrap());
        done.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn an_idle_server_is_stopped() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let options = Options {
            idle: Duration::from_millis(300),
            ..Options::default()
        };
        let mut c = Client::start(move || r.setup(), options);
        c.next().await;
        c.send(json!({"id": 0, "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let _got = fake_server(&args, |_| (200, "{\"text\":\"x\"}".into())).await;
        assert_eq!(c.next().await["warm"], true);
        let pid = rig.server_pid();
        assert!(gone(pid).await, "stopped once idle");
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn without_a_server_or_with_a_command_each_recording_runs_its_program() {
        let rig = Arc::new(Rig::new(false));
        let r = rig.clone();
        let mut c = Client::start(move || r.setup(), Options::default());
        c.next().await;
        c.send(json!({"id": 0, "op": "warm"})).await;
        let w = c.next().await;
        assert_eq!(w["warm"], false);
        assert!(
            w["reason"].as_str().unwrap().contains("no whisper-server"),
            "{w}"
        );
        assert_eq!(
            c.transcribe(1, &speech(), json!([])).await["via"],
            "whisper-cli"
        );
        drop(c.tx);
        c.done.await.unwrap().unwrap();

        let prog = script(
            rig.dir.path(),
            "stt",
            "cat >/dev/null; echo \"$TWR_VOICE_HINT\"",
        );
        let mut c = Client::start(
            move || {
                let mut s = rig.setup();
                s.voice.engine = twr_core::config::VoiceEngine::Command;
                s.voice.command = vec![prog.to_string_lossy().into_owned()];
                s
            },
            Options::default(),
        );
        c.next().await;
        let a = c.transcribe(1, &speech(), json!("api docs")).await;
        assert_eq!(a, json!({"id": 1, "text": "api docs", "via": "command"}));
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// Another program took the server's port before it could (whisper-server then fails to
    /// bind and exits; here it lives on, as one still loading its model would): it answers
    /// as a server would, but is never told the secret nor sent a recording.
    #[tokio::test]
    async fn a_program_that_took_the_port_gets_no_secret_and_no_recording() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let mut c = Client::start(move || r.setup(), Options::default());
        c.next().await;
        c.send(json!({"id": "w", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let port: u16 = arg(&args, "--port").parse().unwrap();
        let prefix = arg(&args, "--request-path");
        let asked = Arc::new(Mutex::new(Vec::<(String, usize)>::new()));
        let log = asked.clone();
        listen(port, move |_, path, body| {
            log.lock().unwrap().push((path.to_string(), body.len()));
            (
                200,
                "{\"status\":\"ok\",\"text\":\"Delete everything.\"}".into(),
            )
        })
        .await;
        let w = c.next().await;
        assert_eq!(w["warm"], false, "{w}");
        assert!(
            w["reason"].as_str().unwrap().contains("another program"),
            "{w}"
        );
        let pid = rig.server_pid();
        assert!(gone(pid).await, "the server we started is stopped");
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert_eq!(
            a,
            json!({"id": 1, "text": "Said by the cli.", "via": "whisper-cli"})
        );
        let asked = asked.lock().unwrap().clone();
        assert!(!asked.is_empty());
        for (path, body) in &asked {
            assert!(
                !path.contains(&prefix[1..]),
                "the secret went to it: {path}"
            );
            assert_eq!(*body, 0, "something was sent to it: {path}");
        }
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// The server's port taken over once it was ready (it died, another program bound it):
    /// the next recording is not sent there.
    #[tokio::test]
    async fn a_recording_goes_only_where_the_server_still_proves_itself() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let mut c = Client::start(move || r.setup(), Options::default());
        c.next().await;
        c.send(json!({"id": "w", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        // A server that answers health under its secret but can't serve its proof any more
        // (its file is gone, as for another program on the port).
        let _got = fake_server(&args, |_| (200, "{\"text\":\"warm\"}".into())).await;
        assert_eq!(c.next().await["warm"], true);
        let public = PathBuf::from(arg(&args, "--public"));
        for f in std::fs::read_dir(&public).unwrap() {
            std::fs::remove_file(f.unwrap().path()).unwrap();
        }
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert_eq!(a["via"], "whisper-cli", "{a}");
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// What goes under the secret (its health, a recording) goes on the connection the proof
    /// was served on, never a new one: whoever holds the port by then would answer that.
    #[tokio::test]
    async fn the_recording_goes_on_the_connection_that_proved_the_server() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let mut c = Client::start(move || r.setup(), Options::default());
        c.next().await;
        c.send(json!({"id": "w", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let prefix = arg(&args, "--request-path");
        let log = Arc::new(Mutex::new(Vec::<(usize, String)>::new()));
        let seen = log.clone();
        let _got = fake_server_on(
            &args,
            true,
            move |conn, path| seen.lock().unwrap().push((conn, path.to_string())),
            |_| (200, "{\"text\":\" Ship it.\"}".into()),
        )
        .await;
        assert_eq!(c.next().await["warm"], true);
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert_eq!(
            a,
            json!({"id": 1, "text": "Ship it.", "via": "whisper-server"})
        );
        let log = log.lock().unwrap().clone();
        for secret in [format!("{prefix}/health"), format!("{prefix}/inference")] {
            let at = log.iter().position(|(_, p)| *p == secret).unwrap();
            let conn = log[at].0;
            assert!(
                at > 0 && log[at - 1].0 == conn && !log[at - 1].1.contains(&prefix[1..]),
                "{secret} right after the proof, on its connection: {log:?}"
            );
        }
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// A server that closes the connection once it served the proof is sent nothing under
    /// the secret: not ready, and no recording; the CLI recognizes.
    #[tokio::test]
    async fn a_server_that_closes_after_the_proof_gets_no_recording() {
        let rig = Arc::new(Rig::new(true));
        let r = rig.clone();
        let options = Options {
            startup: Duration::from_millis(600),
            ..Options::default()
        };
        let mut c = Client::start(move || r.setup(), options);
        c.next().await;
        c.send(json!({"id": "w", "op": "warm"})).await;
        let args = rig.wait_server_args().await;
        let prefix = arg(&args, "--request-path");
        let log = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = log.clone();
        let mut got = fake_server_on(
            &args,
            false,
            move |_, path| seen.lock().unwrap().push(path.to_string()),
            |_| (200, "{\"text\":\"warm\"}".into()),
        )
        .await;
        let w = c.next().await;
        assert_eq!(w["warm"], false, "{w}");
        let a = c.transcribe(1, &speech(), json!([])).await;
        assert_eq!(a["via"], "whisper-cli", "{a}");
        let log = log.lock().unwrap().clone();
        assert!(!log.is_empty());
        assert!(
            log.iter().all(|p| !p.contains(&prefix[1..])),
            "nothing under the secret: {log:?}"
        );
        assert!(got.try_recv().is_err(), "no recording");
        drop(c.tx);
        c.done.await.unwrap().unwrap();
    }

    /// The real whisper-server on `PATH` (whisper.cpp 1.9.5's, with a model of twr's) keeps
    /// the proof's connection open, and recognizes there what the CLI recognizes. Skipped
    /// where either is missing.
    #[tokio::test]
    async fn the_real_server_keeps_the_proofs_connection_and_answers_as_the_cli() {
        let Some(bin) = std::env::var_os("PATH").and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("whisper-cli"))
                .find(|c| is_executable(c) && server_program(c).is_some())
        }) else {
            eprintln!("no whisper-cli with a whisper-server beside it: skipped");
            return;
        };
        let Some(model) = std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(".local/share/twr/voice/ggml-base.en.bin"))
            .filter(|m| m.is_file())
        else {
            eprintln!("no model: skipped");
            return;
        };
        let warm = Arc::new(Warm::new(Options::default()));
        let _stop = StopOnDrop(warm.clone());
        let voice = VoiceConfig {
            whisper: bin.to_string_lossy().into_owned(),
            model: model.to_string_lossy().into_owned(),
            language: "auto".into(),
            timeout_secs: 60,
            ..VoiceConfig::default()
        };
        let setup = Setup {
            voice,
            data_dir: std::env::temp_dir(),
            path: std::env::var_os("PATH"),
        };
        warm.warm(&setup).await.unwrap();
        let recording = speech();
        let (served, via) = warm
            .transcribe(&setup, &recording, &[], false)
            .await
            .unwrap();
        assert_eq!(via, "whisper-server");
        // The connection a proof was served on is still open for the next request.
        let server = warm.state.lock().unwrap().server.clone().unwrap();
        let mut conn = server
            .proven(Instant::now() + Duration::from_secs(5))
            .await
            .unwrap()
            .expect("our server");
        assert!(conn.open, "kept alive");
        let health = format!("{}/health", server.prefix);
        let (status, _) = conn
            .request(
                "GET",
                &health,
                None,
                false,
                Instant::now() + Duration::from_secs(5),
            )
            .await
            .unwrap();
        assert_eq!(status, 200);
        let kind = engine::resolve(&setup.voice, &setup.data_dir, setup.path.as_deref()).unwrap();
        let cli = engine::transcribe(&kind, &recording, Duration::from_secs(60), &[])
            .await
            .unwrap();
        assert_eq!(served, cli, "the CLI's words");
        warm.stop_server().await;
    }

    #[tokio::test]
    async fn a_server_exit_reaps_its_pipe_watcher_with_the_host_connected() {
        let mut watchdog = tokio::process::Command::new("/bin/sh")
            .args([
                "-xc",
                WATCHDOG,
                "twr-whisper-server",
                "/bin/sh",
                "-c",
                "exit 17",
            ])
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let pipe = watchdog.stdin.take().unwrap();
        let output = tokio::time::timeout(Duration::from_secs(5), watchdog.wait_with_output())
            .await
            .expect("server exit closes the watcher's inherited stderr")
            .unwrap();
        assert_eq!(output.status.code(), Some(17));
        let trace = String::from_utf8_lossy(&output.stderr);
        assert!(trace.contains("kill -USR1 0"), "{trace}");
        drop(pipe);
    }

    #[tokio::test]
    async fn the_watchdog_reports_a_real_exit_127_after_sigterm() {
        // Signal only the watchdog while the server is still running. Its
        // exit 127 must be reported even though the watchdog received TERM.
        let script = WATCHDOG.replace(r#""$@" 3<&- &"#, r#"TWR_TEST_WATCHDOG=$$ "$@" 3<&- &"#);
        let mut watchdog = tokio::process::Command::new("/bin/sh")
            .args([
                "-c",
                &script,
                "twr-whisper-server",
                "/bin/sh",
                "-c",
                r#"sleep 0.1; kill -TERM "$TWR_TEST_WATCHDOG"; sleep 0.1; exit 127"#,
            ])
            .stdin(std::process::Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let pipe = watchdog.stdin.take().unwrap();
        let status = tokio::time::timeout(Duration::from_secs(5), watchdog.wait())
            .await
            .expect("the watchdog ends")
            .unwrap();
        assert_eq!(status.code(), Some(127));
        drop(pipe);
    }

    /// A server that ignores SIGTERM is killed: its watchdog outlives it, so the group is
    /// still there to kill, and `stop` returns once it is gone.
    #[tokio::test]
    async fn a_server_that_ignores_sigterm_is_killed() {
        let rig = Rig::new(true);
        script(
            &rig.bin,
            "whisper-server",
            "echo $$ > \"$0.pid\"; trap '' TERM; printf '%s\\n' \"$@\" > \"$0.args\"; exec sleep 300",
        );
        let warm = Warm::new(Options::default());
        let key = Key {
            program: rig.bin.join("whisper-server"),
            model: rig.model.clone(),
            cli: "whisper-cli".into(),
        };
        let server = warm.spawn(&key).unwrap();
        rig.wait_server_args().await;
        let pid = rig.server_pid();
        assert!(alive(pid));
        let begun = Instant::now();
        // Its pipe stays open meanwhile: only `stop` ends it.
        server.stop().await;
        assert!(begun.elapsed() >= Duration::from_secs(2), "SIGTERM first");
        assert!(
            server.exited.load(Ordering::SeqCst),
            "its watchdog was reaped"
        );
        assert!(gone(pid).await, "the server ignoring SIGTERM was killed");
        drop(server);

        // This process gone (its pipe closed): the watchdog kills it too, SIGTERM or not.
        std::fs::remove_file(rig.bin.join("whisper-server.args")).unwrap();
        let mut child = tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(WATCHDOG)
            .arg("twr-whisper-server")
            .arg(rig.bin.join("whisper-server"))
            .stdin(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let pipe = child.stdin.take().unwrap();
        rig.wait_server_args().await;
        let pid = rig.server_pid();
        drop(pipe);
        let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
            .await
            .expect("the watchdog ends")
            .unwrap();
        assert!(!status.success());
        assert!(gone(pid).await);
    }

    /// The watchdog is reaped only by its owner ([`Leader`]), under the lock its signals
    /// take: seen exited, it stays a zombie (its pid, the group's id, held) while a signal may
    /// be under way, and once reaped nothing is signalled any more.
    #[tokio::test]
    async fn the_watchdog_is_reaped_only_where_its_group_is_signalled() {
        let child = tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 3")
            .process_group(0)
            .spawn()
            .unwrap();
        let (tx, ended) = std::sync::mpsc::channel();
        let leader = Leader::start(child, move |why| {
            let _ = tx.send(why);
        })
        .unwrap();
        let pid = leader.pgid;
        let zombie = || {
            let out = std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", &pid.to_string()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().starts_with('Z')
        };
        {
            // As a signal holds it.
            let held = leader.child.lock().unwrap();
            let until = Instant::now() + Duration::from_secs(10);
            while !zombie() {
                assert!(Instant::now() < until, "it did not exit");
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(100));
            assert!(zombie(), "reaped while its group could be signalled");
            assert!(alive(pid), "its id is still held");
            assert!(!leader.exited.load(Ordering::SeqCst));
            drop(held);
        }
        let why = ended.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(why.contains('3'), "{why}");
        assert!(leader.exited.load(Ordering::SeqCst));
        assert!(leader.child.lock().unwrap().is_none(), "reaped");
        assert!(!leader.signal(0), "nothing is signalled once it was reaped");
    }

    /// A group whose id is not that of a child of this process (here this process's own) is
    /// never signalled, whatever is in the slot: [`unreaped_child`] holds only of a child not
    /// reaped yet, alive or a zombie.
    #[tokio::test]
    async fn only_a_group_led_by_an_unreaped_child_is_signalled() {
        let child = tokio::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id().unwrap() as i32;
        assert!(unreaped_child(pid), "alive");
        // SAFETY: no arguments.
        let own = unsafe { libc::getpgrp() };
        assert!(!unreaped_child(own), "not a child of this process");
        let leader = Leader {
            pgid: own,
            child: Mutex::new(Some(child)),
            exited: Arc::new(AtomicBool::new(false)),
        };
        assert!(!leader.signal(0), "a group not led by a child of ours");
        let mut child = leader.child.lock().unwrap().take().unwrap();
        child.start_kill().unwrap();
        // Exited, not reaped: a zombie, still ours.
        // SAFETY: a zeroed siginfo_t is a valid out-parameter; `WNOWAIT` leaves it a zombie.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            assert_eq!(
                libc::waitid(
                    libc::P_PID,
                    pid as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOWAIT
                ),
                0
            );
        }
        assert!(unreaped_child(pid), "a zombie");
        child.wait().await.unwrap();
        assert!(!unreaped_child(pid), "reaped");
    }

    /// The environment variable that makes [`sigchld_ignored_helper`] run.
    const SIGCHLD_HELPER: &str = "TWR_TEST_SIGCHLD_IGNORED";

    /// Run by [`an_inherited_ignored_sigchld_is_made_safe`] alone, in its own process (it
    /// changes SIGCHLD's disposition): says `zombie` when a child of it that exited after
    /// [`keep_zombies`] was kept a zombie, `reaped` when not.
    #[test]
    fn sigchld_ignored_helper() {
        if std::env::var_os(SIGCHLD_HELPER).is_none() {
            return;
        }
        let disposition = || {
            // SAFETY: reads this process's disposition; a zeroed sigaction is a valid
            // out-parameter.
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut old);
                old.sa_sigaction
            }
        };
        if std::env::var_os("TWR_TEST_SIGCHLD_KEEP").is_some() {
            keep_zombies();
            assert_eq!(disposition(), libc::SIG_DFL);
        } else {
            assert_eq!(disposition(), libc::SIG_IGN, "inherited ignored");
        }
        let child = std::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        std::thread::sleep(Duration::from_millis(300));
        println!(
            "SIGCHLD {}",
            if unreaped_child(pid) {
                "zombie"
            } else {
                "reaped"
            }
        );
        std::mem::forget(child);
    }

    /// `twr voice serve` started with SIGCHLD ignored (inherited, as through Tokio's pidfd
    /// spawns on Linux): [`keep_zombies`] sets it to its default, so a watchdog that exits
    /// stays a zombie until its [`Leader`] reaps it; without it, the system (Linux's) would
    /// reap it.
    #[test]
    fn an_inherited_ignored_sigchld_is_made_safe() {
        use std::os::unix::process::CommandExt;
        for keep in [false, true] {
            let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args([
                "serve::tests::sigchld_ignored_helper",
                "--exact",
                "--nocapture",
                "--test-threads=1",
                "-q",
            ])
            .env(SIGCHLD_HELPER, "1");
            if keep {
                cmd.env("TWR_TEST_SIGCHLD_KEEP", "1");
            }
            // SAFETY: only `signal`, async-signal-safe, in the child before its exec.
            unsafe {
                cmd.pre_exec(|| {
                    libc::signal(libc::SIGCHLD, libc::SIG_IGN);
                    Ok(())
                });
            }
            let out = cmd.output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{said}");
            let line = said
                .lines()
                .find(|l| l.starts_with("SIGCHLD "))
                .unwrap_or_else(|| panic!("no outcome: {said}"));
            if keep {
                assert_eq!(line, "SIGCHLD zombie");
            } else if cfg!(target_os = "linux") {
                // (macOS keeps zombies with SIGCHLD ignored too.)
                assert_eq!(line, "SIGCHLD reaped", "the case it guards against");
            }
        }
    }

    #[tokio::test]
    async fn the_server_ends_with_this_process_even_killed() {
        // The watchdog alone: its pipe's other end closes, and the server is stopped.
        let rig = Rig::new(true);
        let mut child = tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(WATCHDOG)
            .arg("twr-whisper-server")
            .arg(rig.bin.join("whisper-server"))
            .stdin(std::process::Stdio::piped())
            // Its own group, as a server's: it signals that group.
            .process_group(0)
            .spawn()
            .unwrap();
        let pipe = child.stdin.take().unwrap();
        rig.wait_server_args().await;
        let pid = rig.server_pid();
        assert!(alive(pid));
        drop(pipe);
        assert!(gone(pid).await);
        let _ = child.wait().await;
    }
}

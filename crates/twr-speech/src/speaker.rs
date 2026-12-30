//! The speaker: a [`Link`] to hubs, a [`Player`] and the device's [`SpeechState`], tied
//! together by [`run`].
//!
//! - **Attach.** Each workspace's attach carries every watermark the state knows (a hub ignores
//!   threads it doesn't have), the device's live switch for that workspace, `read`,
//!   `turn_from` and `catchup_secs`. With no watermark yet for the orchestrator the ack names,
//!   its head is saved as one at once, and an `orchestrator` item saves the new thread's start
//!   (0): a disconnection before the first message loses nothing.
//! - **Items.** A message is read as utterances (`twr_core::speech::utterances`) and goes to the
//!   player; controls act on it (`live`, `voice` and `rate` are saved too); `missed` is said.
//! - **State.** After every change each connected workspace's hub is told what this speaker
//!   does for it (`speech.state`): what it plays only to the hub it came from.
//! - **Keys** ([`tty_keys`], `twr speak` in a terminal): `s` stop, `p` pause or resume, `n`
//!   skip, `q` (or Ctrl-C) quit.

use std::collections::BTreeSet;
use std::future::Future;
use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::bail;
use serde_json::Value;
use tokio::sync::mpsc;
use twr_core::config::SpeechConfig;
use twr_core::speech::{
    name_error, utterances, utterances_more, CtlOp, Origin, SpeakOpts, SpeechAttachParams,
    SpeechItem, SpeechStateParams, TEXT_MAX,
};

use crate::engine::{Engine, Prefs};
use crate::link::{Link, LinkEvent, LinkSpec, ParamsFn};
use crate::player::{Effect, Msg, Player};
use crate::state::{live_key, SpeechState, StateStore};

/// Where the speaker's notes go (attached, standing by, an engine error, ssh's own words).
pub type Reporter = Arc<dyn Fn(&str) + Send + Sync>;

/// What a speaker plays, told after every round for each workspace attached (as it reports
/// it to that workspace's hub), and whether it says anything now (a message, or a sentence of
/// its own such as an announcement, of any workspace): for a device that also listens
/// (`docs/voice.md`), which silences its own echo and pauses the voice when the user starts
/// to talk.
pub type StateObserver = Arc<dyn Fn(&str, &SpeechStateParams, bool) + Send + Sync>;

/// How a speaker runs.
#[derive(Clone)]
pub struct SpeakerOpts {
    /// Its name (`/read status`, `--on`): 1-64 printable characters, the host's name by
    /// default.
    pub name: String,
    /// `[speech]`.
    pub config: SpeechConfig,
    /// A voice that beats the saved one and `[speech] voice` (`--voice`).
    pub voice: Option<String>,
    /// A rate that beats the saved one and `[speech] rate` (`--rate`).
    pub rate: Option<u32>,
    /// Voices per language that beat `[speech] voices`' (`--voice-for LANG=VOICE`).
    pub voices: std::collections::BTreeMap<String, String>,
    /// The device's state file.
    pub state: StateStore,
    /// Where notes go; `None`: the log (`tracing`).
    pub report: Option<Reporter>,
    /// Read this terminal's keys ([`tty_keys`]) once a hub is attached, not before: until then
    /// ssh may ask for a passphrase or about the host key on the same terminal, and a key
    /// reader in raw mode would take what you type. With `keys` given, ignored.
    pub tty_keys_once_attached: bool,
    /// Told what it plays ([`StateObserver`]); `None`: nobody.
    pub observe: Option<StateObserver>,
    /// Where its voices come from while it runs ([`VoicesSource`]); `None`: `config`'s, as
    /// they were when it started.
    pub voices_source: Option<VoicesSource>,
    /// Request-only (`twr speak --request-only`): live reading off from the start and at
    /// every attach, whatever the state file saved, and a `live` control neither turns it on
    /// nor is saved; no announcements (`attention` is not asked for). So nothing of the feed
    /// is said, live or caught up, and nothing of its own: only what a request or follow
    /// naming this speaker sends ([`SpeechAttachParams::request_only`]: the hub sends it
    /// nothing meant for every speaker, and no feed). The device's watermarks are the other
    /// speakers': it neither sends them, nor starts, moves or saves one, and drops a live or
    /// catch-up message, a `missed` or an announcement a hub would send it anyway, so a
    /// regular speaker of this device catches up on all it has not heard.
    pub request_only: bool,
}

/// The voices a speaker reads with, as a settings screen chose them: the voice of any
/// language (`[speech] voice`) and one per language (`[speech] voices`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Voices {
    pub voice: Option<String>,
    pub voices: std::collections::BTreeMap<String, String>,
}

/// Asked each second while a speaker runs, and once as it starts: the voices as they are now
/// (`None`: unchanged, or unreadable). A change applies from the next chunk on, so a voice
/// chosen in the desktop app's settings is heard on the speaker already running (the TUI's
/// own, `twr speak`). `--voice` and `--voice-for` still beat it; a saved `/read voice` beats
/// its `voice`, as it beats `[speech] voice`.
pub type VoicesSource = Arc<dyn Fn() -> Option<Voices> + Send + Sync>;

/// A [`VoicesSource`] over the config file at `file`: read again only when its modification
/// time or size changes. A file that doesn't parse leaves the voices as they were.
pub fn config_voices(file: std::path::PathBuf) -> VoicesSource {
    let seen: Mutex<Option<(Option<std::time::SystemTime>, u64)>> = Mutex::new(None);
    Arc::new(move || {
        let meta = std::fs::metadata(&file).ok();
        let stamp = (
            meta.as_ref().and_then(|m| m.modified().ok()),
            meta.as_ref().map_or(0, |m| m.len()),
        );
        let mut last = seen.lock().unwrap_or_else(|p| p.into_inner());
        if last.as_ref() == Some(&stamp) {
            return None;
        }
        *last = Some(stamp);
        let speech = match meta {
            None => SpeechConfig::default(),
            Some(_) => {
                let text = std::fs::read_to_string(&file).ok()?;
                speech_table(&text)?
            }
        };
        Some(Voices {
            voice: (!speech.voice.is_empty()).then_some(speech.voice),
            voices: speech.voices,
        })
    })
}

/// `[speech]` of a config file's text, its other tables ignored; `None` if it doesn't parse.
fn speech_table(text: &str) -> Option<SpeechConfig> {
    let value: toml::Table = toml::from_str(text).ok()?;
    match value.get("speech") {
        None => Some(SpeechConfig::default()),
        Some(v) => v.clone().try_into().ok(),
    }
}

impl std::fmt::Debug for SpeakerOpts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpeakerOpts")
            .field("name", &self.name)
            .field("voice", &self.voice)
            .field("rate", &self.rate)
            .field("state", &self.state)
            .field("voices", &self.voices)
            .field("request_only", &self.request_only)
            .finish_non_exhaustive()
    }
}

/// A key of the speaker's own terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// `s`: stop and empty the queue.
    Stop,
    /// `p`: pause, or resume.
    PauseResume,
    /// `n`: the next message.
    Skip,
    /// Pause, whatever it was doing (a device's voice input: the user started to talk).
    Pause,
    /// Go on after a pause (the user stopped talking); nothing when not paused.
    Resume,
    /// `q`, Ctrl-C: quit.
    Quit,
}

/// Keys for [`run`].
pub type KeyInput = mpsc::Receiver<Key>;

/// A change to save in the state file.
type Change = Box<dyn Fn(&mut SpeechState) + Send>;

/// How often a speaker standing by for another one of this machine tries to take over.
pub const OWNER_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

/// The rates a speaker takes, in words per minute (`--rate`, `/read rate`).
pub const RATES: std::ops::RangeInclusive<u32> = 80..=500;

/// The longest voice name a speaker takes, in characters (as a hub does).
pub const VOICE_MAX: usize = 128;

/// What [`run`]'s parts share: the state as last saved, and the voice it gives (for attach
/// params and each attach).
struct Shared {
    state: SpeechState,
    voice: Option<String>,
    /// `--voice`, which beats the saved one.
    voice_flag: Option<String>,
    /// `[speech] voice`, if set: the voice without a saved one.
    cfg_voice: Option<String>,
    /// Changes not saved yet (the last write failed: a full disk): applied to the state read
    /// from the file wherever it is read, and saved again with the next save.
    unsaved: Vec<Change>,
}

impl Shared {
    /// `state` is the state file as it is now: it, and the voice it gives (`--voice`, else
    /// the saved one, else `[speech] voice`), become the shared ones. Called after every save
    /// and every read of the file, so the voice never lags behind the file (a `/read voice`
    /// saved while an attach read the file before it).
    fn adopt(&mut self, mut state: SpeechState) {
        for c in &self.unsaved {
            c(&mut state);
        }
        self.voice = self
            .voice_flag
            .clone()
            .or_else(|| state.voice.clone())
            .or_else(|| self.cfg_voice.clone());
        self.state = state;
    }
}

/// Told each time a workspace's hub has attached this speaker (registered it, so a request
/// may name it), again after each reconnect: the workspace, the speaker's device id, and the
/// id that hub gave this registration (`SpeechAttachAck::attachment`: a request naming it
/// reaches this speaker only; `None` from an older hub).
pub type AttachedHook = Arc<dyn Fn(&str, &str, Option<&str>) + Send + Sync>;

/// Told each time a workspace's connection ends (its registration is gone): the workspace.
/// What the speaker still has of it (a request being said) is observed
/// ([`SpeakerOpts::observe`]) until it is over, its last state the idle one.
pub type DetachedHook = Arc<dyn Fn(&str) + Send + Sync>;

/// Told once as [`run_with`] ends after it started (a quit, a shutdown, also while it stood
/// by), last: whether its engine is known to be silent. It ran the engine's stop
/// ([`crate::player::Player::silence`]: `spd-say -C` for `spd`) for what it may still play;
/// false when that failed, or did not finish in 3 s.
pub type StoppedHook = Arc<dyn Fn(bool) + Send + Sync>;

/// What [`run_with`] tells beyond [`SpeakerOpts`].
#[derive(Clone, Default)]
pub struct Hooks {
    /// [`AttachedHook`]; `None`: nobody.
    pub attached: Option<AttachedHook>,
    /// [`DetachedHook`]; `None`: nobody.
    pub detached: Option<DetachedHook>,
    /// [`StoppedHook`]; `None`: nobody.
    pub stopped: Option<StoppedHook>,
}

impl std::fmt::Debug for Hooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hooks")
            .field("attached", &self.attached.is_some())
            .field("detached", &self.detached.is_some())
            .field("stopped", &self.stopped.is_some())
            .finish()
    }
}

/// Runs a speaker on `link` with `engine` until `shutdown` resolves or `q` is pressed
/// (`keys`; `None`: no keys, as in a TUI). Fails at start on a bad name or an unusable state
/// file; afterwards errors are reported and the speaker goes on.
pub async fn run(
    opts: SpeakerOpts,
    link: LinkSpec,
    engine: Box<dyn Engine>,
    keys: Option<KeyInput>,
    shutdown: impl Future<Output = ()>,
) -> anyhow::Result<()> {
    run_with(opts, link, engine, keys, shutdown, Hooks::default()).await
}

/// [`run`], telling `hooks`.
pub async fn run_with(
    opts: SpeakerOpts,
    link: LinkSpec,
    engine: Box<dyn Engine>,
    mut keys: Option<KeyInput>,
    shutdown: impl Future<Output = ()>,
    hooks: Hooks,
) -> anyhow::Result<()> {
    if let Some(e) = name_error("name", &opts.name, 64) {
        bail!("speaker {e}");
    }
    // Every hub would refuse the attach of a voice it can't take, again and again.
    if let Some(e) = opts
        .voice
        .as_deref()
        .and_then(|v| name_error("voice", v, VOICE_MAX))
    {
        bail!("speaker {e}");
    }
    if let Some(r) = opts.rate.filter(|r| !RATES.contains(r)) {
        bail!(
            "speaker rate {r}: {} to {} words per minute",
            RATES.start(),
            RATES.end()
        );
    }
    let report: Reporter = opts
        .report
        .clone()
        .unwrap_or_else(|| Arc::new(|note: &str| tracing::info!("{note}")));
    let store = opts.state.clone();
    let state = store.load()?;
    let cfg = &opts.config;
    // The voices as chosen now: the source's, else `[speech]`'s.
    let chosen = opts
        .voices_source
        .as_ref()
        .and_then(|source| source())
        .unwrap_or_else(|| Voices {
            voice: (!cfg.voice.is_empty()).then(|| cfg.voice.clone()),
            voices: cfg.voices.clone(),
        });
    // Voices per language: `--voice-for` beats the chosen ones.
    let per_language = |chosen: &Voices| {
        let mut v = chosen.voices.clone();
        v.extend(opts.voices.clone());
        v
    };
    let prefs = Prefs {
        voice: opts
            .voice
            .clone()
            .or_else(|| state.voice.clone())
            .or_else(|| chosen.voice.clone()),
        voices: per_language(&chosen),
        lang: None,
        rate: opts.rate.or(state.rate).unwrap_or(cfg.rate),
        volume: cfg.volume,
    };
    let speak = SpeakOpts {
        code: cfg.code,
        paths: cfg.paths,
    };
    let host = link.host();
    let shared = Arc::new(Mutex::new(Shared {
        state,
        voice: prefs.voice.clone(),
        voice_flag: opts.voice.clone(),
        cfg_voice: chosen.voice.clone(),
        unsaved: Vec::new(),
    }));
    let params: ParamsFn = {
        let (shared, host) = (shared.clone(), host.clone());
        let (name, engine_name) = (opts.name.clone(), engine.name().to_string());
        let request_only = opts.request_only;
        // Request-only: no announcements asked for (and none said: live reading is off).
        let read: Vec<_> = cfg
            .read
            .iter()
            .copied()
            .filter(|k| !(request_only && *k == twr_core::speech::ReadKind::Attention))
            .collect();
        let read = if read.is_empty() {
            twr_core::speech::default_read()
        } else {
            read
        };
        let (turn_from, catchup) = (cfg.turn_from, cfg.catchup_secs);
        let store = store.clone();
        Arc::new(move |ws: &str| {
            let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
            // The file as it is now: another speaker of this device (the one this one stood
            // by for) may have read on and switched live reading since. Every change here is
            // saved at once (before the engine is waited on), so the file holds this one's
            // too; one made since is saved next, and the shared voice follows that save.
            match store.load() {
                Ok(fresh) => s.adopt(fresh),
                Err(e) => tracing::debug!("speaker: reading its state again: {e:#}"),
            }
            SpeechAttachParams {
                device: s.state.device.clone(),
                name: name.clone(),
                engine: engine_name.clone(),
                voice: s.voice.clone(),
                live: !request_only && s.state.live(&host, ws),
                read: read.clone(),
                turn_from,
                // Request-only: no feed to resume (the watermarks are the other speakers').
                watermarks: if request_only {
                    Default::default()
                } else {
                    s.state.watermarks.clone()
                },
                catchup_secs: catchup,
                request_only,
            }
        })
    };
    // One speaker of this device speaks for a machine's hubs: another one for the same hubs
    // (the TUI's own, `twr speak`), whichever of them it reaches, makes this one stand by
    // until it lets go.
    tokio::pin!(shutdown);
    let mut said_standby = false;
    let _owner = loop {
        match store.try_own(&host) {
            Ok(Some(owner)) => break Some(owner),
            Ok(None) => {
                if !said_standby {
                    report("standing by: another speaker of this machine speaks for these hubs; this one takes over when it stops");
                    said_standby = true;
                }
                // Its controls are read while it stands by: a quit (`q`, `quit`, the end of
                // `--control stdio`'s input) ends it now. The others have nothing to act on
                // yet (nothing is queued or playing): dropped. It said nothing: silent.
                let retry = tokio::time::sleep(OWNER_RETRY);
                tokio::pin!(retry);
                let stopped = || {
                    if let Some(stopped) = &hooks.stopped {
                        stopped(true);
                    }
                };
                loop {
                    tokio::select! {
                        _ = &mut shutdown => {
                            stopped();
                            return Ok(());
                        }
                        key = next_key(&mut keys) => match key {
                            Some(Key::Quit) => {
                                stopped();
                                return Ok(());
                            }
                            Some(_) => {}
                            // The key reader ended (the terminal went away).
                            None => keys = None,
                        },
                        () = &mut retry => break,
                    }
                }
            }
            Err(e) => {
                report(&format!(
                    "speaker: {e:#}; speaking without telling other speakers of this machine"
                ));
                break None;
            }
        }
    };
    if said_standby {
        report("this speaker speaks now");
    }
    // A place to start from (an attach's head, a new orchestrator's start) is saved by the
    // link before it passes it on, so an attach made meanwhile (a quick reconnect) has it.
    let persist: crate::link::PersistFn = {
        let (store, shared) = (store.clone(), shared.clone());
        let request_only = opts.request_only;
        Arc::new(move |_ws: &str, p: crate::link::Persist<'_>| {
            // Request-only: it reads no feed, so it starts none (the watermarks are the other
            // speakers', who have yet to hear what comes after theirs).
            if request_only {
                return;
            }
            let (thread, seq) = match p {
                crate::link::Persist::Attached(ack) => match &ack.orchestrator {
                    Some(o) => (o.clone(), ack.head),
                    None => return,
                },
                crate::link::Persist::Orchestrator(t) => (t.to_string(), 0),
            };
            // The shared state held through the write and its adoption, as the speaker's own
            // saves hold it: states are adopted in the order they were written.
            let mut sh = shared.lock().unwrap_or_else(|p| p.into_inner());
            match store.update(|s| s.init_watermark(&thread, seq)) {
                Ok(s) => sh.adopt(s),
                Err(e) => {
                    tracing::warn!("speaker: saving where {thread} starts: {e:#}");
                    // Kept, and saved with the next save.
                    sh.unsaved
                        .push(Box::new(move |s| s.init_watermark(&thread, seq)));
                    let st = sh.state.clone();
                    sh.adopt(st);
                }
            }
        })
    };
    let mut link = Link::start_with(link, params, persist);
    // The keys read once a hub is attached ([`SpeakerOpts::tty_keys_once_attached`]), and
    // the terminal's raw mode while they are.
    let mut want_keys = opts.tty_keys_once_attached && keys.is_none();
    let mut key_guard: Option<KeyGuard> = None;
    let mut player = Player::new(engine, prefs);
    let mut connected: BTreeSet<String> = BTreeSet::new();
    // Workspaces whose connection ended while something of theirs was under way (a request
    // still said): observed until it is over, so an observer's last word of each is idle.
    let mut draining: BTreeSet<String> = BTreeSet::new();
    let mut said_error: Option<String> = None;
    let mut saver = Saver {
        store: store.clone(),
        shared: shared.clone(),
        report: report.clone(),
        failed: false,
        starts: Vec::new(),
        request_only: opts.request_only,
    };
    // The machine keeps no clock: it is told each second ([`Machine::tick`]: a batch whose
    // messages stopped coming ends).
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        // Changes to save, gathered from this round.
        let mut changes: Vec<Change> = Vec::new();
        tokio::select! {
            _ = &mut shutdown => break,
            key = next_key(&mut keys) => match key {
                Some(Key::Quit) => break,
                // Its hub is told of a follow stopped so, and sends nothing more of it.
                Some(Key::Stop) => player.machine.stop_here(),
                Some(Key::PauseResume) => player.machine.toggle_pause(),
                Some(Key::Skip) => player.machine.skip(),
                Some(Key::Pause) => player.machine.pause(),
                Some(Key::Resume) => player.machine.resume(),
                // The key reader ended (the terminal went away): the terminal goes back out
                // of raw mode with it.
                None => {
                    keys = None;
                    key_guard = None;
                }
            },
            ev = link.next() => {
                let Some(ev) = ev else { break };
                match ev {
                    LinkEvent::Attached { ws, ack } => {
                        if want_keys {
                            want_keys = false;
                            match tty_keys() {
                                Ok(Some((k, g))) => {
                                    keys = Some(k);
                                    key_guard = Some(g);
                                    report("keys: s stop · p pause · n skip · q quit");
                                }
                                Ok(None) => {}
                                Err(e) => report(&format!("no keys: {e:#}")),
                            }
                        }
                        // As last saved or read: the voice follows every save ([`Shared::adopt`]).
                        let (live, voice, rate, device) = {
                            let s = shared.lock().unwrap_or_else(|p| p.into_inner());
                            (
                                !opts.request_only && s.state.live(&host, &ws),
                                s.voice.clone(),
                                s.state.rate,
                                s.state.device.clone(),
                            )
                        };
                        if let Some(attached) = &hooks.attached {
                            attached(&ws, &device, ack.attachment.as_deref());
                        }
                        player.machine.set_live(&ws, live);
                        // The voice and rate as the state file has them now (another speaker
                        // of this device may have changed them), unless given on the command
                        // line.
                        if player.machine.prefs().voice != voice {
                            player.machine.set_voice(voice);
                        }
                        let rate = opts.rate.or(rate).unwrap_or(opts.config.rate);
                        if player.machine.prefs().rate != rate {
                            player.machine.set_rate(rate);
                        }
                        if let Some(orch) = ack.orchestrator.filter(|_| !opts.request_only) {
                            let head = ack.head;
                            changes.push(Box::new(move |s| s.init_watermark(&orch, head)));
                        }
                        report(&format!(
                            "{}: connected; live reading {}",
                            place(&host, &ws),
                            match (live, opts.request_only) {
                                (_, true) => "off (request-only)",
                                (true, false) => "on",
                                (false, false) => "off",
                            }
                        ));
                        draining.remove(&ws);
                        connected.insert(ws);
                    }
                    LinkEvent::Detached { ws, why } => {
                        report(&format!("{}: disconnected ({why})", place(&host, &ws)));
                        if let Some(detached) = &hooks.detached {
                            detached(&ws);
                        }
                        connected.remove(&ws);
                        player.machine.detached(&ws);
                        if opts.observe.is_some() {
                            draining.insert(ws);
                        }
                    }
                    LinkEvent::Note(n) => report(&n),
                    LinkEvent::Item { ws, item } => {
                        item_to_player(
                            &mut player,
                            &ws,
                            &host,
                            item,
                            &speak,
                            opts.request_only,
                            &mut changes,
                        );
                    }
                }
            }
            _ = player.next_done() => {}
            _ = tick.tick() => {
                player.machine.tick();
                // Voices chosen meanwhile (the desktop app's settings, a phone's): from the
                // next chunk on.
                if let Some(chosen) = opts.voices_source.as_ref().and_then(|source| source()) {
                    let voice = {
                        let mut s = shared.lock().unwrap_or_else(|p| p.into_inner());
                        s.cfg_voice = chosen.voice.clone();
                        let state = s.state.clone();
                        s.adopt(state);
                        s.voice.clone()
                    };
                    if player.machine.prefs().voice != voice {
                        player.machine.set_voice(voice);
                    }
                    let voices = per_language(&chosen);
                    if player.machine.prefs().voices != voices {
                        player.machine.set_voices(voices);
                    }
                }
            }
        }
        // Saved before the engine is waited on: `sync` may wait for `after_stop` (`spd-say
        // -C`, up to 2 s), and a speaker aborted meanwhile (the TUI's, on quit) would lose
        // watermarks and switches. A message that starts is saved after it, once the engine
        // says it: aborted before, it isn't counted as read.
        saver.save(&mut player, changes, false);
        player.sync().await;
        saver.save(&mut player, Vec::new(), true);
        let error = player.machine.error().map(str::to_string);
        if error.is_some() && error != said_error {
            report(&format!(
                "speaker: {}",
                error.as_deref().unwrap_or_default()
            ));
        }
        said_error = error;
        let speaking = player.machine.current().is_some();
        for ws in &connected {
            let state = player.machine.state_for(ws);
            if let Some(observe) = &opts.observe {
                observe(ws, &state, speaking);
            }
            link.report(ws, state);
        }
        // A workspace gone: what is left of it, until nothing is. Only its own message counts
        // as playing (another workspace's says what the speaker says), and its last line is
        // the idle one.
        draining.retain(|ws| {
            let state = player.machine.state_for(ws);
            if let Some(observe) = &opts.observe {
                observe(ws, &state, false);
            }
            state.playing.is_some() || state.queued > 0 || state.following
        });
    }
    // Quitting stops the voice, also what speech-dispatcher still has of the chunk (or of
    // one an earlier stop could not confirm silent): told to `hooks.stopped`.
    let silent =
        match tokio::time::timeout(std::time::Duration::from_secs(3), player.silence()).await {
            Ok(Ok(())) => true,
            Ok(Err(e)) => {
                report(&format!("speaker: the voice may still be speaking: {e:#}"));
                false
            }
            Err(_) => {
                report("speaker: the voice may still be speaking: its stop did not finish in 3 s");
                false
            }
        };
    drop(key_guard);
    if let Some(stopped) = &hooks.stopped {
        stopped(silent);
    }
    Ok(())
}

/// Saves what a round of [`run`] changed.
struct Saver {
    store: StateStore,
    shared: Arc<Mutex<Shared>>,
    report: Reporter,
    /// The last save failed (said once until one works).
    failed: bool,
    /// Starts not saved yet: saved once the engine said the start ([`Effect::Started`]).
    starts: Vec<(String, u64)>,
    /// [`SpeakerOpts::request_only`]: no watermark is ever saved (it plays no feed).
    request_only: bool,
}

impl Saver {
    /// Saves `changes` and the watermarks the machine asks for; the state saved becomes the
    /// shared one ([`Shared::adopt`]). Nothing to save, no write.
    fn save(&mut self, player: &mut Player, mut changes: Vec<Change>, started: bool) {
        for e in player.machine.take_effects() {
            if self.request_only {
                // Nothing of a feed reaches its machine; a watermark would be another
                // speaker's to move.
                continue;
            }
            match e {
                Effect::Watermark { thread, seq } => {
                    changes.push(Box::new(move |s| s.set_watermark(&thread, seq)))
                }
                Effect::Started { thread, seq } => self.starts.push((thread, seq)),
            }
        }
        // Once the engine is saying what starts (`started`): its watermark too.
        if started {
            for (thread, seq) in self.starts.drain(..) {
                changes.push(Box::new(move |s| s.set_watermark(&thread, seq)));
            }
        }
        // What a failed save left is saved first (each change applies again as it did). The
        // shared state is held through the write and its adoption, as every other save holds
        // it (the link's, [`Persist`]): states are adopted in the order they were written.
        let mut sh = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        let mut all = std::mem::take(&mut sh.unsaved);
        all.extend(changes);
        if all.is_empty() {
            return;
        }
        match self.store.update(|s| all.iter().for_each(|c| c(s))) {
            Ok(s) => {
                sh.adopt(s);
                if self.failed {
                    (self.report)("speaker: its state is saved again");
                }
                self.failed = false;
            }
            Err(e) => {
                if !self.failed {
                    (self.report)(&format!("speaker: saving its state: {e:#} (tried again)"));
                }
                self.failed = true;
                // Kept: in effect here (attaches and live reading follow them), saved with the
                // next save.
                sh.unsaved = all;
                let st = sh.state.clone();
                sh.adopt(st);
            }
        }
    }
}

/// Where a workspace is, for notes: `ws`, or `host:ws` over SSH.
fn place(host: &str, ws: &str) -> String {
    if host == crate::state::LOCAL_HOST {
        ws.to_string()
    } else {
        format!("{host}:{ws}")
    }
}

/// The next key; `None` once the keys are gone (pending without keys).
async fn next_key(keys: &mut Option<KeyInput>) -> Option<Key> {
    match keys {
        Some(k) => k.recv().await,
        None => futures::future::pending().await,
    }
}

/// Hands an item of `ws`'s feed to the player; what to save goes to `changes`.
/// `request_only` ([`SpeakerOpts::request_only`]): a `live` control is ignored, and what is
/// not a request's (a live or catch-up message, `missed`, `orchestrator`, an announcement) is
/// dropped untouched: no watermark moves for it.
fn item_to_player(
    player: &mut Player,
    ws: &str,
    host: &str,
    item: SpeechItem,
    speak: &SpeakOpts,
    request_only: bool,
    changes: &mut Vec<Change>,
) {
    let m = &mut player.machine;
    if request_only {
        let feed = match &item {
            SpeechItem::Msg { origin, .. } => *origin != Origin::Request,
            SpeechItem::Missed { .. }
            | SpeechItem::Orchestrator { .. }
            | SpeechItem::Announce { .. }
            | SpeechItem::Retract { .. } => true,
            _ => false,
        };
        if feed {
            tracing::debug!("request-only: dropping an item of the feed");
            return;
        }
    }
    match item {
        SpeechItem::Msg {
            thread,
            seq,
            turn,
            mut text,
            mut truncated,
            origin,
            batch,
            ..
        } => {
            // No more than a hub sends, whatever this one sent.
            if text.len() > TEXT_MAX {
                let mut end = TEXT_MAX;
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.truncate(end);
                truncated = true;
            }
            m.push(Msg {
                batch,
                truncated,
                turn,
                ..Msg::new(ws, &thread, seq, utterances(&text, speak), origin)
            })
        }
        SpeechItem::Follow {
            thread,
            turn,
            batch,
        } => m.follow(ws, &thread, turn, batch),
        SpeechItem::FollowEnd { batch } => m.follow_end(ws, batch),
        SpeechItem::Part {
            batch,
            n,
            seq,
            mut text,
            end,
            mut truncated,
            drop,
        } => {
            // No more than a hub sends of a message, whatever this one sent.
            if text.len() > TEXT_MAX {
                let mut cut = TEXT_MAX;
                while !text.is_char_boundary(cut) {
                    cut -= 1;
                }
                text.truncate(cut);
                truncated = true;
            }
            // Only a message's first words have their first chunk cut short.
            let chunks = if m.part_is_first(ws, batch, n) {
                utterances(&text, speak)
            } else {
                utterances_more(&text, speak)
            };
            m.part(ws, batch, n, seq, chunks, end || truncated, truncated, drop)
        }
        SpeechItem::Ctl { op, value } => match op {
            CtlOp::Stop => m.stop_from(ws),
            CtlOp::Pause => m.pause(),
            CtlOp::Resume => m.resume(),
            CtlOp::Skip => m.skip(),
            CtlOp::Replace => {
                let v = value.unwrap_or(Value::Null);
                match (v["batch"].as_u64(), v["count"].as_u64()) {
                    (Some(batch), Some(count)) => {
                        m.replace(ws, batch, u32::try_from(count).unwrap_or(u32::MAX))
                    }
                    _ => tracing::debug!("a replace without batch and count: {v}"),
                }
            }
            // Request-only: live reading stays off, and the device's saved switch (another
            // speaker's) is left as it is.
            CtlOp::Live if request_only => tracing::debug!("request-only: ignoring {value:?}"),
            CtlOp::Live => {
                if let Some(on) = value.as_ref().and_then(Value::as_bool) {
                    m.set_live(ws, on);
                    let key = live_key(host, ws);
                    changes.push(Box::new(move |s| {
                        s.live.insert(key.clone(), on);
                    }));
                }
            }
            // A voice or rate a hub checked, checked again: saved, a bad one would be sent to
            // every hub at each attach (and refused there).
            CtlOp::Voice => match value.as_ref().and_then(Value::as_str) {
                Some(v) if v.is_empty() || name_error("voice", v, VOICE_MAX).is_none() => {
                    let v = (!v.is_empty()).then(|| v.to_string());
                    m.set_voice(v.clone());
                    // The shared voice follows once this is saved ([`Shared::adopt`]).
                    changes.push(Box::new(move |s| s.voice = v.clone()));
                }
                _ => tracing::debug!("ignoring a voice control: {value:?}"),
            },
            CtlOp::Rate => match value
                .as_ref()
                .and_then(Value::as_u64)
                .and_then(|r| u32::try_from(r).ok())
                .filter(|r| RATES.contains(r))
            {
                Some(r) => {
                    m.set_rate(r);
                    changes.push(Box::new(move |s| s.rate = Some(r)));
                }
                None => tracing::debug!("ignoring a rate control: {value:?}"),
            },
        },
        SpeechItem::Missed {
            thread,
            count,
            upto,
        } => m.missed(ws, &thread, count, upto),
        SpeechItem::Orchestrator { thread } => {
            // The feed reads a new orchestrator from its start.
            changes.push(Box::new(move |s| s.init_watermark(&thread, 0)));
        }
        // No more than a hub sends, whatever this one sent: one clean line.
        SpeechItem::Announce { key, text } => {
            let text = twr_core::speech::clean(&text);
            let text = text.chars().take(twr_core::speech::ANNOUNCE_MAX).collect();
            m.announce(ws, &key, text)
        }
        SpeechItem::Retract { key } => m.retract(ws, &key),
    }
}

/// Whether the terminal is in raw mode for [`tty_keys`] (the panic hook restores it).
static RAW: AtomicBool = AtomicBool::new(false);

/// Whether [`tty_keys`] has the terminal in raw mode now: a line printed then ends with
/// `\r\n`.
pub fn raw_mode() -> bool {
    RAW.load(Ordering::SeqCst)
}

/// Installs, once, a panic hook that leaves raw mode before the panic is printed.
fn restore_on_panic() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if RAW.swap(false, Ordering::SeqCst) {
                let _ = crossterm::terminal::disable_raw_mode();
            }
            prev(info);
        }));
    });
}

/// The speaker's keys while it lives: raw mode, and the thread reading them. Dropping it ends
/// both.
pub struct KeyGuard {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for KeyGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyGuard").finish_non_exhaustive()
    }
}

impl Drop for KeyGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        if RAW.swap(false, Ordering::SeqCst) {
            let _ = crossterm::terminal::disable_raw_mode();
        }
    }
}

/// The terminal's keys ([`Key`]), when stdin is a terminal: it goes into raw mode (left on
/// drop of the guard, and on a panic), so lines printed meanwhile need `\r\n`. `None` without a
/// terminal.
pub fn tty_keys() -> anyhow::Result<Option<(KeyInput, KeyGuard)>> {
    use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
    if !std::io::stdin().is_terminal() {
        return Ok(None);
    }
    restore_on_panic();
    crossterm::terminal::enable_raw_mode()?;
    RAW.store(true, Ordering::SeqCst);
    let (tx, rx) = mpsc::channel(16);
    let stop = Arc::new(AtomicBool::new(false));
    let st = stop.clone();
    let thread = std::thread::Builder::new()
        .name("twr-speak-keys".into())
        .spawn(move || {
            while !st.load(Ordering::SeqCst) {
                match event::poll(std::time::Duration::from_millis(100)) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(_) => return,
                }
                let Ok(Event::Key(k)) = event::read() else {
                    continue;
                };
                if k.kind != KeyEventKind::Press {
                    continue;
                }
                let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
                let key = match k.code {
                    KeyCode::Char('c' | 'd') if ctrl => Key::Quit,
                    KeyCode::Char('q') => Key::Quit,
                    KeyCode::Char('s') => Key::Stop,
                    KeyCode::Char('p') | KeyCode::Char(' ') => Key::PauseResume,
                    KeyCode::Char('n') => Key::Skip,
                    _ => continue,
                };
                // Never waits: a key pressed while 16 wait is dropped (the speaker is busy;
                // press it again), so the reader always sees `stop` and quitting never hangs.
                match tx.try_send(key) {
                    Err(mpsc::error::TrySendError::Closed(_)) => return,
                    Err(mpsc::error::TrySendError::Full(_)) => continue,
                    Ok(()) if key == Key::Quit => return,
                    Ok(()) => {}
                }
            }
        });
    // No reader, no raw mode: the terminal goes back as it was.
    let thread = match thread {
        Ok(t) => t,
        Err(e) => {
            let _ = crossterm::terminal::disable_raw_mode();
            RAW.store(false, Ordering::SeqCst);
            return Err(e.into());
        }
    };
    Ok(Some((
        rx,
        KeyGuard {
            stop,
            thread: Some(thread),
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{FakeEngine, FakeEvent, FakeHandle};
    use crate::link::{manual, ManualEvent, ManualHub};
    use serde_json::json;
    use std::time::Duration;
    use twr_core::speech::{MsgKind, Origin, SpeechAttachAck};

    /// What the attached hook was told: (workspace, device, attachment).
    type Told = (String, String, Option<String>);

    /// A speaker on a manual link with a fake engine, its state in a tempdir.
    struct Rig {
        hub: ManualHub,
        fake: FakeHandle,
        store: StateStore,
        keys: mpsc::Sender<Key>,
        stop: Option<tokio::sync::oneshot::Sender<()>>,
        task: tokio::task::JoinHandle<anyhow::Result<()>>,
        notes: Arc<Mutex<Vec<String>>>,
        /// What the attached hook was told.
        attached: Arc<Mutex<Vec<Told>>>,
        /// What the detached hook was told.
        detached: Arc<Mutex<Vec<String>>>,
        /// What the stopped hook was told.
        stopped: Arc<Mutex<Vec<bool>>>,
    }

    fn opts(store: &StateStore, notes: &Arc<Mutex<Vec<String>>>) -> SpeakerOpts {
        let notes = notes.clone();
        SpeakerOpts {
            tty_keys_once_attached: false,
            observe: None,
            voices_source: None,
            request_only: false,
            name: "test speaker".into(),
            config: SpeechConfig::default(),
            voice: None,
            rate: None,
            voices: Default::default(),
            state: store.clone(),
            report: Some(Arc::new(move |n: &str| {
                notes.lock().unwrap().push(n.to_string())
            })),
        }
    }

    fn start(store: &StateStore, engine: (FakeEngine, FakeHandle)) -> Rig {
        start_with(store, engine, |_| {})
    }

    fn start_with(
        store: &StateStore,
        (engine, fake): (FakeEngine, FakeHandle),
        change: impl FnOnce(&mut SpeakerOpts),
    ) -> Rig {
        let (link, hub) = manual();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let (keys, key_rx) = mpsc::channel(8);
        let notes = Arc::new(Mutex::new(Vec::new()));
        let mut opts = opts(store, &notes);
        change(&mut opts);
        let attached = Arc::new(Mutex::new(Vec::new()));
        let told = attached.clone();
        let detached = Arc::new(Mutex::new(Vec::new()));
        let gone = detached.clone();
        let stopped_told = Arc::new(Mutex::new(Vec::new()));
        let silent = stopped_told.clone();
        let hooks = Hooks {
            stopped: Some(Arc::new(move |quiet: bool| {
                silent.lock().unwrap().push(quiet)
            })),
            attached: Some(Arc::new(
                move |ws: &str, device: &str, attachment: Option<&str>| {
                    told.lock().unwrap().push((
                        ws.to_string(),
                        device.to_string(),
                        attachment.map(str::to_string),
                    ))
                },
            )),
            detached: Some(Arc::new(move |ws: &str| {
                gone.lock().unwrap().push(ws.to_string())
            })),
        };
        let task = tokio::spawn(run_with(
            opts,
            LinkSpec::Manual(link),
            Box::new(engine),
            Some(key_rx),
            async move {
                let _ = stopped.await;
            },
            hooks,
        ));
        Rig {
            hub,
            fake,
            store: store.clone(),
            keys,
            stop: Some(stop),
            task,
            notes,
            attached,
            detached,
            stopped: stopped_told,
        }
    }

    impl Rig {
        fn send(&self, ev: ManualEvent) {
            self.hub.events.send(ev).unwrap();
        }

        /// `ws`'s hub attaches the speaker; the params it sent.
        async fn connect(
            &mut self,
            ws: &str,
            orchestrator: Option<&str>,
            head: u64,
        ) -> SpeechAttachParams {
            self.connect_as(ws, orchestrator, head, None).await
        }

        /// [`Rig::connect`], the hub naming this registration `attachment`.
        async fn connect_as(
            &mut self,
            ws: &str,
            orchestrator: Option<&str>,
            head: u64,
            attachment: Option<&str>,
        ) -> SpeechAttachParams {
            self.send(ManualEvent::Connect {
                ws: ws.into(),
                ack: SpeechAttachAck {
                    orchestrator: orchestrator.map(str::to_string),
                    head,
                    attachment: attachment.map(str::to_string),
                },
            });
            let (w, p) = self.hub.attaches.recv().await.unwrap();
            assert_eq!(w, ws);
            p
        }

        fn item(&self, ws: &str, item: SpeechItem) {
            self.send(ManualEvent::Item {
                ws: ws.into(),
                item,
            });
        }

        fn state(&self) -> SpeechState {
            self.store.load().unwrap()
        }

        async fn shut(mut self) {
            let _ = self.stop.take().unwrap().send(());
            self.task.await.unwrap().unwrap();
        }
    }

    fn msg(seq: u64, text: &str, origin: Origin) -> SpeechItem {
        SpeechItem::Msg {
            thread: "T".into(),
            seq,
            turn: Some(1),
            ts: "2026-10-27T12:00:00Z".into(),
            kind: MsgKind::Reply,
            text: text.into(),
            truncated: false,
            origin,
            batch: None,
        }
    }

    fn req(seq: u64, text: &str, batch: u64) -> SpeechItem {
        match msg(seq, text, Origin::Request) {
            SpeechItem::Msg {
                thread,
                seq,
                turn,
                ts,
                kind,
                text,
                truncated,
                origin,
                ..
            } => SpeechItem::Msg {
                thread,
                seq,
                turn,
                ts,
                kind,
                text,
                truncated,
                origin,
                batch: Some(batch),
            },
            _ => unreachable!(),
        }
    }

    fn ctl(op: CtlOp, value: Option<Value>) -> SpeechItem {
        SpeechItem::Ctl { op, value }
    }

    /// Waits (virtual time) until `f` holds.
    async fn until(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..2000 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never: {what}");
    }

    fn store() -> (tempfile::TempDir, StateStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = StateStore::in_data_dir(dir.path());
        (dir, store)
    }

    fn live_on(store: &StateStore, ws: &str) {
        store
            .update(|s| {
                s.live.insert(live_key("local", ws), true);
            })
            .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_live_message_is_read_and_its_watermark_saved_as_it_starts() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::manual());
        let p = r.connect("default", Some("T"), 3).await;
        assert!(p.watermarks.is_empty() && !p.live);
        assert_eq!(p.name, "test speaker");
        assert_eq!(p.engine, "fake");
        // The head is saved at once: nothing said meanwhile is lost.
        until("head saved", || r.state().watermark("T") == Some(3)).await;
        // Live off: a message counts as read, unsaid.
        r.item("default", msg(4, "Not said.", Origin::Live));
        until("4 handled", || r.state().watermark("T") == Some(4)).await;
        r.item("default", ctl(CtlOp::Live, Some(json!(true))));
        until("live saved", || r.state().live("local", "default")).await;
        r.item("default", msg(5, "Hello **there**.", Origin::Live));
        until("speaking", || r.fake.speaking()).await;
        assert_eq!(r.fake.spoken(), vec!["Hello there."]);
        assert_eq!(r.state().watermark("T"), Some(5), "saved as it started");
        // The hub hears what plays.
        let mut playing = None;
        while let Ok((ws, s)) = r.hub.states.try_recv() {
            assert_eq!(ws, "default");
            playing = s.playing.or(playing);
        }
        assert_eq!(playing.map(|p| p.seq), Some(5));
        r.fake.finish();
        until("finished", || r.fake.finished().len() == 1).await;
        r.shut().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_reconnect_during_playback_or_with_a_queue_repeats_nothing() {
        let (_d, store) = store();
        live_on(&store, "default");
        let mut r = start(&store, FakeEngine::manual());
        r.connect("default", Some("T"), 4).await;
        r.item("default", msg(5, "Five.", Origin::Live));
        r.item("default", msg(6, "Six.", Origin::Live));
        until("five", || r.fake.speaking()).await;
        r.send(ManualEvent::Disconnect {
            ws: "default".into(),
        });
        let p = r.connect("default", Some("T"), 6).await;
        assert_eq!(p.watermarks.get("T"), Some(&5), "five started, six didn't");
        assert!(p.live);
        // The hub sends what came after the watermark again (and a confused one, five).
        r.item("default", msg(5, "Five.", Origin::Catchup));
        r.item("default", msg(6, "Six.", Origin::Catchup));
        r.item("default", msg(7, "Seven.", Origin::Live));
        for n in 1..=3 {
            until("a chunk", || r.fake.speaking()).await;
            r.fake.finish();
            until("done", || r.fake.finished().len() == n).await;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(r.fake.spoken(), vec!["Five.", "Six.", "Seven."]);
        assert_eq!(r.state().watermark("T"), Some(7));
        r.shut().await;
    }

    /// `--request-only` with live reading saved on, and announcements asked for in
    /// `[speech] read`: it attaches with live off and without them, at its first attach and
    /// after a reconnect, and says nothing of the feed (live, caught up, missed, announced)
    /// nor turns live on for a `live` control (which it doesn't save either: the device's
    /// switch is another speaker's). A request's batch is still read. The device's
    /// watermarks are the other speakers': it sends none, and starts, moves or saves none (of
    /// the orchestrator it is told of, of what it drops), so a regular speaker of the device
    /// started after it resumes where it left off, and is caught up on all it has not heard.
    #[tokio::test(start_paused = true)]
    async fn a_request_only_speaker_says_only_what_it_was_asked() {
        let (_d, store) = store();
        live_on(&store, "default");
        // A regular speaker of this device heard T up to 2; U was never followed here.
        store.update(|s| s.set_watermark("T", 2)).unwrap();
        let mut r = start_with(&store, FakeEngine::timed(Duration::from_secs(1)), |o| {
            o.request_only = true;
            o.config.read.push(twr_core::speech::ReadKind::Attention);
        });
        let unsolicited = |r: &Rig, ws: &str, from: u64| {
            r.item(ws, msg(from, "Caught up.", Origin::Catchup));
            r.item(ws, msg(from + 1, "Live.", Origin::Live));
            r.item(
                ws,
                SpeechItem::Missed {
                    thread: "T".into(),
                    count: 2,
                    upto: from - 1,
                },
            );
            r.item(
                ws,
                SpeechItem::Announce {
                    key: "api".into(),
                    text: "api needs your permission".into(),
                },
            );
        };
        for (head, from) in [(3, 4), (5, 20)] {
            let p = r.connect("default", Some("U"), head).await;
            assert!(p.request_only);
            assert!(p.watermarks.is_empty(), "{:?}", p.watermarks);
            assert!(!p.live, "live reading saved on, sent off");
            assert!(!p.read.contains(&twr_core::speech::ReadKind::Attention));
            unsolicited(&r, "default", from);
            r.item("default", ctl(CtlOp::Live, Some(json!(true))));
            unsolicited(&r, "default", from + 2);
            r.item("default", SpeechItem::Orchestrator { thread: "V".into() });
            tokio::time::sleep(Duration::from_secs(5)).await;
            assert!(r.fake.spoken().is_empty(), "{:?}", r.fake.spoken());
            let st = r.state();
            assert_eq!(
                (st.watermark("T"), st.watermark("U"), st.watermark("V")),
                (Some(2), None, None),
                "no watermark started or moved"
            );
            assert!(
                r.state().live("local", "default"),
                "the saved switch is left as it was"
            );
            let mut live = None;
            while let Ok((_, s)) = r.hub.states.try_recv() {
                live = Some(s.live);
            }
            assert_eq!(live, Some(false), "it tells its hub live reading is off");
            r.send(ManualEvent::Disconnect {
                ws: "default".into(),
            });
        }
        // What a request sends it is read.
        r.connect("default", Some("T"), 30).await;
        r.item(
            "default",
            ctl(CtlOp::Replace, Some(json!({"batch": 1, "count": 1}))),
        );
        r.item("default", req(30, "Asked for.", 1));
        until("said", || r.fake.finished().len() == 1).await;
        assert_eq!(r.fake.spoken(), vec!["Asked for."]);
        assert_eq!(r.state().watermark("T"), Some(2), "a request moves none");
        assert!(
            r.notes
                .lock()
                .unwrap()
                .iter()
                .any(|n| n.contains("live reading off (request-only)")),
            "{:?}",
            r.notes.lock().unwrap()
        );
        r.shut().await;
        // The regular speaker back: it resumes T after what it heard, so its hub catches it
        // up on what came since (`catchup`), none of it consumed by the request-only one.
        let mut r = start(&store, FakeEngine::timed(Duration::from_millis(100)));
        let p = r.connect("default", Some("T"), 30).await;
        assert_eq!(p.watermarks.get("T"), Some(&2), "{:?}", p.watermarks);
        r.item("default", msg(3, "Unheard.", Origin::Catchup));
        until("said", || r.fake.finished().len() == 1).await;
        assert_eq!(r.fake.spoken(), vec!["Unheard."]);
        r.shut().await;
    }

    /// A workspace whose connection ends is told (the detached hook) at once; a request of it
    /// still being said is observed until it is over, and its last state is the idle one:
    /// what watches the states never keeps that workspace playing. Another workspace's
    /// changes are not its own.
    #[tokio::test(start_paused = true)]
    async fn a_workspace_gone_is_observed_until_its_request_is_said() {
        let (_d, store) = store();
        type Seen = (String, bool, u32, bool);
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let watch = seen.clone();
        let mut r = start_with(&store, FakeEngine::manual(), move |o| {
            o.observe = Some(Arc::new(move |ws, state, speaking| {
                watch.lock().unwrap().push((
                    ws.to_string(),
                    state.playing.is_some(),
                    state.queued,
                    speaking,
                ))
            }));
        });
        r.connect("default", Some("T"), 30).await;
        r.connect("work", Some("W"), 1).await;
        r.item(
            "default",
            ctl(CtlOp::Replace, Some(json!({"batch": 1, "count": 2}))),
        );
        r.item("default", req(30, "Asked for.", 1));
        r.item("default", req(31, "And this.", 1));
        until("speaking", || r.fake.speaking()).await;
        r.send(ManualEvent::Disconnect {
            ws: "default".into(),
        });
        until("told", || {
            r.detached.lock().unwrap().as_slice() == ["default"]
        })
        .await;
        let last = |ws: &str| {
            seen.lock()
                .unwrap()
                .iter()
                .rev()
                .find(|s| s.0 == ws)
                .cloned()
        };
        // Still said after the disconnect: observed as its own (playing, the next queued).
        until("observed gone", || {
            last("default")
                .is_some_and(|(_, playing, queued, speaking)| playing && queued == 1 && !speaking)
        })
        .await;
        // Its announcement ("Reading 2 messages."), then both.
        for n in 1..=3 {
            r.fake.finish();
            until("said", || r.fake.finished().len() == n).await;
        }
        assert_eq!(r.fake.finished()[1..], ["Asked for.", "And this."]);
        until("idle", || {
            last("default") == Some(("default".into(), false, 0, false))
        })
        .await;
        // Over: no more of it, whatever the others do.
        let count = seen.lock().unwrap().len();
        r.item("work", ctl(CtlOp::Live, Some(json!(true))));
        until("work observed", || seen.lock().unwrap().len() > count).await;
        assert!(
            seen.lock().unwrap()[count..].iter().all(|s| s.0 == "work"),
            "{:?}",
            &seen.lock().unwrap()[count..]
        );
        r.shut().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_restart_mid_message_never_repeats_it() {
        let (_d, store) = store();
        live_on(&store, "default");
        let mut r = start(&store, FakeEngine::manual());
        r.connect("default", Some("T"), 4).await;
        r.item("default", msg(5, "Five.", Origin::Live));
        until("five", || r.fake.speaking()).await;
        let fake = r.fake.clone();
        r.shut().await;
        assert_eq!(
            fake.events().last(),
            Some(&FakeEvent::Stopped("Five.".into()))
        );
        // A new speaker process: it resumes after five.
        let mut r = start(&store, FakeEngine::manual());
        let p = r.connect("default", Some("T"), 5).await;
        assert_eq!(p.watermarks.get("T"), Some(&5));
        r.shut().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_disconnect_before_the_first_message_loses_nothing() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::manual());
        r.connect("default", Some("T"), 10).await;
        r.send(ManualEvent::Disconnect {
            ws: "default".into(),
        });
        let p = r.connect("default", Some("T"), 12).await;
        assert_eq!(
            p.watermarks.get("T"),
            Some(&10),
            "resumes at the first head"
        );
        // A new orchestrator: read from its start, even after a disconnection.
        r.item("default", SpeechItem::Orchestrator { thread: "U".into() });
        until("U saved", || r.state().watermark("U") == Some(0)).await;
        r.send(ManualEvent::Disconnect {
            ws: "default".into(),
        });
        let p = r.connect("default", Some("U"), 3).await;
        assert_eq!(p.watermarks.get("U"), Some(&0));
        r.shut().await;
    }

    #[tokio::test(start_paused = true)]
    async fn of_two_requests_only_the_latest_batch_is_read_then_live_ones() {
        let (_d, store) = store();
        live_on(&store, "default");
        let mut r = start(&store, FakeEngine::timed(Duration::from_secs(1)));
        r.connect("default", Some("T"), 0).await;
        r.item("default", msg(1, "Live before.", Origin::Live));
        until("live", || r.fake.speaking()).await;
        r.item(
            "default",
            ctl(CtlOp::Replace, Some(json!({"batch": 1, "count": 2}))),
        );
        r.item("default", req(10, "First batch one.", 1));
        r.item(
            "default",
            ctl(CtlOp::Replace, Some(json!({"batch": 2, "count": 2}))),
        );
        r.item("default", req(11, "First batch two.", 1));
        r.item("default", req(20, "Second batch one.", 2));
        r.item("default", msg(30, "Live after.", Origin::Live));
        r.item("default", req(21, "Second batch two.", 2));
        until("all said", || r.fake.finished().len() >= 4).await;
        tokio::time::sleep(Duration::from_secs(10)).await;
        let spoken = r.fake.spoken();
        assert_eq!(spoken[0], "Live before.");
        // The first batch may have begun before the second replaced it.
        let rest: Vec<&str> = spoken[1..]
            .iter()
            .map(String::as_str)
            .filter(|s| !s.starts_with("First") && *s != "Reading 2 messages.")
            .collect();
        assert_eq!(
            rest,
            vec!["Second batch one.", "Second batch two.", "Live after."]
        );
        assert!(!spoken.iter().any(|s| s == "First batch two."));
        r.shut().await;
    }

    #[tokio::test(start_paused = true)]
    async fn missed_messages_are_announced_with_live_on() {
        let (_d, store) = store();
        live_on(&store, "default");
        let mut r = start(&store, FakeEngine::timed(Duration::from_secs(1)));
        r.connect("default", Some("T"), 0).await;
        r.item(
            "default",
            SpeechItem::Missed {
                thread: "T".into(),
                count: 3,
                upto: 9,
            },
        );
        until("said", || r.fake.finished().len() == 1).await;
        assert_eq!(
            r.fake.spoken(),
            vec!["3 earlier messages came while I was disconnected; they're on screen"]
        );
        assert_eq!(r.state().watermark("T"), Some(9));
        r.shut().await;
    }

    /// An announcement from the hub is said as it came, cleaned and cut to
    /// [`twr_core::speech::ANNOUNCE_MAX`]; a retract drops one still waiting.
    #[tokio::test(start_paused = true)]
    async fn announcements_are_said_and_retracted() {
        let (_d, store) = store();
        live_on(&store, "default");
        let mut r = start(&store, FakeEngine::timed(Duration::from_secs(1)));
        r.connect("default", Some("T"), 0).await;
        let announce = |key: &str, text: String| SpeechItem::Announce {
            key: key.into(),
            text,
        };
        r.item(
            "default",
            announce("api", "api\u{1b}[2J needs your permission".into()),
        );
        r.item("default", announce("web", "web failed".into()));
        r.item("default", SpeechItem::Retract { key: "web".into() });
        r.item("default", announce("docs", "d".repeat(1000)));
        until("said", || r.fake.finished().len() == 2).await;
        assert_eq!(
            r.fake.spoken(),
            vec![
                "api[2J needs your permission".to_string(),
                "d".repeat(twr_core::speech::ANNOUNCE_MAX)
            ]
        );
        assert_eq!(r.state().watermark("T"), Some(0), "no watermark moved");
        r.shut().await;
    }

    #[tokio::test(start_paused = true)]
    async fn voice_rate_and_live_are_saved_and_sent_on_the_next_attach() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::timed(Duration::from_secs(1)));
        r.connect("w1", None, 0).await;
        r.item("w1", ctl(CtlOp::Voice, Some(json!("Ava"))));
        r.item("w1", ctl(CtlOp::Rate, Some(json!(220))));
        r.item("w1", ctl(CtlOp::Live, Some(json!(true))));
        until("saved", || {
            let s = r.state();
            s.voice.as_deref() == Some("Ava") && s.rate == Some(220) && s.live("local", "w1")
        })
        .await;
        let p = r.connect("w2", None, 0).await;
        assert_eq!(p.voice.as_deref(), Some("Ava"));
        assert!(!p.live, "live is per workspace");
        r.item("w1", msg(1, "Hi.", Origin::Live));
        until("said", || r.fake.finished().len() == 1).await;
        match &r.fake.events()[0] {
            FakeEvent::Speak { prefs, .. } => {
                assert_eq!((prefs.voice.as_deref(), prefs.rate), (Some("Ava"), 220))
            }
            e => panic!("{e:?}"),
        }
        r.shut().await;
    }

    /// Voices chosen while a speaker runs (the desktop app's settings, a phone's) are read
    /// with from the next message on; a saved `/read voice` still beats the chosen `voice`.
    #[tokio::test(start_paused = true)]
    async fn voices_chosen_while_it_runs_are_heard_next() {
        let (_d, store) = store();
        live_on(&store, "w1");
        let next: Arc<Mutex<Option<Voices>>> = Arc::new(Mutex::new(Some(Voices {
            voice: Some("Ava".into()),
            voices: [("es".to_string(), "kokoro/ef_dora".to_string())].into(),
        })));
        let source = next.clone();
        let mut r = start_with(&store, FakeEngine::timed(Duration::from_millis(100)), |o| {
            o.config.voice = "Ignored".into();
            o.voices_source = Some(Arc::new(move || source.lock().unwrap().take()));
        });
        let p = r.connect("w1", None, 0).await;
        assert_eq!(p.voice.as_deref(), Some("Ava"), "the source's at start");
        r.item("w1", msg(1, "Hi.", Origin::Live));
        until("said", || r.fake.finished().len() == 1).await;
        *next.lock().unwrap() = Some(Voices {
            voice: Some("Zoe".into()),
            voices: Default::default(),
        });
        tokio::time::sleep(Duration::from_secs(2)).await;
        r.item("w1", msg(2, "Hello.", Origin::Live));
        until("said again", || r.fake.finished().len() == 2).await;
        r.item("w1", ctl(CtlOp::Voice, Some(json!("Samantha"))));
        until("saved", || r.state().voice.as_deref() == Some("Samantha")).await;
        *next.lock().unwrap() = Some(Voices {
            voice: Some("Zoe".into()),
            voices: [("en".to_string(), "kokoro/af_heart".to_string())].into(),
        });
        tokio::time::sleep(Duration::from_secs(2)).await;
        r.item("w1", msg(3, "Bye.", Origin::Live));
        until("said a third time", || r.fake.finished().len() == 3).await;
        let said: Vec<_> = r
            .fake
            .events()
            .into_iter()
            .filter_map(|e| match e {
                FakeEvent::Speak { prefs, .. } => Some((prefs.voice, prefs.voices)),
                _ => None,
            })
            .collect();
        assert_eq!(said[0].0.as_deref(), Some("Ava"));
        assert_eq!(
            said[0].1.get("es").map(String::as_str),
            Some("kokoro/ef_dora")
        );
        assert_eq!(said[1].0.as_deref(), Some("Zoe"));
        assert!(said[1].1.is_empty());
        assert_eq!(
            said[2].0.as_deref(),
            Some("Samantha"),
            "/read voice beats it"
        );
        assert_eq!(
            said[2].1.get("en").map(String::as_str),
            Some("kokoro/af_heart")
        );
        r.shut().await;
    }

    /// A speaker standing by for another one of this machine still hears its controls: a
    /// quit ends it there (the desktop app stopping it), the others wait for nothing, and one
    /// left running takes over once the other lets go.
    #[tokio::test(start_paused = true)]
    async fn a_speaker_standing_by_quits_when_told() {
        let (_d, store) = store();
        let held = store.try_own(crate::state::LOCAL_HOST).unwrap().unwrap();
        let r = start(&store, FakeEngine::manual());
        let standing = |r: &Rig| {
            r.notes
                .lock()
                .unwrap()
                .iter()
                .any(|n| n.starts_with("standing by"))
        };
        until("standing by", || standing(&r)).await;
        r.keys.send(Key::Quit).await.unwrap();
        tokio::time::timeout(Duration::from_secs(1), r.task)
            .await
            .expect("it quit while standing by")
            .unwrap()
            .unwrap();
        // It said nothing: silent.
        assert_eq!(*r.stopped.lock().unwrap(), vec![true]);

        // Other controls leave it standing by; it speaks once the other one is gone.
        let mut r = start(&store, FakeEngine::manual());
        until("standing by", || standing(&r)).await;
        for key in [Key::Pause, Key::Stop, Key::Skip, Key::Resume] {
            r.keys.send(key).await.unwrap();
        }
        tokio::time::sleep(OWNER_RETRY * 2).await;
        assert!(!r.task.is_finished());
        drop(held);
        r.connect("default", None, 0).await;
        assert!(r
            .notes
            .lock()
            .unwrap()
            .iter()
            .any(|n| n == "this speaker speaks now"));
        r.shut().await;
    }

    #[test]
    fn config_voices_reads_the_file_again_only_when_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        let source = config_voices(file.clone());
        // No file: no voices.
        assert_eq!(source(), Some(Voices::default()));
        assert_eq!(source(), None);
        std::fs::write(
            &file,
            "[orchestrator]\nautostart = false\n\n[speech]\nrate = 200\nvoice = \"Ava (Premium)\"\nvoices = { es = \"kokoro/ef_dora\" }\n",
        )
        .unwrap();
        let v = source().expect("changed");
        assert_eq!(v.voice.as_deref(), Some("Ava (Premium)"));
        assert_eq!(
            v.voices.get("es").map(String::as_str),
            Some("kokoro/ef_dora")
        );
        assert_eq!(source(), None, "unchanged");
        // A file that doesn't parse leaves the voices as they were.
        std::fs::write(&file, "[speech\nvoice = ").unwrap();
        assert_eq!(source(), None);
        std::fs::write(&file, "[speech]\nvoice = \"\"\n").unwrap();
        assert_eq!(source(), Some(Voices::default()));
    }

    /// A save that fails (the state's directory unwritable, as a full disk) keeps its changes:
    /// in effect meanwhile (the next attach says live reading is on), saved once it can be.
    #[tokio::test(start_paused = true)]
    async fn a_failed_save_keeps_its_changes() {
        use std::os::unix::fs::PermissionsExt;
        let (d, store) = store();
        let mut r = start(&store, FakeEngine::timed(Duration::from_secs(1)));
        r.connect("w1", None, 0).await;
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        r.item("w1", ctl(CtlOp::Live, Some(json!(true))));
        until("said it failed", || {
            r.notes
                .lock()
                .unwrap()
                .iter()
                .any(|n| n.contains("saving its state"))
        })
        .await;
        let p = r.connect("w1", None, 0).await;
        assert!(p.live, "in effect though not saved");
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        r.item("w1", ctl(CtlOp::Rate, Some(json!(210))));
        until("saved", || {
            let s = r.state();
            s.live("local", "w1") && s.rate == Some(210)
        })
        .await;
        r.shut().await;
    }

    /// An attach's head is saved by the link before the next attach is made: a quick
    /// reconnect carries it, whenever the speaker gets to the first attach's event.
    #[tokio::test(start_paused = true)]
    async fn a_quick_reconnect_carries_the_first_attach_head() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::timed(Duration::from_secs(1)));
        let p = r.connect("w1", Some("O"), 10).await;
        assert!(!p.watermarks.contains_key("O"));
        let p = r.connect("w1", Some("O"), 12).await;
        assert_eq!(
            p.watermarks.get("O"),
            Some(&10),
            "from the first head, not the second"
        );
        r.item(
            "w1",
            SpeechItem::Orchestrator {
                thread: "O2".into(),
            },
        );
        let p = r.connect("w1", Some("O2"), 5).await;
        assert_eq!(
            p.watermarks.get("O2"),
            Some(&0),
            "a new orchestrator from its start"
        );
        r.shut().await;
    }

    /// An attach reads the state file afresh: what another speaker of this device saved
    /// meanwhile (it read on, live reading was switched on) is what the hub gets, and live
    /// reading follows it.
    #[tokio::test(start_paused = true)]
    async fn an_attach_reads_what_another_speaker_saved() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::timed(Duration::from_secs(1)));
        let p = r.connect("w1", None, 0).await;
        assert!(!p.live);
        // The other speaker, through the same file.
        store
            .update(|s| {
                s.live.insert(live_key("local", "w1"), true);
                s.set_watermark("t1", 41);
                s.voice = Some("Zoe".into());
                s.rate = Some(240);
            })
            .unwrap();
        let p = r.connect("w1", None, 0).await;
        assert!(p.live);
        assert_eq!(p.watermarks.get("t1"), Some(&41));
        assert_eq!(p.voice.as_deref(), Some("Zoe"));
        r.item("w1", msg(42, "Read now.", Origin::Live));
        until("said", || r.fake.finished().len() == 1).await;
        match &r.fake.events()[0] {
            FakeEvent::Speak { prefs, .. } => {
                assert_eq!((prefs.voice.as_deref(), prefs.rate), (Some("Zoe"), 240))
            }
            e => panic!("{e:?}"),
        }
        r.shut().await;
    }

    #[tokio::test(start_paused = true)]
    async fn each_hub_hears_only_what_it_plays_and_several_live_are_named() {
        let (_d, store) = store();
        live_on(&store, "a");
        live_on(&store, "b");
        let mut r = start(&store, FakeEngine::manual());
        r.connect("a", None, 0).await;
        r.connect("b", None, 0).await;
        r.item("a", msg(1, "From a.", Origin::Live));
        until("speaking", || r.fake.speaking()).await;
        assert_eq!(r.fake.spoken(), vec!["a:"]);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let (mut a, mut b) = (None, None);
        while let Ok((ws, s)) = r.hub.states.try_recv() {
            match ws.as_str() {
                "a" => a = Some(s),
                _ => b = Some(s),
            }
        }
        assert_eq!(a.unwrap().playing.map(|p| p.seq), Some(1));
        let b = b.unwrap();
        assert_eq!((b.playing, b.live), (None, true));
        r.shut().await;
    }

    /// A voice or rate no hub would send (too long, a control character, out of range) is
    /// neither used nor saved; a good one is.
    #[tokio::test(start_paused = true)]
    async fn a_bad_voice_or_rate_from_a_hub_is_ignored() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::timed(Duration::from_secs(1)));
        r.connect("w", None, 0).await;
        r.item("w", ctl(CtlOp::Voice, Some(json!("v".repeat(129)))));
        r.item("w", ctl(CtlOp::Voice, Some(json!("Ava\u{1b}[31m"))));
        r.item("w", ctl(CtlOp::Rate, Some(json!(79))));
        r.item("w", ctl(CtlOp::Rate, Some(json!(9000))));
        r.item("w", ctl(CtlOp::Rate, Some(json!(250))));
        until("the good rate saved", || r.state().rate == Some(250)).await;
        let s = r.state();
        assert_eq!(s.voice, None);
        let p = r.connect("w", None, 0).await;
        assert_eq!(p.voice, None);
        r.shut().await;
    }

    /// `--voice` (or a TUI's voice) a hub would refuse at every attach, or a rate out of
    /// range, is refused at start.
    #[tokio::test(start_paused = true)]
    async fn a_bad_voice_or_rate_is_refused_at_start() {
        let (_d, store) = store();
        let notes = Arc::new(Mutex::new(Vec::new()));
        for (voice, rate) in [
            (Some("v".repeat(129)), None),
            (Some("a\nb".into()), None),
            (None, Some(50)),
        ] {
            let (link, _hub) = manual();
            let (engine, _) = FakeEngine::manual();
            let o = SpeakerOpts {
                voice,
                rate,
                ..opts(&store, &notes)
            };
            let e = run(o, LinkSpec::Manual(link), Box::new(engine), None, async {})
                .await
                .unwrap_err();
            assert!(e.to_string().starts_with("speaker "), "{e}");
        }
    }

    /// A message longer than a hub sends is cut there, and said to be cut short.
    #[tokio::test(start_paused = true)]
    async fn a_message_longer_than_a_hub_sends_is_cut_short() {
        let (_d, store) = store();
        live_on(&store, "default");
        let mut r = start(&store, FakeEngine::timed(Duration::from_millis(1)));
        r.connect("default", None, 0).await;
        let text = "Word é. ".repeat(TEXT_MAX / 8 + 100);
        r.item("default", msg(1, &text, Origin::Live));
        until("cut short", || {
            r.fake
                .finished()
                .last()
                .is_some_and(|l| l == "message cut short; the rest is on screen.")
        })
        .await;
        let said: usize = r.fake.spoken().iter().map(String::len).sum();
        assert!(said < TEXT_MAX + 1000, "{said}");
        r.shut().await;
    }

    /// A batch some of whose messages never come (a newer hub's, which this speaker can't
    /// read) holds live reading for a few seconds only.
    #[tokio::test(start_paused = true)]
    async fn a_batch_missing_messages_holds_live_reading_only_a_while() {
        let (_d, store) = store();
        live_on(&store, "default");
        let mut r = start(&store, FakeEngine::timed(Duration::from_millis(100)));
        r.connect("default", Some("T"), 0).await;
        r.item(
            "default",
            ctl(CtlOp::Replace, Some(json!({"batch": 1, "count": 2}))),
        );
        r.item("default", req(10, "Asked for.", 1));
        r.item("default", msg(30, "Live after.", Origin::Live));
        until("asked for", || {
            r.fake.finished().contains(&"Asked for.".to_string())
        })
        .await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(
            !r.fake.spoken().contains(&"Live after.".to_string()),
            "held"
        );
        until("live after", || {
            r.fake.finished().contains(&"Live after.".to_string())
        })
        .await;
        r.shut().await;
    }

    /// What a round changed is saved before the engine is waited on: a speaker aborted while
    /// the engine silences itself (the TUI's, on quit) has saved it already.
    #[tokio::test(start_paused = true)]
    async fn changes_are_saved_before_the_engine_is_waited_on() {
        let (_d, store) = store();
        live_on(&store, "default");
        let (engine, fake) = FakeEngine::manual();
        let mut r = start(
            &store,
            (engine.with_slow_stop(Duration::from_secs(60)), fake),
        );
        r.connect("default", Some("T"), 0).await;
        r.item("default", msg(1, "One.", Origin::Live));
        until("speaking", || r.fake.speaking()).await;
        r.item("default", msg(2, "Two.", Origin::Live));
        // Live off: the chunk stops, and the engine takes a minute to go quiet.
        r.item("default", ctl(CtlOp::Live, Some(json!(false))));
        until("stopped", || !r.fake.speaking()).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let s = r.state();
        assert!(!s.live("local", "default"), "live off saved");
        assert_eq!(s.watermark("T"), Some(2), "two, dropped, saved as handled");
        r.task.abort();
    }

    /// A message that starts after a skip counts as read only once the engine says it: while
    /// the engine still goes quiet (a slow `spd-say -C`), a speaker ended would read it again.
    #[tokio::test(start_paused = true)]
    async fn a_start_is_saved_once_the_engine_says_it() {
        let (_d, store) = store();
        live_on(&store, "default");
        let (engine, fake) = FakeEngine::manual();
        let mut r = start(
            &store,
            (engine.with_slow_stop(Duration::from_secs(60)), fake),
        );
        r.connect("default", Some("T"), 0).await;
        r.item("default", msg(1, "One.", Origin::Live));
        until("speaking", || r.fake.speaking()).await;
        r.item("default", msg(2, "Two.", Origin::Live));
        tokio::time::sleep(Duration::from_secs(1)).await;
        r.keys.send(Key::Skip).await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(
            r.state().watermark("T"),
            Some(1),
            "two not saved while the engine stops"
        );
        tokio::time::sleep(Duration::from_secs(60)).await;
        until("two said", || r.fake.speaking()).await;
        until("two saved", || r.state().watermark("T") == Some(2)).await;
        r.task.abort();
    }

    /// The attached hook hears of each attach, a reconnect's too, with the device's id and
    /// the hub's id of that registration (none from an older hub): a program driving the
    /// speaker knows when a request may name it, and aims it at this registration alone.
    #[tokio::test(start_paused = true)]
    async fn the_attached_hook_hears_each_attach() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::timed(Duration::from_secs(1)));
        r.connect_as("w1", None, 0, Some("a1")).await;
        let device = r.state().device;
        until("told", || r.attached.lock().unwrap().len() == 1).await;
        r.send(ManualEvent::Disconnect { ws: "w1".into() });
        r.connect_as("w1", None, 0, Some("a2")).await;
        until("told again", || r.attached.lock().unwrap().len() == 2).await;
        r.send(ManualEvent::Disconnect { ws: "w1".into() });
        r.connect("w1", None, 0).await;
        until("told by an older hub", || {
            r.attached.lock().unwrap().len() == 3
        })
        .await;
        let told = |a: Option<&str>| ("w1".to_string(), device.clone(), a.map(str::to_string));
        assert_eq!(
            *r.attached.lock().unwrap(),
            vec![told(Some("a1")), told(Some("a2")), told(None)]
        );
        r.shut().await;
    }

    /// A follow's parts are said as they come, live off or on: the first words with their
    /// first chunk cut at a clause, the later ones as they are.
    #[tokio::test(start_paused = true)]
    async fn a_follow_is_said_part_by_part() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::timed(Duration::from_millis(100)));
        r.connect("default", Some("T"), 0).await;
        r.item(
            "default",
            SpeechItem::Follow {
                thread: "T".into(),
                turn: 1,
                batch: 1,
            },
        );
        let part = |text: &str, end: bool| SpeechItem::Part {
            batch: 1,
            n: 0,
            seq: 4,
            text: text.into(),
            end,
            truncated: false,
            drop: false,
        };
        let first = "Revisé el módulo de pagos que mencionaste ayer por la tarde, y encontré dos errores en la validación. ";
        r.item("default", part(first, false));
        until("first words", || r.fake.finished().len() == 2).await;
        assert_eq!(
            r.fake.spoken(),
            vec![
                "Revisé el módulo de pagos que mencionaste ayer por la tarde,",
                "y encontré dos errores en la validación."
            ]
        );
        let later = "Ya corregí los dos errores de validación que encontré, y agregué pruebas para cada uno de ellos. ";
        r.item("default", part(later, false));
        r.item("default", part("**Listo.**", true));
        until("all", || r.fake.finished().len() == 4).await;
        assert_eq!(&r.fake.spoken()[2..], [later.trim(), "Listo."]);
        assert_eq!(
            r.state().watermark("T"),
            Some(0),
            "a request's: no watermark"
        );
        r.shut().await;
    }

    /// The hub (and `--control stdio`) hears `following` from the follow's start until its
    /// end was said, also between two of its messages while nothing plays.
    #[tokio::test(start_paused = true)]
    async fn a_follow_is_reported_until_it_ends() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::timed(Duration::from_millis(100)));
        r.connect("default", Some("T"), 0).await;
        let latest = |r: &mut Rig| {
            let mut last = None;
            while let Ok((_, s)) = r.hub.states.try_recv() {
                last = Some(s);
            }
            last
        };
        r.item(
            "default",
            SpeechItem::Follow {
                thread: "T".into(),
                turn: 1,
                batch: 1,
            },
        );
        let part = |n: u32, text: &str| SpeechItem::Part {
            batch: 1,
            n,
            seq: 4 + u64::from(n),
            text: text.into(),
            end: true,
            truncated: false,
            drop: false,
        };
        r.item("default", part(0, "One."));
        until("said", || r.fake.finished().len() == 1).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let between = latest(&mut r).expect("a state");
        assert!(between.playing.is_none(), "{between:?}");
        assert!(between.following, "between its messages: {between:?}");
        r.item("default", part(1, "Two."));
        r.item("default", SpeechItem::FollowEnd { batch: 1 });
        until("all said", || r.fake.finished().len() == 2).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let after = latest(&mut r).expect("a state");
        assert!(!after.following && after.playing.is_none(), "{after:?}");
        r.shut().await;
    }

    /// Stopped on the speaker itself (`s`, `stop` on its control input) during a follow, the
    /// hub hears which follow (`stopped_follow`), to send nothing more of it; a stop with no
    /// follow under way, or of one over, tells it nothing new.
    #[tokio::test(start_paused = true)]
    async fn a_follow_stopped_here_is_told_to_its_hub() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::timed(Duration::from_millis(100)));
        r.connect("default", Some("T"), 0).await;
        let latest = |r: &mut Rig| {
            let mut last = None;
            while let Ok((_, s)) = r.hub.states.try_recv() {
                last = Some(s);
            }
            last
        };
        r.keys.send(Key::Stop).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(latest(&mut r).and_then(|s| s.stopped_follow), None);
        let follow = |batch: u64| SpeechItem::Follow {
            thread: "T".into(),
            turn: batch,
            batch,
        };
        r.item("default", follow(3));
        until("following", || latest(&mut r).is_some_and(|s| s.following)).await;
        r.keys.send(Key::Stop).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let s = latest(&mut r).expect("a state");
        assert_eq!((s.following, s.stopped_follow), (false, Some(3)), "{s:?}");
        // One whose end came: nothing new to tell.
        r.item("default", follow(4));
        r.item("default", SpeechItem::FollowEnd { batch: 4 });
        tokio::time::sleep(Duration::from_millis(100)).await;
        r.keys.send(Key::Stop).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let s = latest(&mut r).unwrap_or(s);
        assert_eq!(s.stopped_follow, Some(3), "{s:?}");
        r.shut().await;
    }

    /// A follow of one hub's replaced by another hub's request on the same speaker: the first
    /// hub hears which follow (`stopped_follow`), to stop following it; the other hears
    /// nothing of it.
    #[tokio::test(start_paused = true)]
    async fn a_follow_replaced_by_another_hub_is_told_to_its_hub() {
        let (_d, store) = store();
        let mut r = start(&store, FakeEngine::timed(Duration::from_millis(100)));
        r.connect("a", Some("T"), 0).await;
        r.connect("b", Some("T"), 0).await;
        let mut last: std::collections::BTreeMap<String, SpeechStateParams> = Default::default();
        let mut latest = |r: &mut Rig| {
            while let Ok((ws, s)) = r.hub.states.try_recv() {
                last.insert(ws, s);
            }
            last.clone()
        };
        r.item(
            "a",
            SpeechItem::Follow {
                thread: "T".into(),
                turn: 1,
                batch: 3,
            },
        );
        until("following", || {
            latest(&mut r).get("a").is_some_and(|s| s.following)
        })
        .await;
        r.item(
            "b",
            ctl(CtlOp::Replace, Some(json!({"batch": 1, "count": 1}))),
        );
        r.item("b", req(1, "hello", 1));
        until("a told", || {
            latest(&mut r)
                .get("a")
                .is_some_and(|s| s.stopped_follow == Some(3))
        })
        .await;
        let states = latest(&mut r);
        assert!(!states["a"].following, "{states:?}");
        assert_eq!(states.get("b").and_then(|s| s.stopped_follow), None);
        r.shut().await;
    }

    #[tokio::test(start_paused = true)]
    async fn keys_stop_and_quit() {
        let (_d, store) = store();
        live_on(&store, "default");
        let mut r = start(&store, FakeEngine::manual());
        r.connect("default", None, 0).await;
        r.item("default", msg(1, "One.", Origin::Live));
        r.item("default", msg(2, "Two.", Origin::Live));
        until("speaking", || r.fake.speaking()).await;
        r.keys.send(Key::Stop).await.unwrap();
        until("stopped", || !r.fake.speaking()).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(r.fake.spoken(), vec!["One."]);
        r.keys.send(Key::Quit).await.unwrap();
        r.task.await.unwrap().unwrap();
        assert!(r
            .notes
            .lock()
            .unwrap()
            .iter()
            .any(|n| n.contains("connected")));
    }

    /// A quit runs the engine's stop for what it may still play, and tells the stopped hook
    /// whether it is silent: false when the stop failed (`spd-say -C` failed), true after a
    /// stop that worked, or with nothing said since the engine was last known silent.
    #[tokio::test(start_paused = true)]
    async fn a_quit_tells_whether_its_engine_is_silent() {
        let (_d, store) = store();
        live_on(&store, "default");
        // Quit mid-chunk, its stop failing.
        let (engine, fake) = FakeEngine::manual();
        let mut r = start(
            &store,
            (engine.with_failing_stop("spd-say -C failed"), fake),
        );
        r.connect("default", None, 0).await;
        r.item("default", msg(1, "One.", Origin::Live));
        until("speaking", || r.fake.speaking()).await;
        r.keys.send(Key::Quit).await.unwrap();
        let (stopped, notes) = (r.stopped.clone(), r.notes.clone());
        r.task.await.unwrap().unwrap();
        assert_eq!(*stopped.lock().unwrap(), vec![false]);
        assert!(notes
            .lock()
            .unwrap()
            .iter()
            .any(|n| n.contains("may still be speaking") && n.contains("spd-say -C failed")));

        // A stop that failed earlier (`s`) is tried again at the quit, nothing playing then.
        let (engine, fake) = FakeEngine::manual();
        let mut r = start(
            &store,
            (engine.with_failing_stop("spd-say -C failed"), fake),
        );
        r.connect("default", None, 0).await;
        r.item("default", msg(2, "Two.", Origin::Live));
        until("speaking", || r.fake.speaking()).await;
        r.keys.send(Key::Stop).await.unwrap();
        until("stopped", || !r.fake.speaking()).await;
        let stopped = r.stopped.clone();
        r.shut().await;
        assert_eq!(*stopped.lock().unwrap(), vec![false]);

        // Its stop works: silent.
        let mut r = start(&store, FakeEngine::manual());
        r.connect("default", None, 0).await;
        r.item("default", msg(3, "Three.", Origin::Live));
        until("speaking", || r.fake.speaking()).await;
        let stopped = r.stopped.clone();
        r.shut().await;
        assert_eq!(*stopped.lock().unwrap(), vec![true]);

        // Said to its end, then quit: nothing to stop, silent (a failing stop is not run).
        let (engine, fake) = FakeEngine::manual();
        let mut r = start(
            &store,
            (engine.with_failing_stop("spd-say -C failed"), fake),
        );
        r.connect("default", None, 0).await;
        r.item("default", msg(4, "Four.", Origin::Live));
        until("speaking", || r.fake.speaking()).await;
        r.fake.finish();
        until("finished", || r.fake.finished().len() == 1).await;
        let stopped = r.stopped.clone();
        r.shut().await;
        assert_eq!(*stopped.lock().unwrap(), vec![true]);

        // A stop that does not finish in time: not silent.
        let (engine, fake) = FakeEngine::manual();
        let mut r = start(
            &store,
            (engine.with_slow_stop(Duration::from_secs(10)), fake),
        );
        r.connect("default", None, 0).await;
        r.item("default", msg(5, "Five.", Origin::Live));
        until("speaking", || r.fake.speaking()).await;
        let stopped = r.stopped.clone();
        r.shut().await;
        assert_eq!(*stopped.lock().unwrap(), vec![false]);
    }
}

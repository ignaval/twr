//! Engines: what turns an utterance into sound.
//!
//! Every engine says one utterance (a chunk of at most `twr_core::speech::CHUNK_MAX`
//! characters) at a time: [`Engine::speak`] returns a future that ends when it was said.
//! Dropping that future stops the voice at once; [`Engine::after_stop`] then waits until what
//! it stopped is gone and silences anything the engine keeps on its own (speech-dispatcher's
//! queue), and says whether it could; [`Engine::settled`] only waits. An engine that can pause
//! in place says so from [`Engine::pause`]; for the others the player stops the chunk and says
//! it again on resume.
//!
//! The programs (`say`, `spd-say`, `[speech] command`) are run without a shell, with fixed
//! arguments: the text goes to their stdin, never into an argument, so a message can't name an
//! option or a file. Each is started by a guard of its own (`twr speech guard`,
//! [`crate::guard`]), its parent, in a process group of the program's own, which the guard
//! kills whole when the chunk is stopped and once the program ended (what it left running in
//! the background too), and waits for until it is empty; a stop or quit says the engine is
//! silent only once every guard said so. The guard does the same if this process ends first,
//! even killed (SIGKILL): no voice outlives its speaker. Nothing else signals a process: a
//! speaker tells its guards to stop. They never get this process's stdout or stderr. (AVSpeech
//! and twr's own voices play in this process, and stop with it.)

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::future::Future;
use std::io::{Read as _, Write as _};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use twr_core::config::{SpeechConfig, SpeechEngine};

use crate::guard;

/// The future of one utterance ([`Engine::speak`]): `Ok` once it was said.
pub type SpeakFuture = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;

/// The future of a stop ([`Engine::after_stop`]): `Ok` once the engine is silent, an error
/// when that could not be confirmed (`spd-say -C` missing, failed or too slow).
pub type StopFuture = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;

/// How the voice speaks.
#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    /// The engine's voice; `None`: its default.
    pub voice: Option<String>,
    /// A voice per language (`[speech] voices`): the player gives an engine the one of the
    /// chunk's language as `voice` ([`Prefs::for_language`]).
    pub voices: BTreeMap<String, String>,
    /// The language of the message the chunk is of, when known
    /// ([`twr_core::speech::language`]): a voice that reads several reads it so.
    pub lang: Option<String>,
    /// Words per minute; 0: the engine's default.
    pub rate: u32,
    /// Volume, 0.0 to 1.0, where the engine has one.
    pub volume: f32,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            voice: None,
            voices: BTreeMap::new(),
            lang: None,
            rate: 0,
            volume: 1.0,
        }
    }
}

impl Prefs {
    /// These prefs for a chunk in `lang`: its voice that language's (`voices`), else
    /// `voice`.
    pub fn for_language(&self, lang: Option<&str>) -> Prefs {
        let mut p = self.clone();
        p.lang = lang.map(str::to_string);
        if let Some(v) = lang.and_then(|l| self.voices.get(l)) {
            p.voice = Some(v.clone());
        }
        p
    }
}

/// Something that speaks (see the module documentation).
pub trait Engine: Send {
    /// Its name, as a speaker reports it (`say`, `spd`, `command`, `avspeech`, `fake`).
    fn name(&self) -> &str;

    /// Says `chunk` with `prefs`. The future ends once it was said, or with an error (the
    /// program missing, failing, killed by someone else). Dropping it stops the voice now.
    fn speak(&mut self, chunk: &str, prefs: &Prefs) -> SpeakFuture;

    /// Pauses what it says, in place; whether it could (false: the player stops the chunk and
    /// says it again on resume).
    fn pause(&mut self) -> bool {
        false
    }

    /// Goes on after [`Engine::pause`]; whether it could.
    fn resume(&mut self) -> bool {
        false
    }

    /// After a [`Engine::speak`] future was dropped before it ended (or failed): silences
    /// what the engine keeps speaking by itself; an error when it could not confirm that.
    /// Awaited before the next chunk starts, and as a speaker quits. By default, what
    /// [`Engine::settled`] does: a program's engine has nothing beyond its programs.
    fn after_stop(&mut self) -> StopFuture {
        self.settled()
    }

    /// Waits (a moment at most) until the guard of every utterance this process ended or
    /// stopped said whether its program is gone, its process group empty: an error when one
    /// has not said yet, or one ever said it is not (it may still be speaking). Awaited as a
    /// speaker quits, also when its last chunk was said to its end (its group was killed
    /// then, and may not be empty yet). Nothing to wait for with an engine that plays in this
    /// process.
    fn settled(&mut self) -> StopFuture {
        Box::pin(settle(SETTLE_TIMEOUT))
    }

    /// Whether something it said may still be playing although the player saw its last chunk
    /// end, or its last stop confirmed: an engine made of others (`auto`: the system's and
    /// twr's voices) whose other one's stop was not confirmed. [`Engine::after_stop`] then
    /// stops that one too. False by default: one engine's chunk said to its end, or its stop
    /// confirmed, leaves nothing of it.
    fn unconfirmed(&self) -> bool {
        false
    }

    /// The chunk the player says after the one being said, with its prefs: an engine that
    /// takes time to make speech may start on it now. Nothing by default.
    fn prepare(&mut self, _next: &str, _prefs: &Prefs) {}
}

/// The engine `[speech]` names (`engine` overrides `cfg.engine`): `auto` is `say` on macOS and
/// `spd` on Linux when `spd-say` is installed, and twr's own engine for its voices
/// (`<model>/<voice>`, installed under `data_dir`: [`crate::neural::AutoEngine`]). Fails when
/// there is none, or its program is not there.
pub fn from_config(
    cfg: &SpeechConfig,
    engine: Option<SpeechEngine>,
    data_dir: &Path,
) -> anyhow::Result<Box<dyn Engine>> {
    let path = std::env::var_os("PATH");
    let engine = engine.unwrap_or(cfg.engine);
    let kind = resolve(engine, &cfg.command, std::env::consts::OS, path.as_deref());
    #[cfg(not(feature = "neural"))]
    let _ = data_dir;
    #[cfg(feature = "neural")]
    if engine == SpeechEngine::Auto {
        let neural = crate::neural::neural_engine(data_dir, &cfg.espeak, path.as_deref());
        let system: Option<Box<dyn Engine>> = match kind {
            Ok(Kind::Say(p)) => Some(Box::new(SayEngine::with_program(p))),
            Ok(Kind::Spd(p)) => Some(Box::new(SpdEngine::with_program(p))),
            _ => None,
        };
        if system.is_none() && !crate::neural::any_installed(data_dir) {
            bail!(NO_ENGINE);
        }
        return Ok(Box::new(crate::neural::AutoEngine::new(system, neural)));
    }
    Ok(match kind? {
        Kind::Say(p) => Box::new(SayEngine::with_program(p)),
        Kind::Spd(p) => Box::new(SpdEngine::with_program(p)),
        Kind::Command(argv) => Box::new(CommandEngine::new(argv)?),
        Kind::AvSpeech => avspeech()?,
    })
}

/// Whether `[speech]` names an engine this machine has ([`from_config`] would make one): for
/// `auto`, the system's or one of twr's voices installed under `data_dir`.
pub fn engine_available(cfg: &SpeechConfig, data_dir: &Path) -> bool {
    resolve(
        cfg.engine,
        &cfg.command,
        std::env::consts::OS,
        std::env::var_os("PATH").as_deref(),
    )
    .is_ok()
        || neural_available(cfg, data_dir)
}

#[cfg(feature = "neural")]
fn neural_available(cfg: &SpeechConfig, data_dir: &Path) -> bool {
    cfg.engine == SpeechEngine::Auto && crate::neural::any_installed(data_dir)
}

#[cfg(not(feature = "neural"))]
fn neural_available(_cfg: &SpeechConfig, _data_dir: &Path) -> bool {
    false
}

/// Says `text` with `voice` now (`twr voices try`) through `engine`, as a speaker would: in
/// utterances, the next one told to the engine while one plays, the language told from
/// `text`.
pub async fn try_voice(engine: &mut dyn Engine, voice: &str, text: &str) -> anyhow::Result<()> {
    if text.trim().is_empty() {
        bail!("nothing to say");
    }
    let prefs = Prefs {
        voice: Some(voice.to_string()),
        lang: twr_core::speech::language(text).map(str::to_string),
        ..Prefs::default()
    };
    let mut chunks: std::collections::VecDeque<String> =
        twr_core::speech::utterances(text, &Default::default()).into();
    while let Some(chunk) = chunks.pop_front() {
        let speak = engine.speak(&chunk, &prefs);
        if let Some(next) = chunks.front() {
            engine.prepare(next, &prefs);
        }
        speak.await?;
    }
    // The device's own buffer, which a process that exits now would cut.
    tokio::time::sleep(Duration::from_millis(200)).await;
    Ok(())
}

/// The error of `auto` on a machine with no engine.
pub const NO_ENGINE: &str = "no speech engine: install a voice (`twr voices list`), install \
                             speech-dispatcher, or set [speech] engine";

/// An engine chosen, with its program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// `say`, at this path.
    Say(PathBuf),
    /// `spd-say`, at this path.
    Spd(PathBuf),
    /// `[speech] command`.
    Command(Vec<String>),
    /// AVSpeechSynthesizer.
    AvSpeech,
}

/// The engine `engine` means on `os` (`std::env::consts::OS`) with `path` (`$PATH`), and
/// `command` (`[speech] command`).
pub fn resolve(
    engine: SpeechEngine,
    command: &[String],
    os: &str,
    path: Option<&OsStr>,
) -> anyhow::Result<Kind> {
    let found = |name: &str| {
        which(name, path).ok_or_else(|| anyhow!("speech engine: {name} not found on PATH"))
    };
    match engine {
        SpeechEngine::Auto => match os {
            "macos" => Ok(Kind::Say(found("say")?)),
            "linux" => which("spd-say", path)
                .map(Kind::Spd)
                .ok_or_else(|| anyhow!(NO_ENGINE)),
            _ => bail!(NO_ENGINE),
        },
        SpeechEngine::Say => Ok(Kind::Say(found("say")?)),
        SpeechEngine::Spd => Ok(Kind::Spd(found("spd-say")?)),
        SpeechEngine::Avspeech if os == "macos" => Ok(Kind::AvSpeech),
        SpeechEngine::Avspeech => bail!("speech engine: avspeech needs macOS"),
        SpeechEngine::Command => {
            let Some(program) = command.first().filter(|p| !p.trim().is_empty()) else {
                bail!("speech.command: engine = \"command\" needs a program to run");
            };
            found(program)?;
            Ok(Kind::Command(command.to_vec()))
        }
    }
}

/// Where `name` is: itself when it names a path (has a `/`), else the first executable file
/// of that name in a directory of `path`.
pub fn which(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let runnable = |p: &Path| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if name.contains('/') {
        let p = PathBuf::from(name);
        return runnable(&p).then_some(p);
    }
    std::env::split_paths(path?)
        .filter(|d| !d.as_os_str().is_empty())
        .map(|d| d.join(name))
        .find(|p| runnable(p))
}

// ---------------------------------------------------------------------------------------------
// Tracking: which programs of a speaker's utterances are still there
// ---------------------------------------------------------------------------------------------

/// The directory of a speaker's tracked utterances, `<data dir>/speech-live/<instance>`
/// ([`track`]): one `<random>.lock` file per utterance. Only the utterance's guard
/// ([`crate::guard`], the parent of its program) holds the file locked (`flock`, exclusive),
/// for as long as it lives: the program and whatever it starts never get the lock, so a daemon
/// one of them starts (speech-dispatcher's) can't keep it. It is a log of records, one line
/// each, beginning with the speaker's engine name. Records are only appended, of which the last whole line counts ([`guard::last_record`]: a write
/// that failed midway leaves a line cut short, which counts for nothing): `new` (the speaker
/// made it, [`Live::create`]: a file under that name never is without it), `started` (its
/// guard wrote it, whole, before it started the program: one it could not write it in starts
/// nothing), then its `pgid` once spawned, and, as the guard ends, `confirmed` (the group
/// was seen empty and any dispatcher cancel succeeded) or `unconfirmed`. Whoever looks at
/// a file ([`look`]) takes a shared lock and reads it, so two readers never take each other
/// for its guard:
///
/// - held (its guard lives, or its speaker is making it): not over yet;
/// - free and `new`: no guard started a program for it (nothing was played): removed;
/// - free and `confirmed`: over: removed;
/// - free and anything else (`unconfirmed`, `started` from a guard that died before it could
///   say or could not write its outcome, or what can't be read as a record at all, empty
///   included): not confirmed, however old, and kept (at most [`MAX_UNCONFIRMED`] of them,
///   the oldest replaced by an overflow marker: [`cap_dir`]). Up to [`MAX_RECOVERABLE`]
///   recovery candidates are kept separately. [`silence_engine_of`] can recheck a
///   recorded process group and recover the entry once it is gone and any dispatcher
///   cancel succeeds.
///
/// A speaker makes an entry as `<random>.new` and renames it once it holds `new` and is
/// locked; one left under that name (its speaker died meanwhile) never went to a guard, and is
/// removed once free ([`remove_strays`]).
pub fn live_dir(data_dir: &Path, instance: &str) -> PathBuf {
    data_dir.join("speech-live").join(instance)
}

/// Whether `s` is a speaker instance id ([`track`]): 32 lowercase hex digits.
pub fn valid_instance(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// This process's instance id ([`track`]).
static INSTANCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The tracking directory of this process's utterances, once [`track`] set it.
static TRACKED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The guards of the programs this process stopped (or saw end) whose outcome is not known
/// yet: waited for by [`settle`], checked again by each start.
static DYING: Mutex<Vec<Dying>> = Mutex::new(Vec::new());

/// Unconfirmed utterances in this process. Dispatcher utterances with recorded groups can
/// be cleared by a later successful cancel for the same dispatcher program.
static UNCONFIRMED: Mutex<Unconfirmed> = Mutex::new(Unconfirmed {
    unresolved: 0,
    dispatchers: Vec::new(),
});

struct Unconfirmed {
    unresolved: usize,
    dispatchers: Vec<Arc<DispatcherUtterance>>,
}

impl Unconfirmed {
    fn remember(&mut self, dispatcher: Option<DispatcherUtterance>) {
        if let Some(dispatcher) = dispatcher {
            if self.dispatchers.len() == MAX_UNCONFIRMED {
                self.dispatchers.remove(0);
                self.unresolved = self.unresolved.saturating_add(1);
            }
            self.dispatchers.push(Arc::new(dispatcher));
        } else {
            self.unresolved = self.unresolved.saturating_add(1);
        }
    }

    fn count(&self) -> usize {
        self.unresolved.saturating_add(self.dispatchers.len())
    }
}

struct DispatcherUtterance {
    program: PathBuf,
    pgid: libc::pid_t,
    entry: Option<PathBuf>,
}

/// Most unconfirmed entries kept in a speaker's directory ([`cap_dir`]).
const MAX_UNCONFIRMED: usize = 16;

/// Marks lost evidence. The records have been discarded, so silence cannot establish
/// that their utterances are gone and never removes this marker.
const OVERFLOW: &str = "overflow";

/// Most other inactive speakers for which startup keeps directories.
const MAX_SPEAKERS: usize = 32;

/// Recovery candidates have their own quota so they survive ordinary record cleanup.
const MAX_RECOVERABLE: usize = MAX_UNCONFIRMED;

/// One bounded file for pruned directories, with one 32-byte speaker id per line.
/// A generation header covers speakers without proof that they started after it.
const DISCARDED_SPEAKERS: &str = "discarded-speakers";
const MAX_DISCARDED_BYTES: usize = 33 * 4096;
const GENERATION_PREFIX: &str = "* ";
const GENERATION_LINE_BYTES: usize = 35;
const ALL_SPEAKERS_DISCARDED: &str = "*\n";
/// Written only for a fresh instance, before it can start any tracked utterance.
const SPEAKER_GENERATION: &str = "generation";

/// From now on, tracks the programs of every utterance this process runs (`say`, `spd-say`,
/// `[speech] command`) in [`live_dir`] of `data_dir`, and returns this process's instance id
/// (random, the same on every call). A speaker calls it as it starts and names the id (`twr
/// speak --control stdio`'s first line), so that once it is gone `twr speech silence
/// --speaker <id>` can make sure none of them is left before it cancels the engine. An
/// utterance that can't be tracked there is not played (its error says why). Of what other
/// speakers left there, what is over is removed, and what is not confirmed is kept, within
/// [`MAX_UNCONFIRMED`] unresolved records and [`MAX_RECOVERABLE`] recovery candidates per
/// speaker, and [`MAX_SPEAKERS`] other inactive speakers' directories. Discarded
/// evidence is recorded in the directory or in its parent's loss file.
pub fn track(data_dir: &Path) -> &'static str {
    let mut initialized = false;
    let id = INSTANCE.get_or_init(|| {
        initialized = true;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let dir = live_dir(data_dir, &id);
        if let Some(parent) = dir.parent() {
            sweep(parent, &dir);
            // Failure to establish proof only widens coverage. In particular, never
            // stamp a directory on a later track() call with this same instance ID.
            let _ = mark_speaker_generation(parent, &dir);
        }
        id
    });
    let dir = live_dir(data_dir, id);
    if let Some(parent) = dir.parent().filter(|_| !initialized) {
        sweep(parent, &dir);
    }
    *TRACKED.lock().unwrap_or_else(|p| p.into_inner()) = Some(dir);
    id
}

fn tracked() -> Option<PathBuf> {
    TRACKED.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// [`track`]'s cleanup of the speakers' directories in `parent` but `own`. What can't be read
/// is left as it is: nothing is removed for a scan that failed.
fn sweep(parent: &Path, own: &Path) {
    let Ok(all) = read_names(parent) else {
        return;
    };
    let mut kept = Vec::new();
    for other in all.into_iter().filter(|p| p != own) {
        let Ok(names) = read_names(&other) else {
            continue;
        };
        // Capture the age before cleanup can change the directory mtime.
        let age = std::fs::metadata(&other).and_then(|m| m.modified());
        remove_strays(&names);
        let cap = cap_entries(&other, entries(&names).iter(), true);
        if std::fs::remove_dir(&other).is_err()
            && speaker_id(&other).is_some()
            && names.iter().all(|p| {
                p.file_name() == Some(OsStr::new(OVERFLOW))
                    || p.file_name() == Some(OsStr::new(SPEAKER_GENERATION))
                    || p.extension() == Some(OsStr::new("lock"))
                    || !p.exists()
            })
        {
            if let (Ok((false, recoverable)), Ok(age)) = (cap, age) {
                kept.push((recoverable, age, other));
            }
        }
    }
    let mut excess = kept.len().saturating_sub(MAX_SPEAKERS);
    if excess == 0 {
        return;
    }
    // Prune oldest first within each class. Keep directories containing a
    // recovery candidate over those for which silence can never be confirmed.
    kept.sort();
    for (_, _, other) in kept {
        if discard_inactive_speaker(parent, &other).is_ok() {
            excess -= 1;
            if excess == 0 {
                break;
            }
        }
    }
}

fn speaker_id(dir: &Path) -> Option<&str> {
    dir.file_name()?.to_str().filter(|id| valid_instance(id))
}

/// A cap on inactive directories cannot remove evidence held by live guards. For a
/// closed directory, persist the loss in the parent before deleting any local evidence.
fn discard_inactive_speaker(parent: &Path, dir: &Path) -> std::io::Result<()> {
    use std::io;
    let names = read_names(dir)?;
    let mut unresolved = Vec::new();
    let mut overflow = None;
    let mut generation = None;
    for path in names {
        if path.file_name() == Some(OsStr::new(OVERFLOW)) {
            overflow = Some(path);
        } else if path.file_name() == Some(OsStr::new(SPEAKER_GENERATION)) {
            generation = Some(path);
        } else if path.extension() == Some(OsStr::new("lock")) {
            match look(&path) {
                Look::Held => return Err(io::ErrorKind::WouldBlock.into()),
                Look::Unconfirmed(_) => unresolved.push(path),
                Look::Over => {}
            }
        } else {
            // Includes an entry in the process of being created.
            return Err(io::ErrorKind::WouldBlock.into());
        }
    }
    if overflow.is_some() || !unresolved.is_empty() {
        let id = speaker_id(dir).ok_or(io::ErrorKind::InvalidInput)?;
        record_discarded_speaker(parent, id)?;
        for path in unresolved.into_iter().chain(overflow) {
            remove_if_present(&path)?;
        }
    }
    if let Some(generation) = generation {
        remove_if_present(&generation)?;
    }
    std::fs::remove_dir(dir)
}

#[derive(Default)]
struct DiscardedSpeakers {
    generation: Option<String>,
    ids: String,
}

impl DiscardedSpeakers {
    /// A legacy wildcard, a full legacy ledger, or a torn ledger covers all
    /// speakers until a writer publishes a fresh generation.
    fn read(path: &Path) -> std::io::Result<Option<Self>> {
        use std::io::ErrorKind;
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Some(Self::default())),
            Err(e) => return Err(e),
        };
        let mut text = String::new();
        match file
            .take((MAX_DISCARDED_BYTES + GENERATION_LINE_BYTES + 1) as u64)
            .read_to_string(&mut text)
        {
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::InvalidData => return Ok(None),
            Err(e) => return Err(e),
        }
        if text == ALL_SPEAKERS_DISCARDED {
            return Ok(None);
        }
        let (generation, ids) = if let Some(header) = text.strip_prefix(GENERATION_PREFIX) {
            match header.split_once('\n') {
                Some((generation, ids)) if valid_instance(generation) => {
                    (Some(generation.to_owned()), ids)
                }
                _ => return Ok(None),
            }
        } else {
            (None, text.as_str())
        };
        if ids.len() > MAX_DISCARDED_BYTES
            || (ids.len() == MAX_DISCARDED_BYTES && generation.is_none())
            || (!ids.is_empty() && !ids.ends_with('\n'))
            || !ids.split_terminator('\n').all(valid_instance)
        {
            return Ok(None);
        }
        Ok(Some(Self {
            generation,
            ids: ids.to_owned(),
        }))
    }

    fn contains(&self, id: &str) -> bool {
        self.ids.lines().any(|old| old == id)
    }
}

/// Capture the generation before creating this fresh speaker's directory. If a
/// concurrent prune rotates the ledger, this older proof cannot match it.
fn mark_speaker_generation(parent: &Path, dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let path = parent.join(DISCARDED_SPEAKERS);
    let generation = match DiscardedSpeakers::read(&path)? {
        Some(ledger) => ledger.generation,
        None => {
            let directory = lock_discarded_speakers(parent)?;
            // Recheck under the lock: another startup may have repaired it.
            match DiscardedSpeakers::read(&path)? {
                Some(ledger) => ledger.generation,
                None => Some(rotate_discarded_speakers(&path, &directory)?),
            }
        }
    };
    if let Some(generation) = generation {
        std::fs::DirBuilder::new().mode(0o700).create(dir)?;
        twr_core::workspaces::write_atomic(&dir.join(SPEAKER_GENERATION), &generation)?;
        std::fs::File::open(dir)?.sync_all()?;
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

fn lock_discarded_speakers(parent: &Path) -> std::io::Result<std::fs::File> {
    let directory = std::fs::File::open(parent)?;
    // SAFETY: an open descriptor of ours. Lock the directory, whose inode stays
    // the same even when a rollover replaces the ledger. Other sweeps can retry.
    if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(directory)
}

/// Publish global coverage durably before allowing any local evidence to be removed.
fn rotate_discarded_speakers(path: &Path, directory: &std::fs::File) -> std::io::Result<String> {
    let generation = uuid::Uuid::new_v4().simple().to_string();
    twr_core::workspaces::write_atomic(path, &format!("{GENERATION_PREFIX}{generation}\n"))?;
    directory.sync_all()?;
    Ok(generation)
}

fn record_discarded_speaker(parent: &Path, id: &str) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = parent.join(DISCARDED_SPEAKERS);
    let directory = lock_discarded_speakers(parent)?;
    match DiscardedSpeakers::read(&path)? {
        Some(ledger) if ledger.contains(id) => std::fs::File::open(&path)?.sync_all()?,
        Some(ledger)
            if ledger.ids.len() < MAX_DISCARDED_BYTES
                && (ledger.generation.is_some() || ledger.ids.len() + 33 < MAX_DISCARDED_BYTES) =>
        {
            let mut file = std::fs::File::options()
                .append(true)
                .create(true)
                .mode(0o600)
                .open(&path)?;
            writeln!(file, "{id}")?;
            file.sync_all()?;
        }
        _ => {
            // The previous IDs and this prune are covered by the global header.
            rotate_discarded_speakers(&path, &directory)?;
            return Ok(());
        }
    }
    directory.sync_all()
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// The paths in `dir`, read whole with one open of it: an error when it can't be opened or
/// read to its end (never a list cut short, which would pass for "nothing there").
fn read_names(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    std::fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect()
}

/// The entries (`*.lock`) of a speaker's directory, of its `names` ([`read_names`]).
fn entries(names: &[PathBuf]) -> Vec<PathBuf> {
    names
        .iter()
        .filter(|p| p.extension() == Some(OsStr::new("lock")))
        .cloned()
        .collect()
}

/// Removes the entries of a directory of `names` ([`read_names`]) left half made (`*.new`,
/// [`Live::create`]) that are free: their speaker died before it could hand them to a guard,
/// so nothing was played for them. One that can't be looked at is left.
fn remove_strays(names: &[PathBuf]) {
    let strays = names
        .iter()
        .filter(|p| p.extension() == Some(OsStr::new("new")));
    for stray in strays {
        let Ok(file) = std::fs::File::open(stray) else {
            continue;
        };
        // SAFETY: an open descriptor of ours.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } == 0 {
            // Under the lock: a speaker that made it and had not locked it yet fails to, or
            // finds it gone as it renames it, and makes another.
            let _ = std::fs::remove_file(stray);
        }
    }
}

/// What an entry says of its utterance ([`look`], [`live_dir`]).
#[derive(Debug, PartialEq)]
enum Look {
    /// Its guard holds it: not over yet.
    Held,
    /// Over (confirmed, or `new`: never started), or not there: removed.
    Over,
    /// Its guard is gone without confirming it: it may still be speaking.
    Unconfirmed(Option<libc::pid_t>),
}

/// The immutable first line is written before an entry is published, even if its guard
/// still holds the lock. A legacy entry starts directly with the `new` record.
fn entry_engine(path: &Path) -> std::io::Result<Option<String>> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::FileExt;

    let file = std::fs::File::open(path)?;
    let mut prefix = [0; 32];
    let len = file.read_at(&mut prefix, 0)?;
    let first = prefix[..len]
        .split_inclusive(|&b| b == b'\n')
        .next()
        .and_then(|line| line.strip_suffix(b"\n"))
        .and_then(|line| std::str::from_utf8(line).ok());
    match first {
        Some("new") => Ok(None),
        Some(line) if line.starts_with("engine ") => Ok(Some(line["engine ".len()..].into())),
        _ => Err(Error::new(
            ErrorKind::InvalidData,
            "missing engine or new record",
        )),
    }
}

/// Looks at the entry under a shared lock and removes it when it is over.
fn look(path: &Path) -> Look {
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Look::Over,
        Err(_) => return Look::Unconfirmed(None),
    };
    // SAFETY: an open descriptor of ours.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } != 0 {
        return match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::EWOULDBLOCK) => Look::Held,
            _ => Look::Unconfirmed(None),
        };
    }
    let mut said = String::new();
    // A few records; a file much longer is none of a speaker's.
    if (&mut file).take(4096).read_to_string(&mut said).is_err() {
        return Look::Unconfirmed(None);
    }
    match guard::last_record(&said) {
        Some("new" | "confirmed") => {
            let _ = std::fs::remove_file(path);
            Look::Over
        }
        Some("started" | "unconfirmed") => Look::Unconfirmed(guard::recorded_pgid(&said)),
        // No recognizable record (empty, or cut short).
        _ => Look::Unconfirmed(None),
    }
}

fn cap_dir(dir: &Path) {
    let _ = read_names(dir).and_then(|names| cap_entries(dir, entries(&names).iter(), true));
}

/// Drops the oldest unconfirmed entries beyond each quota only after recording the loss.
/// If an entry's age or the marker cannot be established, keep the records.
/// Returns whether any entry is still held and whether any can be recovered.
fn cap_entries<'a>(
    dir: &Path,
    paths: impl Iterator<Item = &'a PathBuf>,
    separate_recovery: bool,
) -> std::io::Result<(bool, bool)> {
    let mut held = false;
    let mut unresolved = Vec::new();
    let mut recoverable = Vec::new();
    for path in paths {
        let pgid = match look(path) {
            Look::Held => {
                held = true;
                continue;
            }
            Look::Over => continue,
            Look::Unconfirmed(pgid) => pgid,
        };
        let age = match std::fs::metadata(path).and_then(|m| m.modified()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        // Legacy entries can be eligible for dispatcher recovery. Scoped silence checks
        // the remaining entries for conflicting engine evidence before recovering them.
        let can_recover = separate_recovery
            && pgid.is_some_and(|pgid| guard::group_gone(pgid, Duration::ZERO))
            && entry_engine(path).is_ok_and(|engine| {
                engine.is_none_or(|name| ENGINE_NAMES.contains(&name.as_str()))
            });
        if can_recover {
            recoverable.push((age, path));
        } else {
            unresolved.push((age, path));
        }
    }
    unresolved.sort();
    recoverable.sort();
    let excess = unresolved.len().saturating_sub(MAX_UNCONFIRMED);
    let excess_recoverable = recoverable.len().saturating_sub(MAX_RECOVERABLE);
    if excess > 0 || excess_recoverable > 0 {
        std::fs::File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(OVERFLOW))?
            .sync_all()?;
        std::fs::File::open(dir)?.sync_all()?;
    }
    for (_, path) in unresolved[..excess]
        .iter()
        .chain(&recoverable[..excess_recoverable])
    {
        remove_if_present(path)?;
    }
    Ok((held, !recoverable.is_empty()))
}

/// An utterance's entry in its speaker's tracking directory, locked by this process until
/// its guard holds the lock in its place ([`Watched::spawn`]).
struct Live {
    path: PathBuf,
    file: std::fs::File,
}

impl Live {
    /// A new entry in `dir` (made, private, if missing), locked by this process, which says
    /// `new` ([`guard::NEW`]): made as `<random>.new`, locked, written, then renamed to
    /// `<random>.lock`, so an entry is never seen empty nor free before it is handed to a
    /// guard. One that can't be written is an error (its utterance is not played). One found
    /// free before it was locked, and removed ([`remove_strays`]), is made again, and so is
    /// the directory, removed as it was empty.
    fn create(dir: &Path, engine: &str) -> std::io::Result<Live> {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        for _ in 0..4 {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
            let id = uuid::Uuid::new_v4().simple();
            let made = dir.join(format!("{id}.new"));
            let mut file = match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&made)
            {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                r => r?,
            };
            // SAFETY: an open descriptor of ours.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                let _ = std::fs::remove_file(&made);
                continue;
            }
            if let Err(e) = write!(file, "engine {engine}\n{}", guard::NEW) {
                let _ = std::fs::remove_file(&made);
                return Err(e);
            }
            let path = dir.join(format!("{id}.lock"));
            match std::fs::rename(&made, &path) {
                // Removed as it was free, before it was locked: not this file any more.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    let _ = std::fs::remove_file(&made);
                    return Err(e);
                }
                Ok(()) => return Ok(Live { path, file }),
            }
        }
        Err(std::io::Error::other("its entry was taken as it was made"))
    }

    /// The entry of an utterance that never started: removed.
    fn discard(self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A close-on-exec copy of descriptor `fd` numbered 10 or more: out of the way of the
/// standard descriptors, whatever this process has open.
fn dup_high(fd: std::os::fd::RawFd) -> std::io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
    // SAFETY: an open descriptor of ours; the copy is owned by the result alone.
    let fd = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) };
    if fd == -1 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` was just made, and nothing else owns it.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) })
}

/// How this process runs an utterance's guard ([`crate::guard`]): `program`, `args`, then the
/// guard's own arguments, with `env` added to its environment.
#[derive(Debug, Clone)]
pub struct GuardCommand {
    pub program: PathBuf,
    pub args: Vec<std::ffi::OsString>,
    pub env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
}

/// The guard command, once chosen ([`set_guard`], else [`guard_command`]'s default).
static GUARD: std::sync::OnceLock<GuardCommand> = std::sync::OnceLock::new();

/// Makes `cmd` this process's guard command, unless one was already chosen (by an earlier
/// call, or by an utterance that ran with the default). For a program other than `twr` that
/// plays utterances (tests: [`test_guard`]).
pub fn set_guard(cmd: GuardCommand) {
    let _ = GUARD.set(cmd);
}

/// The guard command: by default this very executable as `twr speech guard` (on Linux
/// `/proc/self/exe`, which still names it once an upgrade replaced its file); this crate's
/// unit tests run their own binary ([`test_guard`]).
fn guard_command() -> &'static GuardCommand {
    GUARD.get_or_init(|| {
        if cfg!(test) {
            return test_guard("engine::tests::guard_entry");
        }
        let proc_exe = Path::new("/proc/self/exe");
        let program = if proc_exe.exists() {
            proc_exe.to_path_buf()
        } else {
            std::env::current_exe().unwrap_or_else(|_| PathBuf::from("twr"))
        };
        GuardCommand {
            program,
            args: vec!["speech".into(), "guard".into()],
            env: Vec::new(),
        }
    })
}

/// A test binary as the guard command: it runs only its test named `test` (whose body calls
/// [`guard::test_entry`] first), which then runs the guard with the arguments after `--`.
#[doc(hidden)]
pub fn test_guard(test: &str) -> GuardCommand {
    GuardCommand {
        program: std::env::current_exe().expect("the test binary"),
        args: [
            test,
            "--exact",
            "--nocapture",
            "--test-threads=1",
            "-q",
            "--",
        ]
        .into_iter()
        .map(Into::into)
        .collect(),
        env: vec![(guard::TEST_ENV.into(), "1".into())],
    }
}

/// The command that runs guard `g` for `program` with `args`, with `control` (this process's
/// copy of the guard's end of its socket) and `entry` (a copy of the utterance's locked
/// entry), both close-on-exec here and 10 or more ([`dup_high`]), passed to it by number
/// (`--control`, `--entry`): in the child alone they are kept open across its `exec`, where
/// they are, so nothing the spawn itself has open (the pipe that reports an `exec` error) is
/// ever overwritten. In a process group of its own.
fn guard_invocation(
    g: &GuardCommand,
    control: std::os::fd::RawFd,
    entry: Option<std::os::fd::RawFd>,
    cancel: &[&OsStr],
    program: &Path,
    args: &[String],
) -> std::process::Command {
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new(&g.program);
    cmd.args(&g.args).arg("--control").arg(control.to_string());
    if let Some(e) = entry {
        cmd.arg("--entry").arg(e.to_string());
    }
    for c in cancel {
        cmd.arg("--cancel").arg(c);
    }
    cmd.arg("--")
        .arg(program)
        .args(args)
        .envs(g.env.iter().cloned())
        .process_group(0);
    // SAFETY: `fcntl` is async-signal-safe and only clears a flag of the child's own copies
    // of descriptors this process keeps open until the spawn returned.
    unsafe {
        cmd.pre_exec(move || {
            for fd in [Some(control), entry].into_iter().flatten() {
                if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    cmd
}

/// What a guard said on its control socket ([`crate::guard`]), as far as it was read.
#[derive(Debug, Default)]
struct Said {
    /// `failed <errno>`: the program could not be started.
    failed: Option<i32>,
    /// `unrecorded <errno>`: the guard could not record `started` in the entry, and so
    /// started nothing.
    unrecorded: Option<i32>,
    /// `exited <wait status>`: the program ended (and was reaped).
    exited: Option<i32>,
    /// The process group recorded by a guard with a dispatcher cancel.
    pgid: Option<libc::pid_t>,
    /// `confirmed` (true) or `unconfirmed`.
    outcome: Option<bool>,
    /// The socket's end: the guard is gone.
    eof: bool,
    /// A line not ended yet.
    partial: Vec<u8>,
}

/// This process's end of a guard's control socket.
struct Control {
    sock: std::os::unix::net::UnixStream,
    said: Said,
}

impl Control {
    /// Reads what the guard said so far, without waiting.
    fn pump(&mut self) {
        let mut buf = [0u8; 256];
        while !self.said.eof {
            match (&self.sock).read(&mut buf) {
                Ok(0) => self.said.eof = true,
                Ok(n) => self.said.partial.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => self.said.eof = true,
            }
        }
        while let Some(i) = self.said.partial.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.said.partial.drain(..=i).collect();
            let line = String::from_utf8_lossy(&line);
            let mut words = line.split_whitespace();
            let number = |w: Option<&str>| w.and_then(|n| n.parse::<i32>().ok());
            match words.next() {
                Some("failed") => self.said.failed = number(words.next()).or(Some(0)),
                Some("unrecorded") => {
                    self.said.unrecorded = number(words.next()).or(Some(0));
                }
                Some("exited") => self.said.exited = number(words.next()),
                Some("pgid") => self.said.pgid = number(words.next()).filter(|&pid| pid > 1),
                Some("confirmed") => self.said.outcome = Some(true),
                Some("unconfirmed") => self.said.outcome = Some(false),
                _ => {}
            }
        }
    }

    /// The guard's outcome once known: what it said; once it is gone without saying (killed,
    /// or misused), what its `entry` says once free ([`look`]: `new`, never started, is
    /// confirmed), else `false`.
    fn outcome(&mut self, entry: Option<&Path>) -> Option<bool> {
        self.pump();
        if self.said.outcome.is_some() || !self.said.eof {
            return self.said.outcome;
        }
        match entry.map(look) {
            // Its lock is released as it exits, a moment after its socket's end.
            Some(Look::Held) => None,
            Some(Look::Over) => Some(true),
            Some(Look::Unconfirmed(_)) | None => Some(false),
        }
    }

    /// Tells the guard to stop the program (nothing when it is gone already).
    fn stop(&self) {
        let _ = (&self.sock).write(b"stop\n");
    }

    /// Waits (at most `limit`, none: as long as it takes) until `done` holds of what the guard
    /// said, or the guard is gone; whether `done` holds.
    async fn wait(&mut self, limit: Option<Duration>, done: impl Fn(&Said) -> bool) -> bool {
        let until = limit.map(|l| tokio::time::Instant::now() + l);
        let ready = dup_high(self.sock.as_raw_fd()).and_then(|fd| {
            // SAFETY: an `OwnedFd` names the same open descriptor until it is dropped, with
            // the `AsyncFd` that owns it.
            unsafe {
                tokio::io::unix::AsyncFd::register_with_interest(fd, tokio::io::Interest::READABLE)
            }
            .map_err(std::io::Error::from)
        });
        loop {
            self.pump();
            if done(&self.said) {
                return true;
            }
            if self.said.eof || until.is_some_and(|u| tokio::time::Instant::now() >= u) {
                return false;
            }
            let readable = async {
                match &ready {
                    Ok(fd) => {
                        if let Ok(mut g) = fd.readable().await {
                            g.clear_ready();
                        }
                    }
                    // Not watched: looked at again in a moment.
                    Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
                }
            };
            match until {
                Some(u) => {
                    let _ = tokio::time::timeout_at(u, readable).await;
                }
                None => readable.await,
            }
        }
    }
}

/// Settles what came of an utterance with entry `entry` once its guard said its outcome
/// (`confirmed`): confirmed, its entry is removed; not, this process remembers it
/// ([`UNCONFIRMED`]), and the entry stays (its directory capped: [`cap_dir`]).
fn conclude(
    entry: Option<PathBuf>,
    confirmed: bool,
    pgid: Option<libc::pid_t>,
    dispatcher: Option<PathBuf>,
) {
    if confirmed {
        if let Some(e) = entry {
            let _ = std::fs::remove_file(e);
        }
        return;
    }
    if let Some(dir) = entry.as_deref().and_then(Path::parent) {
        cap_dir(dir);
    }
    let dispatcher = pgid
        .zip(dispatcher)
        .map(|(pgid, program)| DispatcherUtterance {
            program,
            pgid,
            entry,
        });
    UNCONFIRMED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remember(dispatcher);
}

/// A program stopped, or ended, whose guard has not said its outcome yet ([`DYING`]).
struct Dying {
    control: Control,
    entry: Option<PathBuf>,
    dispatcher: Option<PathBuf>,
    /// The guard, until reaped.
    guard: Option<tokio::process::Child>,
}

impl Dying {
    /// Whether its outcome is known (and settled: [`conclude`]).
    fn done(&mut self) -> bool {
        if let Some(g) = &mut self.guard {
            if !matches!(g.try_wait(), Ok(None)) {
                self.guard = None;
            }
        }
        match self.control.outcome(self.entry.as_deref()) {
            Some(confirmed) => {
                conclude(
                    self.entry.take(),
                    confirmed,
                    self.control.said.pgid,
                    self.dispatcher.take(),
                );
                true
            }
            None => false,
        }
    }
}

/// Checks the guards of [`DYING`] without waiting, forgetting those whose outcome is known.
fn prune_dying() {
    let mut dying = DYING.lock().unwrap_or_else(|p| p.into_inner());
    dying.retain_mut(|d| !d.done());
}

/// How long a stop or quit waits for the outcome of the programs it stopped ([`settle`]):
/// each one's guard kills it, waits for its group, and runs its cancel (`spd-say -C`).
const SETTLE_TIMEOUT: Duration = Duration::from_secs(1);

/// How long to wait for the outcome message after a guard reports the program's exit.
/// The guard records the outcome before reporting exit; any delayed message is left to
/// [`settle`].
const END_WAIT: Duration = Duration::from_millis(250);

/// Waits, at most `limit`, until the guard of every program this process stopped or saw end
/// said its outcome: its process group empty (the program and whatever it started in its
/// group; what left the group, a daemon, is not waited for). An error when one has not said
/// yet, or while one of this process's utterances remains unconfirmed ([`UNCONFIRMED`]).
pub(crate) async fn settle(limit: Duration) -> anyhow::Result<()> {
    wait_guards(limit).await?;
    check_unconfirmed()
}

async fn wait_guards(limit: Duration) -> anyhow::Result<()> {
    wait_matching_guards(limit, |_| true).await
}

async fn wait_matching_guards(
    limit: Duration,
    matches: impl Fn(&Dying) -> bool,
) -> anyhow::Result<()> {
    let until = tokio::time::Instant::now() + limit;
    loop {
        let left = {
            let mut dying = DYING.lock().unwrap_or_else(|p| p.into_inner());
            dying.retain_mut(|d| !d.done());
            dying.iter().filter(|d| matches(d)).count()
        };
        if left == 0 {
            break;
        }
        if tokio::time::Instant::now() >= until {
            bail!(
                "{left} stopped or ended utterance(s) still running after {limit:?}: it may \
                 still be speaking"
            );
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Ok(())
}

fn check_unconfirmed() -> anyhow::Result<()> {
    let state = UNCONFIRMED.lock().unwrap_or_else(|p| p.into_inner());
    let unconfirmed = state.count();
    if unconfirmed > 0 {
        bail!(
            "{unconfirmed} utterance(s) not confirmed gone (something stayed in its process \
             group, its guard could not confirm it, or its dispatcher cancel failed): \
             it may still be speaking"
        );
    }
    Ok(())
}

/// Makes sure no program of the utterances tracked in `dir` (a speaker's [`live_dir`]) is
/// left, within `limit`, without signalling anything: each entry is waited for until its
/// guard is gone (its lock free), then read ([`look`]): `confirmed` (or never started), it is
/// removed; anything else is unconfirmed and kept. The directory is removed once empty.
/// `Ok` once every entry is over and no loss is recorded, even if the directory
/// is absent; an error when an utterance is not confirmed, or its
/// guard still runs after `limit`, or when the directory can't be read whole (with one open:
/// [`read_names`]; out of descriptors, say), since what it holds is not known then. Entries
/// beyond [`MAX_UNCONFIRMED`] are dropped, the oldest first, after counting and recording
/// their loss. The overflow marker keeps the speaker unconfirmed on every later scan.
pub async fn quiet_dir(dir: &Path, limit: Duration) -> anyhow::Result<()> {
    scan_quiet_dir(dir, limit, None).await
}

/// Also collects entries eligible for removal after the caller's dispatcher cancel.
async fn scan_quiet_dir(
    dir: &Path,
    limit: Duration,
    mut recover: Option<(&str, &mut Vec<PathBuf>)>,
) -> anyhow::Result<()> {
    let until = tokio::time::Instant::now() + limit;
    let names = match read_names(dir) {
        Ok(names) => names,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return check_overflow(dir),
        Err(e) => bail!(
            "reading {}: {e}: the speaker's utterances are not confirmed gone, it may still be \
             speaking",
            dir.display()
        ),
    };
    let candidates = entries(&names);
    let mut scoped = Vec::with_capacity(candidates.len());
    if let Some((engine, _)) = &recover {
        let mut legacy = Vec::new();
        let mut ambiguous = false;
        for path in candidates {
            match entry_engine(&path) {
                Ok(Some(name)) if name == *engine => scoped.push((path, true)),
                Ok(Some(_)) => ambiguous = true,
                Ok(None) => legacy.push(path),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    ambiguous = true;
                    scoped.push((path, false));
                }
            }
        }
        scoped.extend(
            legacy
                .into_iter()
                .map(|path| (path, *engine == "spd" && !ambiguous)),
        );
    } else {
        remove_strays(&names);
        scoped.extend(candidates.into_iter().map(|path| (path, false)));
    }
    let mut waiting: Vec<_> = scoped.iter().collect();
    let mut unresolved = Vec::new();
    loop {
        waiting.retain(|(path, can_recover)| match look(path) {
            Look::Held => true,
            Look::Over => false,
            Look::Unconfirmed(pgid) => {
                match (&mut recover, pgid) {
                    (Some((_, paths)), Some(pgid))
                        if *can_recover && guard::group_gone(pgid, Duration::ZERO) =>
                    {
                        paths.push(path.clone());
                    }
                    _ => unresolved.push(path),
                }
                false
            }
        });
        if waiting.is_empty() || tokio::time::Instant::now() >= until {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Leave recovery candidates intact until the caller has run the dispatcher cancel.
    let _ = cap_entries(dir, unresolved.iter().copied(), recover.is_none());
    let unconfirmed = unresolved.len();
    let left = waiting.len() + unconfirmed;
    if left == 0 {
        check_overflow(dir)?;
        let _ = std::fs::remove_dir(dir);
        return Ok(());
    }
    bail!(
        "{left} of the speaker's utterances not confirmed gone after {limit:?} ({} still \
         running, {unconfirmed} that something stayed in the process group of, or whose guard \
         could not confirm it): it may still be speaking",
        waiting.len()
    )
}

/// Check after looking at the entries: a concurrent cap publishes its marker before
/// deleting a record this scan might see as missing.
fn check_overflow(dir: &Path) -> anyhow::Result<()> {
    match std::fs::symlink_metadata(dir.join(OVERFLOW)) {
        Ok(_) => bail!(
            "the speaker's utterances are not confirmed gone: unresolved records were discarded"
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => bail!(
            "checking overflow in {}: {e}: the speaker's utterances are not confirmed gone",
            dir.display()
        ),
    }
    // Check the parent after the directory marker. A sweep must publish the loss there
    // before it can remove the marker or the directory.
    if let Some((parent, id)) = dir.parent().zip(speaker_id(dir)) {
        let ledger = DiscardedSpeakers::read(&parent.join(DISCARDED_SPEAKERS)).with_context(|| {
            format!(
                "checking discarded speakers in {}: the speaker's utterances are not confirmed gone",
                parent.display()
            )
        })?;
        let lost = ledger.is_none_or(|ledger| {
            ledger.contains(id)
                || ledger.generation.is_some_and(|generation| {
                    std::fs::File::open(dir.join(SPEAKER_GENERATION))
                        .and_then(|file| {
                            let mut proof = String::new();
                            file.take(33).read_to_string(&mut proof)?;
                            Ok(proof)
                        })
                        .ok()
                        .as_deref()
                        != Some(generation.as_str())
                })
        });
        if lost {
            bail!("the speaker's utterances are not confirmed gone: unresolved records were discarded");
        }
    }
    Ok(())
}

/// Most bytes kept of what a program wrote to stderr (for its error).
const STDERR_MAX: usize = 4096;

/// How long `spd-say -C` may take.
const SILENCE_TIMEOUT: Duration = Duration::from_secs(2);

/// How an utterance's program ended, as its guard said ([`Watched::ended`]).
enum Ended {
    /// Its wait status.
    Exited(i32),
    /// It could not be started: the error number.
    Failed(i32),
    /// Its guard could not record it in its entry, so started nothing: the error number.
    Unrecorded(i32),
    /// The guard ended without saying: how it ended.
    Gone(Option<std::process::ExitStatus>),
}

/// A program started under its guard ([`crate::guard`]), the guard's child, the program the
/// guard's. Nothing of this process signals either: dropped before the program ended (a
/// stop), the guard is told to stop it, and its outcome left to [`settle`] ([`DYING`]).
struct Watched {
    /// The guard, until reaped.
    guard: Option<tokio::process::Child>,
    control: Control,
    /// Its entry in the speaker's tracking directory ([`track`]), which the guard holds.
    entry: Option<PathBuf>,
    dispatcher: Option<PathBuf>,
    /// An utterance's: its outcome counts ([`settle`]). (Another program's, `spd-say -C`, is
    /// left to its guard.)
    utterance: bool,
    /// Its outcome was settled ([`Watched::finish`]).
    done: bool,
}

impl Watched {
    /// Starts `program` with `args` under a guard that runs `cancel` (a program and its
    /// arguments; none: nothing) once it stopped it. The program's stdin and stderr are piped
    /// to this process (as the guard's: [`Watched::guard`]), its stdout discarded: neither
    /// gets this process's stdout or stderr, so whoever reads those (the desktop app) sees
    /// them end with this process. With `entry` (an utterance's in its speaker's tracking
    /// directory, [`track`]), the guard holds it until it is gone. An `utterance`'s outcome
    /// is waited for by [`settle`].
    async fn spawn(
        program: &Path,
        args: &[String],
        cancel: &[&OsStr],
        entry: Option<Live>,
        utterance: bool,
    ) -> std::io::Result<Watched> {
        prune_dying();
        let fail = |entry: Option<Live>, e: std::io::Error| {
            if let Some(l) = entry {
                l.discard();
            }
            Err(e)
        };
        let (ours, theirs) = match std::os::unix::net::UnixStream::pair()
            .and_then(|(ours, theirs)| ours.set_nonblocking(true).map(|()| (ours, theirs)))
        {
            Ok(p) => p,
            Err(e) => return fail(entry, e),
        };
        let fds = dup_high(theirs.as_raw_fd()).and_then(|c| {
            let lock = entry
                .as_ref()
                .map(|l| dup_high(l.file.as_raw_fd()))
                .transpose()?;
            Ok((c, lock))
        });
        let (control_fd, lock_fd) = match fds {
            Ok(f) => f,
            Err(e) => return fail(entry, e),
        };
        drop(theirs);
        let mut cmd = tokio::process::Command::from(guard_invocation(
            guard_command(),
            control_fd.as_raw_fd(),
            lock_fd.as_ref().map(|f| f.as_raw_fd()),
            cancel,
            program,
            args,
        ));
        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        let spawned = cmd.spawn();
        drop((control_fd, lock_fd));
        let guard = match spawned {
            Ok(g) => g,
            Err(e) => return fail(entry, e),
        };
        // The guard holds the entry's lock now, and alone once this copy closes.
        let entry = entry.map(|l| l.path);
        Ok(Watched {
            guard: Some(guard),
            control: Control {
                sock: ours,
                said: Said::default(),
            },
            entry,
            dispatcher: cancel.first().map(PathBuf::from),
            utterance,
            done: false,
        })
    }

    /// The guard (its stdin and stderr are the program's).
    fn guard(&mut self) -> &mut tokio::process::Child {
        self.guard.as_mut().expect("a started guard")
    }

    /// Waits until the program ended, as its guard says (or the guard is gone).
    async fn ended(&mut self) -> Ended {
        let said = self
            .control
            .wait(None, |s| {
                s.exited.is_some() || s.failed.is_some() || s.unrecorded.is_some()
            })
            .await;
        let status = if said {
            None
        } else {
            let status = self.guard().wait().await.ok();
            self.guard = None;
            // What it said before it went.
            self.control.pump();
            status
        };
        let s = &self.control.said;
        match (s.unrecorded, s.failed, s.exited) {
            (Some(errno), _, _) => Ended::Unrecorded(errno),
            (None, Some(errno), _) => Ended::Failed(errno),
            (None, None, Some(raw)) => Ended::Exited(raw),
            (None, None, None) => Ended::Gone(status),
        }
    }

    /// Once the program ended: waits at most `limit` for the guard's outcome, and settles it
    /// when it came ([`conclude`]; else it is left to [`settle`]).
    async fn finish(&mut self, limit: Duration) {
        self.control
            .wait(Some(limit), |s| s.outcome.is_some())
            .await;
        if let Some(confirmed) = self.control.outcome(self.entry.as_deref()) {
            if self.utterance {
                conclude(
                    self.entry.take(),
                    confirmed,
                    self.control.said.pgid,
                    self.dispatcher.take(),
                );
            }
            self.done = true;
        }
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let said = &self.control.said;
        if said.exited.is_none() && said.failed.is_none() && said.unrecorded.is_none() {
            // A stop: the guard kills the program, waits for its group, runs its cancel.
            self.control.stop();
        }
        if self.utterance {
            let sock = match self.control.sock.try_clone() {
                Ok(s) => s,
                // Not watched further: not confirmed.
                Err(_) => {
                    return conclude(
                        self.entry.take(),
                        false,
                        self.control.said.pgid,
                        self.dispatcher.take(),
                    );
                }
            };
            let dying = Dying {
                control: Control {
                    sock,
                    said: std::mem::take(&mut self.control.said),
                },
                entry: self.entry.take(),
                dispatcher: self.dispatcher.take(),
                guard: self.guard.take(),
            };
            DYING.lock().unwrap_or_else(|p| p.into_inner()).push(dying);
        }
    }
}

/// Runs `program` with `args` (no shell, stdout discarded) with `text` and a newline on its
/// stdin, until it ends. `label` names it in errors. It runs under its guard
/// ([`crate::guard`]), in a process group of its own, which the guard kills as it ends (what
/// it left there too) or once stopped (this future dropped, or this process gone, however it
/// ended), then running `cancel` (none: nothing). An utterance (`utterance`) is tracked in the
/// speaker's directory ([`track`]), and its outcome waited for ([`settle`]); a cancel is not.
pub(crate) async fn run_program(
    label: &str,
    program: &Path,
    args: &[String],
    text: &str,
    cancel: &[&OsStr],
    engine: Option<&str>,
) -> anyhow::Result<()> {
    let live = engine.and_then(|_| tracked());
    run_program_in(label, program, args, text, cancel, engine, live.as_deref()).await
}

/// [`run_program`], an utterance (`utterance`) tracked in `live` (its speaker's
/// [`live_dir`]; none: not tracked). One whose entry can't be made there is not played: an
/// error before anything starts.
async fn run_program_in(
    label: &str,
    program: &Path,
    args: &[String],
    text: &str,
    cancel: &[&OsStr],
    engine: Option<&str>,
    live: Option<&Path>,
) -> anyhow::Result<()> {
    let entry = match live.zip(engine) {
        Some((dir, engine)) => Some(Live::create(dir, engine).map_err(|e| {
            anyhow!(
                "{label}: not played: its program can't be tracked in {}: {e}",
                dir.display()
            )
        })?),
        None => None,
    };
    let mut run = Watched::spawn(program, args, cancel, entry, engine.is_some())
        .await
        .map_err(|e| {
            anyhow!(
                "{label}: starting its guard ({}): {e}",
                guard_command().program.display()
            )
        })?;
    let mut stdin = run.guard().stdin.take();
    // One line: an utterance holds no line break (`clean` makes them spaces), but a line
    // reader (`spd-say -e`) needs the newline.
    let line = format!("{}\n", text.replace(['\n', '\r'], " "));
    let write = async {
        if let Some(mut w) = stdin.take() {
            // A program that doesn't read its stdin closes it: not an error of ours.
            match w.write_all(line.as_bytes()).await {
                Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => return Err(e),
                _ => {}
            }
        }
        Ok(())
    };
    // Stderr is read meanwhile (so a chatty program never blocks on it), keeping the start.
    let kept = Arc::new(Mutex::new(Vec::new()));
    // Aborted when this future is dropped (stop, skip, quit), not left reading on its own.
    let reader = run.guard().stderr.take().map(|mut err| {
        let kept = kept.clone();
        crate::link::AbortOnDrop(tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            while let Ok(n) = err.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let mut k = kept.lock().unwrap_or_else(|p| p.into_inner());
                let room = STDERR_MAX.saturating_sub(k.len());
                k.extend_from_slice(&buf[..n.min(room)]);
            }
        }))
    });
    let (written, ended) = tokio::join!(write, run.ended());
    if let Some(mut r) = reader {
        // A program that left a process holding its stderr (out of its group) would keep the
        // reader: it ends here either way. One that exits closes its stderr at once; the 2 s
        // only matter for the first kind (a loaded machine needs more than a moment for the
        // rest).
        if tokio::time::timeout(Duration::from_secs(2), &mut r.0)
            .await
            .is_err()
        {
            r.0.abort();
            let _ = (&mut r.0).await;
        }
    }
    // Over: its guard empties its group (a stop or quit later says whether it did: [`settle`]).
    run.finish(END_WAIT).await;
    drop(run);
    let said = || {
        String::from_utf8_lossy(&kept.lock().unwrap_or_else(|p| p.into_inner()))
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| format!(": {}", twr_core::speech::clean(l)))
            .unwrap_or_default()
    };
    let status = match ended {
        Ended::Exited(raw) => {
            use std::os::unix::process::ExitStatusExt;
            std::process::ExitStatus::from_raw(raw)
        }
        Ended::Failed(errno) => {
            let e = std::io::Error::from_raw_os_error(errno);
            return Err(match e.kind() {
                std::io::ErrorKind::NotFound => anyhow!("{label}: {} not found", program.display()),
                _ => anyhow!("{label}: running {}: {e}", program.display()),
            });
        }
        Ended::Unrecorded(errno) => {
            bail!(
                "{label}: not played: its guard could not record it in {}: {}",
                live.map(|d| d.display().to_string()).unwrap_or_default(),
                std::io::Error::from_raw_os_error(errno)
            )
        }
        Ended::Gone(status) => {
            let how = status.map(|s| format!(" ({s})")).unwrap_or_default();
            bail!(
                "{label}: its guard ended{how} without saying how {} did{}",
                program.display(),
                said()
            )
        }
    };
    if status.success() {
        written.map_err(|e| anyhow!("{label}: writing its text: {e}"))?;
        return Ok(());
    }
    bail!("{label} failed ({status}){}", said())
}

/// macOS's `say`: `say [-v VOICE] [-r WPM]`, the text on its stdin.
///
/// That `say` reads its text from stdin when given none in arguments, and the meaning of `-v`
/// and `-r` (words per minute), are taken from the ss64 mirror of its manual page
/// (<https://ss64.com/mac/say.html>): not yet checked on a real Mac. It has no volume option.
#[derive(Debug, Clone)]
pub struct SayEngine {
    program: PathBuf,
}

impl SayEngine {
    /// `say` from `PATH`.
    pub fn new() -> SayEngine {
        SayEngine::with_program("say")
    }

    /// The program at `program` (tests: a recorder script).
    pub fn with_program(program: impl Into<PathBuf>) -> SayEngine {
        SayEngine {
            program: program.into(),
        }
    }

    /// Its arguments for `prefs`.
    pub fn args(prefs: &Prefs) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(v) = &prefs.voice {
            args.extend(["-v".to_string(), v.clone()]);
        }
        if prefs.rate > 0 {
            args.extend(["-r".to_string(), prefs.rate.to_string()]);
        }
        args
    }
}

impl Default for SayEngine {
    fn default() -> Self {
        SayEngine::new()
    }
}

impl Engine for SayEngine {
    fn name(&self) -> &str {
        "say"
    }

    fn speak(&mut self, chunk: &str, prefs: &Prefs) -> SpeakFuture {
        let (program, args, text) = (self.program.clone(), Self::args(prefs), apple_text(chunk));
        Box::pin(async move { run_program("say", &program, &args, &text, &[], Some("say")).await })
    }
}

/// A chunk as `spd-say -e` takes it: as text, never as a command. In pipe mode, a line that
/// starts with `!-!` is a command to speech-dispatcher itself (`!-!CANCEL ALL` would silence
/// every program's speech); the text reaches it as one line (`run_program`), and a space in
/// front of it means it never starts so.
pub fn spd_text(chunk: &str) -> String {
    format!(" {chunk}")
}

/// A chunk as macOS's synthesizer (`say`, AVSpeechSynthesizer) takes it: as text, never as
/// commands. It reads `[[...]]` in the text as embedded speech commands (the rate, the
/// volume, silence, how to read what follows); `[ [` is read as the brackets it is.
pub fn apple_text(chunk: &str) -> String {
    let mut t = chunk.to_string();
    while t.contains("[[") {
        t = t.replace("[[", "[ [");
    }
    t
}

/// speech-dispatcher's `spd-say -w -e [-y VOICE] [-r N] [-i N]`: it waits until the text was
/// said (`-w`) and reads it from stdin (`-e`, which also echoes it to stdout: discarded). Rate
/// and volume are speech-dispatcher's -100 to 100. Stopped by killing it, then `spd-say -C`
/// (cancel what speech-dispatcher still has).
#[derive(Debug, Clone)]
pub struct SpdEngine {
    program: PathBuf,
}

impl SpdEngine {
    /// `spd-say` from `PATH`.
    pub fn new() -> SpdEngine {
        SpdEngine::with_program("spd-say")
    }

    /// The program at `program` (tests: a recorder script).
    pub fn with_program(program: impl Into<PathBuf>) -> SpdEngine {
        SpdEngine {
            program: program.into(),
        }
    }

    /// Its arguments for `prefs`.
    pub fn args(prefs: &Prefs) -> Vec<String> {
        let mut args = vec!["-w".to_string(), "-e".to_string()];
        if let Some(v) = &prefs.voice {
            args.extend(["-y".to_string(), v.clone()]);
        }
        if prefs.rate > 0 {
            args.extend(["-r".to_string(), spd_rate(prefs.rate).to_string()]);
        }
        args.extend(["-i".to_string(), spd_volume(prefs.volume).to_string()]);
        args
    }
}

impl Default for SpdEngine {
    fn default() -> Self {
        SpdEngine::new()
    }
}

/// Words per minute as speech-dispatcher's rate: 175 (about its default) is 0, 80 is -100,
/// 500 is 100, straight lines between.
pub fn spd_rate(wpm: u32) -> i32 {
    let wpm = wpm.clamp(80, 500) as i32;
    if wpm <= 175 {
        (wpm - 175) * 100 / (175 - 80)
    } else {
        (wpm - 175) * 100 / (500 - 175)
    }
}

/// A volume of 0.0 to 1.0 as speech-dispatcher's -100 to 100.
pub fn spd_volume(volume: f32) -> i32 {
    (volume.clamp(0.0, 1.0) * 200.0 - 100.0).round() as i32
}

impl Engine for SpdEngine {
    fn name(&self) -> &str {
        "spd"
    }

    fn speak(&mut self, chunk: &str, prefs: &Prefs) -> SpeakFuture {
        let (program, args, text) = (self.program.clone(), Self::args(prefs), spd_text(chunk));
        Box::pin(async move {
            // A dropped utterance can still be in its guard's dispatcher cancel.
            // Include the final wait for a cancel program killed after its timeout.
            let guard_wait =
                2 * guard::LEADER_WAIT + guard::GROUP_WAIT + guard::CANCEL_WAIT + SETTLE_TIMEOUT;
            wait_matching_guards(guard_wait, |d| d.dispatcher.is_some()).await?;
            // This process gone mid-utterance: speech-dispatcher is told to stop too.
            let cancel = [program.as_os_str(), OsStr::new("-C")];
            run_program("spd-say", &program, &args, &text, &cancel, Some("spd")).await
        })
    }

    fn after_stop(&mut self) -> StopFuture {
        let program = self.program.clone();
        Box::pin(async move {
            // The stopped utterance's `spd-say` gone first (its guard kills it, waits for its
            // group and runs a cancel of its own): one still alive could hand
            // speech-dispatcher its text after the cancel. Retry even when a guard's own
            // cancel failed.
            // Snapshot only groups already gone before this cancel. A still-running
            // utterance could submit more speech after the dispatcher acknowledged it.
            let guards = wait_guards(SETTLE_TIMEOUT).await;
            let recover: Vec<_> = UNCONFIRMED
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .dispatchers
                .iter()
                .filter(|u| u.program == program && guard::group_gone(u.pgid, Duration::ZERO))
                .cloned()
                .collect();
            silence_spd(&program, SILENCE_TIMEOUT).await?;
            UNCONFIRMED
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .dispatchers
                .retain(|u| {
                    if recover.iter().any(|r| Arc::ptr_eq(r, u)) {
                        if let Some(entry) = &u.entry {
                            let _ = std::fs::remove_file(entry);
                        }
                        false
                    } else {
                        true
                    }
                });
            guards?;
            check_unconfirmed()
        })
    }
}

/// Most [`silence`] takes.
pub const SILENCE_MAX: Duration = Duration::from_secs(3);

/// The engines a speaker reports it plays with ([`Engine::name`], the `engine` of `twr speak
/// --control stdio`'s first line), as [`silence_engine`] takes them.
pub const ENGINE_NAMES: [&str; 5] = ["say", "avspeech", "spd", "command", "neural"];

/// Stops what the engine named `name` (one of [`ENGINE_NAMES`]: the one a speaker said it
/// played with) may still be playing on this machine outside a speaker process (`twr speech
/// silence --engine`), for a driver whose speaker ended without stopping cleanly (killed):
/// `spd` has speech-dispatcher, which plays the text and outlives `spd-say`, cancel what it
/// has (`spd-say -C` of `PATH`), and waits for that; one that is missing, fails or does not
/// finish within [`SILENCE_MAX`] is an error (not confirmed). The others play in a speaker's
/// process groups, which their guards kill the moment the speaker is gone ([`crate::guard`]),
/// or in the speaker's own process (AVSpeech, twr's voices): nothing to do. `Ok(true)`:
/// something was told to stop.
pub async fn silence_engine(name: &str) -> anyhow::Result<bool> {
    silence_engine_of(name, None).await
}

/// [`silence_engine`] for the speaker whose tracking directory is `live` ([`live_dir`] of
/// its `instance`; `twr speech silence --speaker`): first waits for the speaker's guards,
/// then runs the named engine's cancel if needed. A free entry for that engine with a
/// recorded process group can be recovered if a signal-0 check finds the group gone and
/// the cancel succeeds. Entries naming another engine do not affect this scan. A legacy
/// entry can be recovered only by a successful dispatcher cancel and only if this directory
/// has no evidence of another engine.
pub async fn silence_engine_of(name: &str, live: Option<&Path>) -> anyhow::Result<bool> {
    silence_engine_in(name, live, std::env::var_os("PATH").as_deref(), SILENCE_MAX).await
}

/// [`silence_engine_of`] with `path` as `$PATH`, within `limit`.
async fn silence_engine_in(
    name: &str,
    live: Option<&Path>,
    path: Option<&OsStr>,
    limit: Duration,
) -> anyhow::Result<bool> {
    if !ENGINE_NAMES.contains(&name) {
        bail!("speech engine {name:?}: one of {}", ENGINE_NAMES.join(", "));
    }
    let begun = tokio::time::Instant::now();
    let mut recover = Vec::new();
    let quiet = match live {
        Some(dir) => scan_quiet_dir(dir, limit * 2 / 3, Some((name, &mut recover))).await,
        None => Ok(()),
    };
    let cancelled = match name {
        "spd" => {
            let Some(program) = which("spd-say", path) else {
                bail!("spd-say not found on PATH: speech-dispatcher may still be speaking");
            };
            silence_spd(&program, limit.saturating_sub(begun.elapsed())).await?;
            true
        }
        _ => false,
    };
    for entry in recover {
        let _ = std::fs::remove_file(entry);
    }
    quiet?;
    if let Some(dir) = live {
        check_overflow(dir)?;
        let _ = std::fs::remove_dir(dir);
    }
    Ok(cancelled)
}

/// [`silence_engine`] for the engine `[speech]` names (`twr speech silence` without
/// `--engine`): `spd` is `spd`'s, and so is `auto` on Linux when `spd-say` is installed (it
/// plays the system's voices with it); any other engine has nothing to do.
pub async fn silence(cfg: &SpeechConfig) -> anyhow::Result<bool> {
    silence_of(cfg, None).await
}

/// [`silence`] for the speaker whose tracking directory is `live` ([`silence_engine_of`]).
pub async fn silence_of(cfg: &SpeechConfig, live: Option<&Path>) -> anyhow::Result<bool> {
    let path = std::env::var_os("PATH");
    let name = match cfg.engine {
        SpeechEngine::Say => "say",
        SpeechEngine::Spd => "spd",
        SpeechEngine::Avspeech => "avspeech",
        SpeechEngine::Command => "command",
        SpeechEngine::Auto if std::env::consts::OS == "macos" => "say",
        SpeechEngine::Auto
            if std::env::consts::OS == "linux" && which("spd-say", path.as_deref()).is_some() =>
        {
            "spd"
        }
        SpeechEngine::Auto => "command",
    };
    silence_engine_of(name, live).await
}

/// `program -C` (`spd-say -C`), waited for at most `limit`.
async fn silence_spd(program: &Path, limit: Duration) -> anyhow::Result<()> {
    let args = ["-C".to_string()];
    match tokio::time::timeout(
        limit,
        run_program("spd-say -C", program, &args, "", &[], None),
    )
    .await
    {
        Ok(r) => r,
        Err(_) => bail!(
            "spd-say -C did not finish within {limit:?}: speech-dispatcher may still be speaking"
        ),
    }
}

/// `[speech] command`: a program of yours and its arguments, run as given (no shell), with each
/// utterance on its stdin. The voice and rate are its own business.
#[derive(Debug, Clone)]
pub struct CommandEngine {
    program: PathBuf,
    args: Vec<String>,
}

impl CommandEngine {
    /// The program `argv[0]` with the arguments `argv[1..]`.
    pub fn new(argv: Vec<String>) -> anyhow::Result<CommandEngine> {
        let mut argv = argv.into_iter();
        let Some(program) = argv.next().filter(|p| !p.trim().is_empty()) else {
            bail!("speech.command: engine = \"command\" needs a program to run");
        };
        Ok(CommandEngine {
            program: program.into(),
            args: argv.collect(),
        })
    }
}

impl Engine for CommandEngine {
    fn name(&self) -> &str {
        "command"
    }

    fn speak(&mut self, chunk: &str, _prefs: &Prefs) -> SpeakFuture {
        let (program, args, text) = (self.program.clone(), self.args.clone(), chunk.to_string());
        Box::pin(async move {
            run_program(
                "speech command",
                &program,
                &args,
                &text,
                &[],
                Some("command"),
            )
            .await
        })
    }
}

/// The `avspeech` engine (macOS's AVSpeechSynthesizer, `twr-avspeech`).
fn avspeech() -> anyhow::Result<Box<dyn Engine>> {
    let avs = twr_avspeech::AvSpeech::new().map_err(|e| anyhow!("speech engine: {e}"))?;
    Ok(Box::new(AvSpeechEngine { avs: Arc::new(avs) }))
}

/// macOS's AVSpeechSynthesizer, in-process: it pauses at a word and goes on from there.
/// Completion is polled every [`twr_avspeech::POLL`].
#[derive(Debug)]
pub struct AvSpeechEngine {
    avs: Arc<twr_avspeech::AvSpeech>,
}

/// Stops an utterance of [`AvSpeechEngine`] whose future was dropped before it ended.
struct AvStop {
    avs: Arc<twr_avspeech::AvSpeech>,
    id: u64,
}

impl Drop for AvStop {
    fn drop(&mut self) {
        if !self.avs.finished(self.id) {
            self.avs.stop();
        }
    }
}

impl Engine for AvSpeechEngine {
    fn name(&self) -> &str {
        "avspeech"
    }

    fn speak(&mut self, chunk: &str, prefs: &Prefs) -> SpeakFuture {
        let avs = self.avs.clone();
        let (text, prefs) = (apple_text(chunk), prefs.clone());
        Box::pin(async move {
            let rate = (prefs.rate > 0).then_some(prefs.rate);
            let id = avs
                .speak(&text, prefs.voice.as_deref(), rate, prefs.volume)
                .map_err(|e| anyhow!("{e}"))?;
            let stop = AvStop { avs, id };
            while !stop.avs.finished(stop.id) {
                tokio::time::sleep(twr_avspeech::POLL).await;
            }
            Ok(())
        })
    }

    fn pause(&mut self) -> bool {
        self.avs.pause()
    }

    fn resume(&mut self) -> bool {
        self.avs.resume()
    }
}

/// What a [`FakeEngine`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum FakeEvent {
    /// Began saying a chunk with these prefs.
    Speak {
        /// The chunk.
        chunk: String,
        /// Its prefs.
        prefs: Prefs,
    },
    /// Said it to its end.
    Finished(String),
    /// Was stopped while saying it (its future dropped).
    Stopped(String),
    /// Paused in place (only with [`FakeEngine::with_native_pause`]).
    Paused,
    /// Went on.
    Resumed,
}

/// What a [`FakeEngine`] and its [`FakeHandle`]s share.
#[derive(Debug)]
struct FakeShared {
    events: Vec<FakeEvent>,
    fail_next: Option<String>,
    speaking: bool,
    /// [`Engine::after_stop`] fails with this (`spd-say -C` failed).
    fail_stop: Option<String>,
    /// How many times [`Engine::after_stop`] ran.
    stops: usize,
}

/// An engine that makes no sound, for tests: it records what it was asked ([`FakeHandle`]),
/// and says each chunk in a set time ([`FakeEngine::timed`], virtual under
/// `tokio::time::pause`) or when told ([`FakeEngine::manual`], [`FakeHandle::finish`]).
#[derive(Debug)]
pub struct FakeEngine {
    shared: Arc<Mutex<FakeShared>>,
    per_chunk: Option<Duration>,
    native_pause: bool,
    /// How long [`Engine::after_stop`] takes (`spd-say -C`'s wait).
    slow_stop: Option<Duration>,
    paused: tokio::sync::watch::Sender<bool>,
    finish: Arc<tokio::sync::Notify>,
}

/// A look into a [`FakeEngine`] (and a hand on it).
#[derive(Debug, Clone)]
pub struct FakeHandle {
    shared: Arc<Mutex<FakeShared>>,
    finish: Arc<tokio::sync::Notify>,
}

impl FakeEngine {
    /// Says each chunk in `per_chunk`.
    pub fn timed(per_chunk: Duration) -> (FakeEngine, FakeHandle) {
        Self::make(Some(per_chunk))
    }

    /// Says a chunk once [`FakeHandle::finish`] is called.
    pub fn manual() -> (FakeEngine, FakeHandle) {
        Self::make(None)
    }

    /// Pauses in place, like AVSpeech, instead of being stopped and restarted.
    pub fn with_native_pause(mut self) -> FakeEngine {
        self.native_pause = true;
        self
    }

    /// Takes `wait` to silence itself after a chunk was stopped ([`Engine::after_stop`]), as
    /// `spd-say -C` may.
    pub fn with_slow_stop(mut self, wait: Duration) -> FakeEngine {
        self.slow_stop = Some(wait);
        self
    }

    /// Fails to silence itself after a chunk was stopped ([`Engine::after_stop`]), as a
    /// `spd-say -C` that fails.
    pub fn with_failing_stop(self, error: &str) -> FakeEngine {
        self.lock().fail_stop = Some(error.to_string());
        self
    }

    fn make(per_chunk: Option<Duration>) -> (FakeEngine, FakeHandle) {
        let shared = Arc::new(Mutex::new(FakeShared {
            events: Vec::new(),
            fail_next: None,
            speaking: false,
            fail_stop: None,
            stops: 0,
        }));
        let finish = Arc::new(tokio::sync::Notify::new());
        let (paused, _) = tokio::sync::watch::channel(false);
        (
            FakeEngine {
                shared: shared.clone(),
                per_chunk,
                native_pause: false,
                slow_stop: None,
                paused,
                finish: finish.clone(),
            },
            FakeHandle { shared, finish },
        )
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeShared> {
        self.shared.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl FakeHandle {
    fn lock(&self) -> std::sync::MutexGuard<'_, FakeShared> {
        self.shared.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Everything it did, in order.
    pub fn events(&self) -> Vec<FakeEvent> {
        self.lock().events.clone()
    }

    /// The chunks it began saying, in order (a restarted chunk twice).
    pub fn spoken(&self) -> Vec<String> {
        self.lock()
            .events
            .iter()
            .filter_map(|e| match e {
                FakeEvent::Speak { chunk, .. } => Some(chunk.clone()),
                _ => None,
            })
            .collect()
    }

    /// The chunks it said to their end, in order.
    pub fn finished(&self) -> Vec<String> {
        self.lock()
            .events
            .iter()
            .filter_map(|e| match e {
                FakeEvent::Finished(c) => Some(c.clone()),
                _ => None,
            })
            .collect()
    }

    /// Whether it is saying a chunk now.
    pub fn speaking(&self) -> bool {
        self.lock().speaking
    }

    /// Ends the chunk being said ([`FakeEngine::manual`]); with none, the next one ends at once.
    pub fn finish(&self) {
        self.finish.notify_one();
    }

    /// The next chunk fails with `error`.
    pub fn fail_next(&self, error: &str) {
        self.lock().fail_next = Some(error.to_string());
    }

    /// Its stops ([`Engine::after_stop`]) fail with `error` from now on (`None`: they work).
    pub fn fail_stops(&self, error: Option<&str>) {
        self.lock().fail_stop = error.map(str::to_string);
    }

    /// How many times its stop ([`Engine::after_stop`]) ran.
    pub fn stops(&self) -> usize {
        self.lock().stops
    }
}

/// Records [`FakeEvent::Stopped`] for a chunk whose future was dropped before it ended.
struct FakeStop {
    shared: Arc<Mutex<FakeShared>>,
    chunk: String,
    done: bool,
}

impl Drop for FakeStop {
    fn drop(&mut self) {
        let mut s = self.shared.lock().unwrap_or_else(|p| p.into_inner());
        s.speaking = false;
        let chunk = std::mem::take(&mut self.chunk);
        s.events.push(if self.done {
            FakeEvent::Finished(chunk)
        } else {
            FakeEvent::Stopped(chunk)
        });
    }
}

impl Engine for FakeEngine {
    fn name(&self) -> &str {
        "fake"
    }

    fn speak(&mut self, chunk: &str, prefs: &Prefs) -> SpeakFuture {
        let fail = {
            let mut s = self.lock();
            s.events.push(FakeEvent::Speak {
                chunk: chunk.to_string(),
                prefs: prefs.clone(),
            });
            s.fail_next.take()
        };
        self.paused.send_replace(false);
        let (shared, chunk) = (self.shared.clone(), chunk.to_string());
        let (per_chunk, finish) = (self.per_chunk, self.finish.clone());
        let mut paused = self.paused.subscribe();
        Box::pin(async move {
            if let Some(e) = fail {
                bail!("{e}");
            }
            shared.lock().unwrap_or_else(|p| p.into_inner()).speaking = true;
            let mut stop = FakeStop {
                shared,
                chunk,
                done: false,
            };
            match per_chunk {
                None => finish.notified().await,
                Some(mut left) => loop {
                    if *paused.borrow_and_update() {
                        if paused.changed().await.is_err() {
                            futures::future::pending::<()>().await;
                        }
                        continue;
                    }
                    let start = tokio::time::Instant::now();
                    tokio::select! {
                        _ = tokio::time::sleep(left) => break,
                        _ = paused.changed() => left = left.saturating_sub(start.elapsed()),
                    }
                },
            }
            stop.done = true;
            Ok(())
        })
    }

    fn pause(&mut self) -> bool {
        if !self.native_pause || !self.lock().speaking {
            return false;
        }
        self.paused.send_replace(true);
        self.lock().events.push(FakeEvent::Paused);
        true
    }

    fn resume(&mut self) -> bool {
        if !self.native_pause || !*self.paused.borrow() {
            return false;
        }
        self.paused.send_replace(false);
        self.lock().events.push(FakeEvent::Resumed);
        true
    }

    fn after_stop(&mut self) -> StopFuture {
        let wait = self.slow_stop;
        let fail = {
            let mut s = self.lock();
            s.stops += 1;
            s.fail_stop.clone()
        };
        Box::pin(async move {
            if let Some(w) = wait {
                tokio::time::sleep(w).await;
            }
            match fail {
                Some(e) => bail!("{e}"),
                None => Ok(()),
            }
        })
    }

    /// No program: nothing to wait for (and nothing of other tests' programs).
    fn settled(&mut self) -> StopFuture {
        Box::pin(async { Ok(()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program at `dir/name` that records its arguments (one per line) in `name.args` and its
    /// stdin in `name.stdin`, then exits 0.
    fn recorder(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        crate::test_support::install(
            &p,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$0.args\"\nprintf -- '--\\n' >> \"$0.args\"\ncat >> \"$0.stdin\"\n",
        );
        p
    }

    fn read(p: &Path, ext: &str) -> String {
        std::fs::read_to_string(format!("{}.{ext}", p.display())).unwrap_or_default()
    }

    fn prefs(voice: Option<&str>, rate: u32, volume: f32) -> Prefs {
        Prefs {
            voice: voice.map(str::to_string),
            rate,
            volume,
            ..Prefs::default()
        }
    }

    /// A text that looks like options goes to stdin, never into the arguments.
    const SNEAKY: &str = "-o /tmp/x --help; rm -rf ~";

    #[tokio::test]
    async fn say_gets_its_text_on_stdin_and_only_fixed_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let p = recorder(dir.path(), "say");
        let mut e = SayEngine::with_program(&p);
        e.speak(SNEAKY, &prefs(Some("Ava"), 200, 0.5))
            .await
            .unwrap();
        e.speak("plain", &Prefs::default()).await.unwrap();
        // No arguments at all the second time (printf then prints one empty line).
        assert_eq!(read(&p, "args"), "-v\nAva\n-r\n200\n--\n\n--\n");
        assert_eq!(read(&p, "stdin"), format!("{SNEAKY}\nplain\n"));
    }

    #[tokio::test]
    async fn spd_waits_reads_stdin_and_maps_rate_and_volume() {
        let dir = tempfile::tempdir().unwrap();
        let p = recorder(dir.path(), "spd-say");
        let mut e = SpdEngine::with_program(&p);
        e.speak(SNEAKY, &prefs(Some("female1"), 500, 0.5))
            .await
            .unwrap();
        e.speak("plain", &Prefs::default()).await.unwrap();
        assert_eq!(
            read(&p, "args"),
            "-w\n-e\n-y\nfemale1\n-r\n100\n-i\n0\n--\n-w\n-e\n-i\n100\n--\n"
        );
        assert_eq!(read(&p, "stdin"), format!(" {SNEAKY}\n plain\n"));
        // A text that is a speech-dispatcher command in pipe mode reaches it as text.
        e.speak("!-!CANCEL ALL", &Prefs::default()).await.unwrap();
        assert!(read(&p, "stdin").ends_with("\n !-!CANCEL ALL\n"));
        assert_eq!(spd_text("!-!x"), " !-!x");
        assert_eq!(apple_text("a [[volm 0]] b [[[x"), "a [ [volm 0]] b [ [ [x");
        e.after_stop().await.unwrap();
        assert!(read(&p, "args").ends_with("--\n-C\n--\n"));
        assert_eq!(
            (spd_rate(80), spd_rate(175), spd_rate(9999)),
            (-100, 0, 100)
        );
        assert_eq!((spd_volume(0.0), spd_volume(1.0)), (-100, 100));
    }

    #[tokio::test]
    async fn a_command_gets_its_own_arguments_and_the_text_on_stdin() {
        let dir = tempfile::tempdir().unwrap();
        let p = recorder(dir.path(), "my-tts");
        let mut e = CommandEngine::new(vec![
            p.display().to_string(),
            "--fast".into(),
            "$HOME".into(),
        ])
        .unwrap();
        e.speak(SNEAKY, &prefs(Some("Ava"), 200, 1.0))
            .await
            .unwrap();
        // No shell: `$HOME` is passed as written.
        assert_eq!(read(&p, "args"), "--fast\n$HOME\n--\n");
        assert_eq!(read(&p, "stdin"), format!("{SNEAKY}\n"));
        assert!(CommandEngine::new(vec![]).is_err());
    }

    #[tokio::test]
    async fn a_failing_or_missing_program_is_an_error_with_its_words() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("say");
        crate::test_support::install(
            &p,
            "#!/bin/sh\necho 'Voice `Nobody` not found.' >&2\nexit 1\n",
        );
        let e = SayEngine::with_program(&p)
            .speak("hi", &Prefs::default())
            .await
            .unwrap_err();
        assert!(e.to_string().contains("Voice `Nobody` not found."), "{e}");
        let e = SayEngine::with_program(dir.path().join("nope"))
            .speak("hi", &Prefs::default())
            .await
            .unwrap_err();
        assert!(e.to_string().contains("not found"), "{e}");
    }

    /// The guard of this test binary's utterances ([`test_guard`], [`guard_command`]): runs
    /// the guard when the binary is started as one, else nothing.
    #[test]
    fn guard_entry() {
        crate::guard::test_entry();
    }

    #[tokio::test]
    async fn dropping_the_future_kills_the_program_and_its_group() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("slow");
        let pids = dir.path().join("pids");
        // The program starts a child of its own (same group), records both ids, and waits.
        crate::test_support::install(
            &p,
            format!(
                "#!/bin/sh\nsleep 30 &\necho $$ $! > {}\nwait\n",
                pids.display()
            ),
        );
        let mut e = CommandEngine::new(vec![p.display().to_string()]).unwrap();
        let fut = e.speak("hi", &Prefs::default());
        let task = tokio::spawn(fut);
        let mut ids = String::new();
        for _ in 0..200 {
            ids = std::fs::read_to_string(&pids).unwrap_or_default();
            if ids.ends_with('\n') {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let ids: Vec<i32> = ids.split_whitespace().map(|s| s.parse().unwrap()).collect();
        assert_eq!(ids.len(), 2, "{ids:?}");
        task.abort();
        let _ = task.await;
        // The stop settles once its guard said the group is gone.
        e.settled().await.unwrap();
        assert!(!group_alive(ids[0]), "still running: {ids:?}");
    }

    async fn wait_for_pgid_record(path: &Path, pgid: libc::pid_t) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let text = std::fs::read_to_string(path).unwrap();
                if guard::recorded_pgid(&text) == Some(pgid) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the guard recorded the program group");
    }

    /// Whether a process of group `pgid` is still there (a zombie counts until reaped).
    fn group_alive(pgid: i32) -> bool {
        // SAFETY: signal 0 only checks; a negative pid names the group.
        unsafe { libc::kill(-pgid, 0) == 0 }
    }

    /// Waits up to `limit` for `pid`'s file to hold a pid: that pid.
    async fn pid_in(path: &Path, limit: Duration) -> i32 {
        let until = tokio::time::Instant::now() + limit;
        loop {
            if let Some(pid) = std::fs::read_to_string(path)
                .ok()
                .filter(|s| s.ends_with('\n'))
                .and_then(|s| s.trim().parse().ok())
            {
                return pid;
            }
            assert!(tokio::time::Instant::now() < until, "no pid in {path:?}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// As a SIGKILL of this process would leave `run`: its end of the guard's socket closed
    /// without a stop, and the program's stdin and stderr with it; nothing else done. The
    /// guard, to wait for.
    fn vanish(mut run: Watched) -> tokio::process::Child {
        let mut guard = run.guard.take().unwrap();
        drop(guard.stdin.take());
        drop(guard.stderr.take());
        run.done = true;
        drop(run);
        guard
    }

    /// The parent of process `pid` (`ps`).
    fn parent_of(pid: i32) -> i32 {
        let out = std::process::Command::new("ps")
            .args(["-o", "ppid=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
    }

    /// The speaker gone mid-utterance (its end of the guard's socket closed, as a SIGKILL
    /// closes it): the guard, the program's parent and outside its group, kills that group
    /// (the program, which ignores SIGTERM, and its own child), and only it: another group of
    /// this process's is untouched. Then the cancel runs, and the entry says `confirmed`.
    #[tokio::test]
    async fn the_guard_kills_its_programs_group_once_the_speaker_is_gone() {
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        let dir = tempfile::tempdir().unwrap();
        let synth = dir.path().join("synth");
        let pid = dir.path().join("pid");
        crate::test_support::install(
            &synth,
            format!(
                "#!/bin/sh\ntrap '' TERM\nsleep 300 &\necho $$ > {}\nwait\n",
                pid.display()
            ),
        );
        let cancel = recorder(dir.path(), "cancel");
        let mut other = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let live = dir.path().join("live");
        let entry = Live::create(&live, "command").unwrap();
        let path = entry.path.clone();
        let mut run = Watched::spawn(
            &synth,
            &[],
            &[cancel.as_os_str(), OsStr::new("-C")],
            Some(entry),
            false,
        )
        .await
        .unwrap();
        let synth_pid = pid_in(&pid, Duration::from_secs(10)).await;
        let guard_pid = run.guard().id().unwrap() as i32;
        assert_eq!(parent_of(synth_pid), guard_pid, "the guard's child");
        // SAFETY: getpgid only reads.
        unsafe {
            assert_eq!(libc::getpgid(synth_pid), synth_pid, "its own group");
            assert_ne!(
                libc::getpgid(guard_pid),
                synth_pid,
                "the guard is out of it"
            );
            assert_ne!(
                libc::getpgid(synth_pid),
                libc::getpgrp(),
                "not this process's"
            );
        }
        wait_for_pgid_record(&path, synth_pid).await;
        assert_eq!(look(&path), Look::Held, "only the guard holds it");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("engine command\nnew\nstarted\npgid {synth_pid}\n")
        );
        let begun = std::time::Instant::now();
        let mut g = vanish(run);
        let status = tokio::time::timeout(Duration::from_secs(5), g.wait())
            .await
            .expect("the guard ended")
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL), "as its program ended");
        assert!(!group_alive(synth_pid), "the group's own child is gone too");
        assert!(
            begun.elapsed() < Duration::from_secs(1),
            "{:?}",
            begun.elapsed()
        );
        assert_eq!(read(&cancel, "args"), "-C\n--\n", "the cancel ran");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("engine command\nnew\nstarted\npgid {synth_pid}\nconfirmed\n")
        );
        assert!(
            other.try_wait().unwrap().is_none(),
            "another group signalled"
        );
        other.kill().unwrap();
        other.wait().unwrap();
        assert_eq!(look(&path), Look::Over);
        assert!(!path.exists());
    }

    /// A fake `spd-say` that hands its text on late: an utterance (`-w -e`) reads its line,
    /// logs `start`, then, ignoring SIGTERM, waits for `<it>.go` and logs `said` (speech
    /// that would reach speech-dispatcher). `-C` logs `cancel`, then makes `<it>.go` (an
    /// utterance still alive hands its text on after the cancel) and takes `cancel_secs` to
    /// end.
    fn late_spd(dir: &Path, cancel_secs: &str) -> PathBuf {
        let p = dir.join("spd-say");
        crate::test_support::install(
            &p,
            format!(
                "#!/bin/sh\nif [ \"$1\" = -C ]; then\n  echo cancel >> \"$0.log\"\n  touch \"$0.go\"\n  sleep {cancel_secs}\n  exit 0\nfi\ntrap '' TERM\nread -r line\necho start >> \"$0.log\"\nwhile [ ! -f \"$0.go\" ]; do sleep 0.02; done\necho said >> \"$0.log\"\n"
            ),
        );
        p
    }

    /// Waits up to 10 s for `<p>.log` to hold `line`.
    async fn logged(p: &Path, line: &str) {
        for _ in 0..1000 {
            if read(p, "log").lines().any(|l| l == line) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{line:?} never logged: {:?}", read(p, "log"));
    }

    /// The speaker gone mid-utterance: the guard kills the utterance's `spd-say` and waits
    /// for it to be gone before its `spd-say -C`, so nothing it would hand on comes after the
    /// cancel (cancelling first, it would hand its text on as the cancel runs).
    #[tokio::test]
    async fn the_guard_kills_the_utterance_before_it_cancels() {
        let dir = tempfile::tempdir().unwrap();
        let spd = late_spd(dir.path(), "0.3");
        let mut run = Watched::spawn(&spd, &[], &[spd.as_os_str(), OsStr::new("-C")], None, false)
            .await
            .unwrap();
        let mut stdin = run.guard().stdin.take().unwrap();
        stdin.write_all(b" hello\n").await.unwrap();
        logged(&spd, "start").await;
        let mut g = vanish(run);
        tokio::time::timeout(Duration::from_secs(5), g.wait())
            .await
            .expect("the guard ended")
            .unwrap();
        // Time for an utterance still alive to hand its text on.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            read(&spd, "log"),
            "start\ncancel\n",
            "nothing after the cancel"
        );
    }

    #[tokio::test]
    async fn an_unsuccessful_dispatcher_exit_cancels_the_handoff() {
        for (cancel, expected) in [
            ("exit 0", Some(true)),
            ("exit 8", Some(false)),
            ("exec sleep 300", Some(false)),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let spd = dir.path().join("spd-say");
            crate::test_support::install(
                &spd,
                format!(
                    "#!/bin/sh\nif [ \"$1\" = -C ]; then echo cancel >> \"$0.log\"; {cancel}; fi\nread -r line\necho \"submitted: $line\" >> \"$0.log\"\nexit 7\n"
                ),
            );
            let entry = Live::create(&dir.path().join("live"), "spd").unwrap();
            let entry_path = entry.path.clone();
            let mut run = Watched::spawn(
                &spd,
                &["-w".into(), "-e".into()],
                &[spd.as_os_str(), OsStr::new("-C")],
                Some(entry),
                false,
            )
            .await
            .unwrap();
            let mut stdin = run.guard().stdin.take().unwrap();
            stdin.write_all(b"hello\n").await.unwrap();
            drop(stdin);
            assert!(
                run.control
                    .wait(Some(Duration::from_secs(5)), |s| s.outcome.is_some())
                    .await
            );
            assert_eq!(run.control.said.outcome, expected);
            let mut child = run.guard.take().unwrap();
            run.done = true;
            assert_eq!(child.wait().await.unwrap().code(), Some(7));
            assert_eq!(read(&spd, "log"), "submitted: hello\ncancel\n");
            let record = std::fs::read_to_string(entry_path).unwrap();
            assert_eq!(
                guard::last_record(&record),
                if expected == Some(true) {
                    Some("confirmed")
                } else {
                    Some("unconfirmed")
                }
            );
        }
    }

    #[tokio::test]
    async fn dispatcher_playback_waits_past_the_scoped_silence_deadline() {
        // Isolate the synthetic dying guard from the process-wide guard list in other tests.
        const CHILD: &str = "TWR_TEST_DISPATCHER_GUARD_WAIT";
        if std::env::var_os(CHILD).is_none() {
            let output = tokio::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "engine::tests::dispatcher_playback_waits_past_the_scoped_silence_deadline",
                ])
                .env(CHILD, "1")
                .output()
                .await
                .unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("spd-say");
        crate::test_support::install(
            &program,
            r#"#!/bin/sh
cat >/dev/null
echo next > "$0.log"
"#,
        );
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        DYING.lock().unwrap().push(Dying {
            control: Control {
                sock: ours,
                said: Said::default(),
            },
            entry: None,
            dispatcher: Some(program.clone()),
            guard: None,
        });
        tokio::time::pause();
        let mut engine = SpdEngine::with_program(&program);
        let next = engine.speak("next", &Prefs::default());
        tokio::pin!(next);
        tokio::select! {
            result = &mut next => panic!("playback finished while a dispatcher guard was pending: {result:?}"),
            () = tokio::time::sleep(SILENCE_MAX + Duration::from_millis(100)) => {}
        }
        assert!(!program.with_extension("log").exists());
        theirs.write_all(guard::CONFIRMED.as_bytes()).unwrap();
        next.await.unwrap();
        assert_eq!(read(&program, "log"), "next\n");
    }

    #[tokio::test]
    async fn a_failed_dispatcher_exit_waits_for_the_guard_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let spd = dir.path().join("spd-say");
        crate::test_support::install(
            &spd,
            "#!/bin/sh\nif [ \"$1\" = -C ]; then\n  echo cancel > \"$0.log\"\n  while [ ! -f \"$0.release\" ]; do sleep 0.01; done\n  exit 0\nfi\nexit 7\n",
        );
        let live = dir.path().join("live");
        let entry = Live::create(&live, "spd").unwrap();
        let record = entry.path.clone();
        let cancel = [spd.as_os_str(), OsStr::new("-C")];
        let mut run = Watched::spawn(&spd, &[], &cancel, Some(entry), false)
            .await
            .unwrap();
        logged(&spd, "cancel").await;
        let early = tokio::time::timeout(END_WAIT + Duration::from_millis(50), run.ended()).await;
        std::fs::write(spd.with_extension("release"), "").unwrap();
        assert!(
            early.is_err(),
            "a new utterance could start before the cancel"
        );
        assert!(matches!(run.ended().await, Ended::Exited(raw) if raw == 7 << 8));
        let record = std::fs::read_to_string(record).unwrap();
        assert_eq!(guard::last_record(&record), Some("confirmed"));
        run.guard().wait().await.unwrap();
        run.done = true;
    }

    #[tokio::test]
    async fn a_failed_guard_cancel_is_unconfirmed_until_a_successful_silence() {
        let dir = tempfile::tempdir().unwrap();
        let spd = dir.path().join("spd-say");
        crate::test_support::install(
            &spd,
            "#!/bin/sh\nif [ \"$1\" = -C ]; then exit 7; fi\necho start > \"$0.log\"\nexec sleep 300\n",
        );
        let live = dir.path().join("live");
        let entry = Live::create(&live, "spd").unwrap();
        let entry_path = entry.path.clone();
        let cancel = [spd.as_os_str(), OsStr::new("-C")];
        let mut run = Watched::spawn(&spd, &[], &cancel, Some(entry), false)
            .await
            .unwrap();
        logged(&spd, "start").await;
        run.control.stop();
        assert!(
            run.control
                .wait(Some(Duration::from_secs(5)), |s| s.outcome.is_some())
                .await
        );
        assert_eq!(run.control.said.outcome, Some(false));
        let mut child = run.guard.take().unwrap();
        run.done = true;
        child.wait().await.unwrap();
        let record = std::fs::read_to_string(&entry_path).unwrap();
        assert_eq!(guard::last_record(&record), Some("unconfirmed"));
        let pgid = guard::recorded_pgid(&record).expect("the guard recorded the program group");
        assert!(guard::group_gone(pgid, Duration::ZERO));
        let path = Some(dir.path().as_os_str());
        let limit = Duration::from_secs(3);
        assert!(!silence_engine_in("say", Some(&live), path, limit)
            .await
            .unwrap());
        assert!(
            entry_path.exists(),
            "another engine cannot remove the entry"
        );
        assert!(silence_engine_in("spd", Some(&live), path, limit)
            .await
            .is_err());
        assert!(entry_path.exists(), "a failed cancel keeps the entry");

        // A guard killed after its program ended also leaves a recoverable entry.
        let started = Live::create(&live, "spd").unwrap();
        let started_path = started.path.clone();
        drop(started);
        std::fs::write(
            &started_path,
            format!("engine spd\nnew\nstarted\npgid {pgid}\n"),
        )
        .unwrap();
        crate::test_support::install(&spd, "#!/bin/sh\nexit 0\n");
        assert!(silence_engine_in("spd", Some(&live), path, limit)
            .await
            .unwrap());
        assert!(!entry_path.exists());
        assert!(!started_path.exists());
        assert!(!live.exists());

        // The same gone group in an old entry can be recovered if the engine is
        // unambiguous. A foreign engine's held entry is skipped but makes it ambiguous.
        let other = Live::create(&live, "command").unwrap();
        let legacy = live.join("legacy.lock");
        std::fs::write(&legacy, format!("new\nstarted\npgid {pgid}\n")).unwrap();
        let err = silence_engine_in("spd", Some(&live), path, limit)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("0 still running, 1 that"), "{err}");
        assert!(legacy.exists());
        assert!(other.path.exists());
        std::fs::remove_file(&other.path).unwrap();
        drop(other);
        assert!(silence_engine_in("say", Some(&live), path, limit)
            .await
            .is_err());
        assert!(
            legacy.exists(),
            "without a dispatcher cancel, the legacy entry stays"
        );
        crate::test_support::install(&spd, "#!/bin/sh\nexit 7\n");
        assert!(silence_engine_in("spd", Some(&live), path, limit)
            .await
            .is_err());
        assert!(
            legacy.exists(),
            "a failed dispatcher cancel keeps the legacy entry"
        );
        crate::test_support::install(&spd, "#!/bin/sh\nexit 0\n");
        assert!(silence_engine_in("spd", Some(&live), path, limit)
            .await
            .unwrap());
        assert!(!live.exists());
    }

    #[tokio::test]
    async fn engine_scoped_silence_caps_ambiguous_legacy_entries() {
        let dir = tempfile::tempdir().unwrap();
        let other = Live::create(dir.path(), "command").unwrap();
        for i in 0..MAX_UNCONFIRMED + 3 {
            std::fs::write(dir.path().join(format!("{i}.lock")), "new\nstarted\n").unwrap();
        }
        let error = silence_engine_in("say", Some(dir.path()), None, Duration::from_millis(100))
            .await
            .unwrap_err();
        assert!(error
            .to_string()
            .contains(&format!("{} of the speaker's", MAX_UNCONFIRMED + 3)));
        assert_eq!(
            entries(&read_names(dir.path()).unwrap()).len(),
            MAX_UNCONFIRMED + 1
        );
        assert!(other.path.exists());
    }

    #[tokio::test]
    async fn overflow_stays_unconfirmed_after_the_retained_entries_recover() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        std::fs::create_dir(&live).unwrap();
        // SAFETY: reads this test's own process group, which remains live.
        let pgid = unsafe { libc::getpgrp() };
        let oldest = live.join("oldest.lock");
        std::fs::write(&oldest, format!("engine say\nnew\nstarted\npgid {pgid}\n")).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&oldest)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(30))
            .unwrap();
        let paths: Vec<_> = (0..MAX_UNCONFIRMED)
            .map(|i| live.join(format!("{i}.lock")))
            .collect();
        for path in &paths {
            std::fs::write(path, "engine say\nnew\nstarted\n").unwrap();
        }
        let limit = Duration::from_millis(100);
        assert!(silence_engine_in("say", Some(&live), None, limit)
            .await
            .is_err());
        assert!(!oldest.exists());
        assert!(live.join(OVERFLOW).exists());

        assert!(guard::group_gone(libc::pid_t::MAX, Duration::ZERO));
        for path in &paths {
            std::fs::write(
                path,
                format!("engine say\nnew\nstarted\npgid {}\n", libc::pid_t::MAX),
            )
            .unwrap();
        }
        let error = silence_engine_in("say", Some(&live), None, limit)
            .await
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("unresolved records were discarded"));
        assert!(paths.iter().all(|path| !path.exists()));
        sweep(dir.path(), &dir.path().join("new-speaker"));
        assert!(quiet_dir(&live, limit).await.is_err());
    }

    #[tokio::test]
    async fn startup_prunes_old_overflow_directories_without_confirming_silence() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path();
        let speaker = |i| parent.join(format!("{i:032x}"));
        for i in 0..=MAX_SPEAKERS {
            let live = speaker(i);
            std::fs::create_dir(&live).unwrap();
            std::fs::File::create(live.join(OVERFLOW)).unwrap();
        }
        std::fs::File::open(speaker(0))
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(30))
            .unwrap();
        std::fs::File::open(speaker(1))
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(20))
            .unwrap();
        let active = Live::create(&speaker(MAX_SPEAKERS + 1), "command").unwrap();
        let recoverable = speaker(MAX_SPEAKERS + 2);
        std::fs::create_dir(&recoverable).unwrap();
        std::fs::write(
            recoverable.join("recoverable.lock"),
            format!("engine say\nnew\nstarted\npgid {}\n", libc::pid_t::MAX),
        )
        .unwrap();
        std::fs::File::open(&recoverable)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(40))
            .unwrap();
        let unrelated = speaker(MAX_SPEAKERS + 3);
        sweep(parent, &unrelated);

        assert!(!speaker(0).exists());
        assert!(!speaker(1).exists());
        for i in 2..=MAX_SPEAKERS {
            assert!(speaker(i).join(OVERFLOW).exists());
        }
        assert_eq!(look(&active.path), Look::Held);
        let limit = Duration::from_millis(50);
        assert!(recoverable.exists());
        assert!(!silence_engine_in("say", Some(&recoverable), None, limit)
            .await
            .unwrap());
        let error = silence_engine_in("say", Some(&speaker(0)), None, limit)
            .await
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("unresolved records were discarded"));
        assert!(!silence_engine_in("say", Some(&unrelated), None, limit)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn a_full_ledger_rotates_without_exempting_earlier_speakers() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path();
        let ledger = parent.join(DISCARDED_SPEAKERS);
        let speaker = |i| parent.join(format!("{i:032x}"));
        let full: String = (0..MAX_DISCARDED_BYTES / 33)
            .map(|i| format!("{i:032x}\n"))
            .collect();
        let old = speaker(0);
        let unproven = speaker(4096);
        std::fs::create_dir(&unproven).unwrap();
        std::fs::write(&ledger, &full).unwrap();
        assert!(check_overflow(&unproven).is_err());
        record_discarded_speaker(parent, speaker_id(&unproven).unwrap()).unwrap();
        assert_eq!(
            std::fs::metadata(&ledger).unwrap().len(),
            GENERATION_LINE_BYTES as u64
        );
        assert!(check_overflow(&old).is_err());
        assert!(check_overflow(&unproven).is_err());
        assert!(mark_speaker_generation(parent, &unproven).is_err());

        let fresh = speaker(4097);
        mark_speaker_generation(parent, &fresh).unwrap();
        for _ in 0..2 {
            quiet_dir(&fresh, Duration::ZERO).await.unwrap();
        }
        std::fs::File::create(fresh.join(OVERFLOW)).unwrap();
        discard_inactive_speaker(parent, &fresh).unwrap();
        assert!(!fresh.exists());
        assert!(DiscardedSpeakers::read(&ledger)
            .unwrap()
            .unwrap()
            .contains(speaker_id(&fresh).unwrap()));
        assert!(quiet_dir(&fresh, Duration::ZERO).await.is_err());

        let before_rotation = speaker(4098);
        mark_speaker_generation(parent, &before_rotation).unwrap();
        let header = std::fs::read_to_string(&ledger).unwrap();
        std::fs::write(
            &ledger,
            format!("{}\n{full}", header.lines().next().unwrap()),
        )
        .unwrap();
        record_discarded_speaker(parent, speaker_id(&unproven).unwrap()).unwrap();
        assert!(quiet_dir(&before_rotation, Duration::ZERO).await.is_err());
        let after_rotation = speaker(4099);
        mark_speaker_generation(parent, &after_rotation).unwrap();
        quiet_dir(&after_rotation, Duration::ZERO).await.unwrap();
    }

    #[test]
    fn pruning_repairs_a_torn_or_legacy_wildcard_ledger() {
        for torn in [
            format!("{:032x}\n{:031x}", 0, 1),
            ALL_SPEAKERS_DISCARDED.into(),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let parent = dir.path();
            let ledger = parent.join(DISCARDED_SPEAKERS);
            let speaker = |i| parent.join(format!("{i:032x}"));
            let pruned = speaker(2);
            std::fs::write(&ledger, torn).unwrap();
            std::fs::create_dir(&pruned).unwrap();
            std::fs::File::create(pruned.join(OVERFLOW)).unwrap();

            assert!(check_overflow(&speaker(3)).is_err());
            discard_inactive_speaker(parent, &pruned).unwrap();
            assert!(!pruned.exists());
            let repaired = DiscardedSpeakers::read(&ledger).unwrap().unwrap();
            assert!(repaired.generation.is_some());
            assert!(repaired.ids.is_empty());
            for i in 0..4 {
                let error = check_overflow(&speaker(i)).unwrap_err();
                assert!(error
                    .to_string()
                    .contains("unresolved records were discarded"));
            }
            let fresh = speaker(4);
            mark_speaker_generation(parent, &fresh).unwrap();
            check_overflow(&fresh).unwrap();
            std::fs::write(fresh.join(SPEAKER_GENERATION), "torn").unwrap();
            assert!(check_overflow(&fresh).is_err());
        }
    }

    #[test]
    fn a_fresh_speaker_repairs_a_wildcard_without_waiting_for_a_prune() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path();
        let ledger = parent.join(DISCARDED_SPEAKERS);
        std::fs::write(ledger, ALL_SPEAKERS_DISCARDED).unwrap();
        let earlier = parent.join(format!("{:032x}", 1));
        let fresh = parent.join(format!("{:032x}", 2));
        mark_speaker_generation(parent, &fresh).unwrap();
        assert!(check_overflow(&earlier).is_err());
        check_overflow(&fresh).unwrap();
    }

    #[tokio::test]
    async fn startup_and_per_speaker_caps_preserve_bounded_recovery_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let spd = dir.path().join("spd-say");
        crate::test_support::install(&spd, "#!/bin/sh\nexit 0\n");
        for sweep_first in [false, true] {
            let live = dir.path().join("live");
            std::fs::create_dir(&live).unwrap();
            for i in 0..MAX_RECOVERABLE {
                std::fs::write(
                    live.join(format!("recoverable-{i}.lock")),
                    format!("engine spd\nnew\nstarted\npgid {}\n", libc::pid_t::MAX),
                )
                .unwrap();
            }
            for i in 0..MAX_UNCONFIRMED {
                std::fs::write(
                    live.join(format!("uncertain-{i}.lock")),
                    "engine spd\nnew\nstarted\n",
                )
                .unwrap();
            }
            let cap = || {
                if sweep_first {
                    sweep(dir.path(), &dir.path().join("own"));
                } else {
                    cap_dir(&live);
                }
            };
            cap();
            assert!(!live.join(OVERFLOW).exists());
            assert_eq!(
                entries(&read_names(&live).unwrap()).len(),
                MAX_RECOVERABLE + MAX_UNCONFIRMED
            );
            for i in 0..MAX_UNCONFIRMED {
                std::fs::remove_file(live.join(format!("uncertain-{i}.lock"))).unwrap();
            }
            assert!(silence_engine_in(
                "spd",
                Some(&live),
                Some(dir.path().as_os_str()),
                SILENCE_MAX
            )
            .await
            .unwrap());
            assert!(!live.exists());
        }

        let live = dir.path().join("live");
        std::fs::create_dir(&live).unwrap();
        for i in 0..=MAX_RECOVERABLE {
            std::fs::write(
                live.join(format!("recoverable-{i}.lock")),
                format!("engine spd\nnew\nstarted\npgid {}\n", libc::pid_t::MAX),
            )
            .unwrap();
        }
        cap_dir(&live);
        assert_eq!(entries(&read_names(&live).unwrap()).len(), MAX_RECOVERABLE);
        assert!(live.join(OVERFLOW).exists());
    }

    #[tokio::test]
    async fn recovery_candidates_do_not_displace_the_oldest_unconfirmed_entry() {
        let dir = tempfile::tempdir().unwrap();
        let spd = dir.path().join("spd-say");
        crate::test_support::install(&spd, "#!/bin/sh\nexit 0\n");
        let live = dir.path().join("live");
        std::fs::create_dir(&live).unwrap();
        let oldest = live.join("oldest.lock");
        std::fs::write(&oldest, "engine spd\nnew\nstarted\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&oldest)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(30))
            .unwrap();
        assert!(guard::group_gone(libc::pid_t::MAX, Duration::ZERO));
        for i in 0..MAX_UNCONFIRMED {
            std::fs::write(
                live.join(format!("{i}.lock")),
                format!("engine spd\nnew\nstarted\npgid {}\n", libc::pid_t::MAX),
            )
            .unwrap();
        }
        assert!(silence_engine_in(
            "spd",
            Some(&live),
            Some(dir.path().as_os_str()),
            Duration::from_secs(3)
        )
        .await
        .is_err());
        assert_eq!(read_names(&live).unwrap(), [oldest]);
    }

    #[tokio::test]
    async fn a_speakers_dispatcher_cancel_recovers_its_unconfirmed_utterance() {
        // The speaker accounts for its whole process. Keep this test's failed cancel
        // isolated from the other engine tests.
        const CHILD: &str = "TWR_TEST_RECOVER_DISPATCHER";
        if std::env::var_os(CHILD).is_none() {
            let output = tokio::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "engine::tests::a_speakers_dispatcher_cancel_recovers_its_unconfirmed_utterance",
                ])
                .env(CHILD, "1")
                .output()
                .await
                .unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr),
            );
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let spd = dir.path().join("spd-say");
        crate::test_support::install(
            &spd,
            "#!/bin/sh\nif [ \"$1\" = -C ]; then [ -f \"$0.ok\" ]; exit $?; fi\necho start > \"$0.log\"\nexec sleep 300\n",
        );
        let live = dir.path().join("live");
        let entry = Live::create(&live, "spd").unwrap();
        let entry_path = entry.path.clone();
        let run = Watched::spawn(
            &spd,
            &[],
            &[spd.as_os_str(), OsStr::new("-C")],
            Some(entry),
            true,
        )
        .await
        .unwrap();
        logged(&spd, "start").await;
        run.control.stop();
        drop(run);
        let mut engine = SpdEngine::with_program(&spd);
        assert!(engine.after_stop().await.is_err());
        assert!(check_unconfirmed().is_err());
        assert!(entry_path.exists());
        let record = std::fs::read_to_string(&entry_path).unwrap();
        let gone = guard::recorded_pgid(&record).unwrap();

        std::fs::write(spd.with_extension("ok"), "").unwrap();
        engine.after_stop().await.unwrap();
        settle(Duration::from_millis(100)).await.unwrap();
        assert!(!entry_path.exists());

        // Repeated failed cancels cannot accumulate an unbounded recovery list.
        // Even when the retained entries recover, the discarded one is unresolved.
        for _ in 0..=MAX_UNCONFIRMED {
            conclude(None, false, Some(gone), Some(spd.clone()));
        }
        {
            let state = UNCONFIRMED.lock().unwrap();
            assert_eq!(state.dispatchers.len(), MAX_UNCONFIRMED);
            assert_eq!(state.count(), MAX_UNCONFIRMED + 1);
        }
        assert!(engine.after_stop().await.is_err());
        assert!(settle(Duration::from_millis(100)).await.is_err());
        let state = UNCONFIRMED.lock().unwrap();
        assert!(state.dispatchers.is_empty());
        assert_eq!(state.unresolved, 1);
    }

    /// Whether `perl` is there (it starts a process in a session of its own, as a daemon
    /// does).
    fn has_perl() -> bool {
        which("perl", std::env::var_os("PATH").as_deref()).is_some()
    }

    /// Shell lines that start, in the background, a daemon-like process: in a session (and
    /// process group) of its own (`setsid`, out of the utterance's), keeping every descriptor
    /// it inherited but the standard ones, for 5 s; its pid goes to `<pids>`. They go on once
    /// it left the group.
    fn daemon_line(pids: &Path) -> String {
        format!(
            "perl -MPOSIX -e 'POSIX::setsid() or die; open(my $f, \">>\", $ARGV[0]); print $f \"$$\\n\"; close $f; open(my $m, \">\", $ARGV[1]); close $m; sleep 5' {pids} \"$0.m.$$\" </dev/null >/dev/null 2>&1 &\nwhile [ ! -f \"$0.m.$$\" ]; do sleep 0.01; done\n",
            pids = pids.display()
        )
    }

    /// Kills the processes whose pids `pids` holds (the daemons a test started).
    fn kill_all(pids: &Path) {
        for pid in std::fs::read_to_string(pids)
            .unwrap_or_default()
            .split_whitespace()
        {
            if let Ok(pid) = pid.parse::<i32>() {
                // SAFETY: only signals a process this test started.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }

    /// A stop (the utterance's future dropped) tells the guard, which kills the utterance's
    /// group and waits until it is empty before its `spd-say -C`: here a process its
    /// `spd-say` left in the group hands its text on late (once the cancel ran), and must be
    /// gone first. A daemon it started out of the group (speech-dispatcher, autospawned) is
    /// not waited for: the cancel is what silences it. The stop's own cancel comes after.
    #[tokio::test]
    async fn a_stop_cancels_once_the_group_is_empty_not_waiting_for_a_daemon() {
        if !has_perl() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let spd = dir.path().join("spd-say");
        let pids = dir.path().join("pids");
        crate::test_support::install(
            &spd,
            format!(
                "#!/bin/sh\nif [ \"$1\" = -C ]; then echo cancel >> \"$0.log\"; touch \"$0.go\"; exit 0; fi\n{}(trap '' TERM; while [ ! -f \"$0.go\" ]; do sleep 0.02; done; echo said >> \"$0.log\") </dev/null >/dev/null 2>&1 &\nread -r line\necho start >> \"$0.log\"\nexec sleep 300\n",
                daemon_line(&pids)
            ),
        );
        let mut e = SpdEngine::with_program(&spd);
        let task = tokio::spawn(e.speak("hello", &Prefs::default()));
        logged(&spd, "start").await;
        let begun = std::time::Instant::now();
        task.abort();
        let _ = task.await;
        e.after_stop().await.unwrap();
        assert!(
            begun.elapsed() < Duration::from_secs(2),
            "the daemon was waited for: {:?}",
            begun.elapsed()
        );
        // Time for a process still there to hand its text on.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            read(&spd, "log"),
            "start\ncancel\ncancel\n",
            "the guard's cancel, then the stop's; nothing after"
        );
        let daemon = pid_in(&pids, Duration::from_secs(1)).await;
        assert!(pid_alive(daemon), "the daemon lives on");
        kill_all(&pids);
    }

    /// Neither an utterance's program nor a daemon it starts (`setsid`) holds its entry's
    /// lock, nor does one the guard's own cancel starts (speech-dispatcher autospawned by
    /// `spd-say -C`): once the utterance ended, and once its guard finished after the speaker
    /// went, the entry is free and confirmed, and a silence of the speaker is done at once
    /// although every daemon still runs.
    #[tokio::test]
    async fn a_daemon_never_holds_an_utterances_entry() {
        if !has_perl() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        let spd = bin.path().join("spd-say");
        let pids = dir.path().join("pids");
        crate::test_support::install(
            &spd,
            format!(
                "#!/bin/sh\n{}if [ \"$1\" = -C ]; then echo cancel >> \"$0.log\"; exit 0; fi\nread -r line\necho start >> \"$0.log\"\n[ \"$1\" = hold ] && exec sleep 300\nexit 0\n",
                daemon_line(&pids)
            ),
        );
        let live = dir.path().join("live");
        // Said to its end, as a speaker says it.
        run_program_in("spd-say", &spd, &[], "hello", &[], Some("spd"), Some(&live))
            .await
            .unwrap();
        quiet_dir(&live, Duration::from_millis(500)).await.unwrap();
        // The speaker gone mid-utterance: the guard runs `spd-say -C`, which starts one.
        let entry = Live::create(&live, "spd").unwrap();
        let cancel = [spd.as_os_str(), OsStr::new("-C")];
        let mut run = Watched::spawn(&spd, &["hold".into()], &cancel, Some(entry), false)
            .await
            .unwrap();
        let mut stdin = run.guard().stdin.take().unwrap();
        stdin.write_all(b" hello\n").await.unwrap();
        drop(stdin);
        while read(&spd, "log").lines().filter(|l| *l == "start").count() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut g = vanish(run);
        tokio::time::timeout(Duration::from_secs(5), g.wait())
            .await
            .expect("the guard ended")
            .unwrap();
        logged(&spd, "cancel").await;
        let begun = std::time::Instant::now();
        quiet_dir(&live, Duration::from_secs(3)).await.unwrap();
        assert!(
            begun.elapsed() < Duration::from_millis(500),
            "{:?}",
            begun.elapsed()
        );
        assert!(!live.exists(), "its entries and directory are gone");
        let daemons: Vec<i32> = std::fs::read_to_string(&pids)
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|p| p.parse().ok())
            .collect();
        assert_eq!(daemons.len(), 3, "{daemons:?}");
        assert!(daemons.iter().all(|&d| pid_alive(d)), "the daemons live on");
        kill_all(&pids);
    }

    /// `twr speech silence --speaker` of a speaker gone mid-utterance: it signals nothing,
    /// waits for the guard (which kills the utterance, then runs its slow cancel) until it is
    /// gone and said `confirmed`, and only then runs its own `spd-say -C`; nothing the
    /// utterance would hand on comes after either. The entry and directory go.
    #[tokio::test]
    async fn silencing_a_speaker_waits_for_its_guards_before_the_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        let spd = late_spd(bin.path(), "0.3");
        let live = dir.path().join("live");
        let entry = Live::create(&live, "spd").unwrap();
        let mut run = Watched::spawn(
            &spd,
            &[],
            &[spd.as_os_str(), OsStr::new("-C")],
            Some(entry),
            false,
        )
        .await
        .unwrap();
        let mut stdin = run.guard().stdin.take().unwrap();
        stdin.write_all(b" hello\n").await.unwrap();
        logged(&spd, "start").await;
        let mut g = vanish(run);
        let path = Some(bin.path().as_os_str());
        let begun = std::time::Instant::now();
        assert!(
            silence_engine_in("spd", Some(&live), path, Duration::from_secs(3))
                .await
                .unwrap()
        );
        assert!(
            begun.elapsed() >= Duration::from_millis(300),
            "the guard's cancel was not waited for: {:?}",
            begun.elapsed()
        );
        assert!(
            begun.elapsed() < Duration::from_secs(2),
            "{:?}",
            begun.elapsed()
        );
        assert!(matches!(g.try_wait(), Ok(Some(_))), "the guard is gone");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            read(&spd, "log"),
            "start\ncancel\ncancel\n",
            "nothing after the cancels"
        );
        assert!(!live.exists(), "its entries and directory are gone");
        // Nothing tracked: done at once.
        assert!(quiet_dir(&live, Duration::from_millis(10)).await.is_ok());
    }

    /// Two silences at once (or a speaker's start, [`sweep`]) never take each other for a
    /// guard, and signal nothing: an entry held (its guard alive) is waited for, and not
    /// confirmed when it still is after the limit; one whose guard died without an outcome
    /// (`started`) is not confirmed, however old, and kept; `confirmed` or empty (never
    /// started) is over, also while another looks at it.
    #[tokio::test]
    async fn silences_at_once_never_signal_and_trust_only_an_outcome() {
        use std::os::unix::process::CommandExt;
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let mut other = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        // Held, as its guard holds it.
        let mut entry = Live::create(&live, "command").unwrap();
        let path = entry.path.clone();
        entry.file.write_all(guard::STARTED.as_bytes()).unwrap();
        let (a, b) = tokio::join!(
            quiet_dir(&live, Duration::from_millis(200)),
            quiet_dir(&live, Duration::from_millis(200))
        );
        for e in [a.unwrap_err(), b.unwrap_err()] {
            assert!(e.to_string().contains("not confirmed"), "{e}");
            assert!(e.to_string().contains("1 still running"), "{e}");
        }
        // Its guard gone without saying (killed).
        drop(entry);
        let (a, b) = tokio::join!(
            quiet_dir(&live, Duration::from_millis(200)),
            quiet_dir(&live, Duration::from_millis(200))
        );
        assert!(a.is_err() && b.is_err());
        // However old.
        let old = std::time::SystemTime::now() - Duration::from_secs(24 * 3600);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let e = quiet_dir(&live, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("1 that something stayed"), "{e}");
        sweep(dir.path(), &dir.path().join("me"));
        assert!(path.exists(), "kept");
        assert!(other.try_wait().unwrap().is_none(), "a group was signalled");
        // Confirmed: over, also while another silence looks at it (a shared lock).
        std::fs::write(&path, guard::CONFIRMED).unwrap();
        let looking = std::fs::File::open(&path).unwrap();
        // SAFETY: an open descriptor of ours.
        assert_eq!(
            unsafe { libc::flock(looking.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) },
            0
        );
        quiet_dir(&live, Duration::from_millis(200)).await.unwrap();
        assert!(!live.exists());
        drop(looking);
        // Never started (its guard never wrote: it says `new`): over.
        drop(Live::create(&live, "command").unwrap());
        quiet_dir(&live, Duration::from_millis(50)).await.unwrap();
        assert!(!live.exists());
        other.kill().unwrap();
        other.wait().unwrap();
    }

    /// The environment variable that makes [`quiet_dir_out_of_descriptors_helper`] run: the
    /// tracking directory it looks at.
    const FD_LIMIT_DIR: &str = "TWR_TEST_QUIET_DIR_FD_LIMIT";

    /// Run by [`a_scan_that_fails_never_confirms_silence`] alone, in its own process: with
    /// no room for another descriptor, says `ok` or `err: …` of `quiet_dir`.
    #[test]
    fn quiet_dir_out_of_descriptors_helper() {
        let Some(live) = std::env::var_os(FD_LIMIT_DIR) else {
            return;
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        // SAFETY: the lowest free descriptor, closed again at once.
        let free = unsafe { libc::fcntl(0, libc::F_DUPFD, 0) };
        assert!(free >= 0);
        // SAFETY: `free` was just made by this thread.
        unsafe { libc::close(free) };
        // SAFETY: getrlimit fills this struct and explicitly reports failure.
        let mut saved = std::mem::MaybeUninit::<libc::rlimit>::uninit();
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, saved.as_mut_ptr()) },
            0
        );
        // SAFETY: getrlimit succeeded.
        let saved = unsafe { saved.assume_init() };
        let limit = libc::rlimit {
            rlim_cur: free as libc::rlim_t,
            ..saved
        };
        // SAFETY: changes this process's own soft limit only.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);
        assert_eq!(
            std::fs::read_dir(&live).unwrap_err().raw_os_error(),
            Some(libc::EMFILE)
        );
        let result = runtime.block_on(quiet_dir(Path::new(&live), Duration::from_millis(200)));
        // SAFETY: restores this process's original limits.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &saved) }, 0);
        match result {
            Ok(()) => println!("QUIET ok"),
            Err(e) => println!("QUIET err: {e}"),
        }
    }

    /// A tracking directory that can't be read whole is never taken for an empty one: out of
    /// descriptors when it opens the directory, or when the path is a file. An empty but
    /// unreadable directory still cannot confirm silence.
    #[tokio::test]
    async fn a_scan_that_fails_never_confirms_silence() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        std::fs::create_dir(&live).unwrap();
        let out = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "engine::tests::quiet_dir_out_of_descriptors_helper",
                "--exact",
                "--nocapture",
                "--test-threads=1",
                "-q",
            ])
            .env(FD_LIMIT_DIR, &live)
            .output()
            .await
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{said}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let line = said
            .lines()
            .find(|l| l.starts_with("QUIET "))
            .unwrap_or_else(|| panic!("no outcome: {said}"));
        assert!(
            line.starts_with("QUIET err:") && line.contains("not confirmed gone"),
            "{line}"
        );
        assert!(live.exists(), "kept");
        // Not a directory: unreadable, not empty.
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();
        let e = quiet_dir(&file, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("not confirmed gone"), "{e}");
        assert!(read_names(&file).is_err());
        // Missing: nothing was played.
        quiet_dir(&dir.path().join("missing"), Duration::from_millis(50))
            .await
            .unwrap();
    }

    /// A directory that can't be read is never cleaned as if empty: [`cap_dir`] and
    /// [`sweep`] drop nothing of it.
    #[test]
    fn a_directory_that_cannot_be_read_is_left_as_it_is() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("other");
        for _ in 0..MAX_UNCONFIRMED + 2 {
            let mut e = Live::create(&live, "command").unwrap();
            e.file.write_all(guard::STARTED.as_bytes()).unwrap();
        }
        // Readable to its owner? Not when it is root, who reads anything.
        // SAFETY: no arguments.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        std::fs::set_permissions(&live, std::fs::Permissions::from_mode(0o300)).unwrap();
        assert!(read_names(&live).is_err());
        cap_dir(&live);
        sweep(dir.path(), &dir.path().join("me"));
        std::fs::set_permissions(&live, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            entries(&read_names(&live).unwrap()).len(),
            MAX_UNCONFIRMED + 2,
            "nothing dropped"
        );
        // Once readable, capped; once free: a process another test forks holds a copy of a
        // lock until it execs.
        for _ in 0..500 {
            cap_dir(&live);
            if entries(&read_names(&live).unwrap()).len() == MAX_UNCONFIRMED {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("not capped");
    }

    /// A guard killed while its program plays leaves a started entry. A silence still
    /// reports it as unconfirmed while the group exists.
    #[tokio::test]
    async fn an_entry_whose_guard_died_with_a_live_group_stays_unconfirmed() {
        let dir = tempfile::tempdir().unwrap();
        let synth = dir.path().join("synth");
        let pid = dir.path().join("pid");
        crate::test_support::install(
            &synth,
            format!("#!/bin/sh\necho $$ > {}\nexec sleep 300\n", pid.display()),
        );
        let live = dir.path().join("live");
        let entry = Live::create(&live, "command").unwrap();
        let path = entry.path.clone();
        let mut run = Watched::spawn(&synth, &[], &[], Some(entry), false)
            .await
            .unwrap();
        let synth_pid = pid_in(&pid, Duration::from_secs(10)).await;
        wait_for_pgid_record(&path, synth_pid).await;
        let mut g = run.guard.take().unwrap();
        run.done = true;
        // The test's own child, not reaped yet.
        g.start_kill().unwrap();
        g.wait().await.unwrap();
        drop(run);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("engine command\nnew\nstarted\npgid {synth_pid}\n")
        );
        assert!(pid_alive(synth_pid), "the program plays on");
        assert!(quiet_dir(&live, Duration::from_millis(100)).await.is_err());
        let old = std::time::SystemTime::now() - Duration::from_secs(2 * 3600);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(
            silence_engine_in("command", Some(&live), None, Duration::from_millis(100))
                .await
                .is_err()
        );
        assert!(path.exists());
        // The program this test started, still running (init's child now).
        // SAFETY: signals the group of a process this test started, still there.
        unsafe {
            libc::kill(-synth_pid, libc::SIGKILL);
        }
    }

    /// A guard gone without saying its outcome (its socket ended): its entry decides once
    /// free: held still, not yet; `new` (it never started the program), confirmed; `started`,
    /// empty, or no whole record, not. Without an entry, not confirmed.
    #[test]
    fn a_guard_gone_without_an_outcome_is_judged_by_its_entry() {
        let dir = tempfile::tempdir().unwrap();
        let gone = || {
            let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            ours.set_nonblocking(true).unwrap();
            drop(theirs);
            Control {
                sock: ours,
                said: Said::default(),
            }
        };
        // Once free: a process another test forks holds a copy of the lock until it execs
        // (a binary just built can take a second to exec).
        let free = |path: &Path| {
            for _ in 0..500 {
                if let Some(o) = gone().outcome(Some(path)) {
                    return Some(o);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            None
        };
        let held = Live::create(dir.path(), "command").unwrap();
        assert_eq!(gone().outcome(Some(&held.path)), None);
        let path = held.path.clone();
        drop(held);
        assert_eq!(free(&path), Some(true));
        assert!(!path.exists());
        let started = Live::create(dir.path(), "command").unwrap();
        let path = started.path.clone();
        drop(started);
        std::fs::write(&path, guard::STARTED).unwrap();
        assert_eq!(free(&path), Some(false));
        // Emptied, or cut short: not "never started".
        for text in ["", "new", "garbage"] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(free(&path), Some(false), "{text:?}");
            assert!(path.exists(), "kept");
        }
        assert_eq!(gone().outcome(None), Some(false));
    }

    /// Runs this binary's guard for `program` with `args` and a new entry in `live`, as
    /// [`Watched::spawn`] does ([`guard_invocation`]), with `setup` run in it before its exec:
    /// all it said on its socket (once it ended), how it ended, and the entry's path.
    fn guard_run(
        program: &Path,
        args: &[&str],
        live: &Path,
        setup: impl Fn() + Send + Sync + 'static,
    ) -> (String, std::process::ExitStatus, PathBuf) {
        use std::os::unix::process::CommandExt;
        let entry = Live::create(live, "command").unwrap();
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let c = dup_high(theirs.as_raw_fd()).unwrap();
        let l = dup_high(entry.file.as_raw_fd()).unwrap();
        drop(theirs);
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let mut cmd = guard_invocation(
            guard_command(),
            c.as_raw_fd(),
            Some(l.as_raw_fd()),
            &[],
            program,
            &args,
        );
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // SAFETY: `setup` only calls async-signal-safe functions (setrlimit, signal).
        unsafe {
            cmd.pre_exec(move || {
                setup();
                Ok(())
            });
        }
        let mut child = cmd.spawn().unwrap();
        drop((c, l));
        let path = entry.path.clone();
        // The guard alone holds it now.
        drop(entry);
        let mut said = String::new();
        (&ours).read_to_string(&mut said).unwrap();
        (said, child.wait().unwrap(), path)
    }

    const COMMAND_ENTRY: &str = "engine command\nnew\n";

    /// A file size limit of `bytes` for the process it runs in (and its children).
    fn file_size_limit(bytes: u64) -> impl Fn() + Send + Sync + 'static {
        move || {
            let limit = libc::rlimit {
                rlim_cur: bytes as libc::rlim_t,
                rlim_max: bytes as libc::rlim_t,
            };
            // SAFETY: sets this process's own limit.
            unsafe {
                libc::setrlimit(libc::RLIMIT_FSIZE, &limit);
            }
        }
    }

    /// A guard that can't record `started` in its entry (here a file size limit that leaves
    /// room for `new` alone) starts nothing, and says so: the utterance is not played, and the
    /// entry still says `new` (never started), not an empty file nor one cut short.
    #[test]
    fn a_guard_that_cannot_record_its_start_starts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran");
        let synth = dir.path().join("synth");
        crate::test_support::install(
            &synth,
            format!(
                "#!/bin/sh
touch {}
",
                marker.display()
            ),
        );
        let live = dir.path().join("live");
        let (said, status, path) = guard_run(
            &synth,
            &[],
            &live,
            file_size_limit(COMMAND_ENTRY.len() as u64),
        );
        assert!(said.starts_with("unrecorded "), "{said:?}");
        assert!(said.ends_with(guard::CONFIRMED), "{said:?}");
        assert!(!said.contains("exited"), "{said:?}");
        assert_eq!(status.code(), Some(125), "not killed by SIGXFSZ: {status}");
        std::thread::sleep(Duration::from_millis(200));
        assert!(!marker.exists(), "the program ran");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), COMMAND_ENTRY);
        assert_eq!(look(&path), Look::Over);
        assert!(!path.exists());
    }

    /// A guard with no space left after `started` leaves an unconfirmed entry even if
    /// it can report the outcome on the socket.
    #[test]
    fn an_outcome_that_cannot_be_recorded_leaves_the_entry_unconfirmed() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let room = (COMMAND_ENTRY.len() + guard::STARTED.len()) as u64;
        for (limit, left) in [
            (room, "engine command\nnew\nstarted\n"),
            (room + 3, "engine command\nnew\nstarted\npgi"),
        ] {
            let (said, status, path) = guard_run(
                Path::new("/bin/sh"),
                &["-c", "exit 0"],
                &live,
                file_size_limit(limit),
            );
            assert_eq!(said, "exited 0\nconfirmed\n", "{limit}");
            assert!(status.success(), "{status}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), left);
            assert_eq!(look(&path), Look::Unconfirmed(None), "{left:?}");
            assert!(path.exists(), "kept");
        }
    }

    /// A guard started with SIGCHLD ignored (inherited: the system would reap its program
    /// for it) still waits for its program as its own: its exit status, not a guess.
    #[test]
    fn a_guard_waits_for_its_program_whatever_sigchld_it_inherited() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let (said, status, path) =
            guard_run(Path::new("/bin/sh"), &["-c", "exit 3"], &live, || {
                // SAFETY: sets this (forked) process's disposition, kept across its exec.
                unsafe {
                    libc::signal(libc::SIGCHLD, libc::SIG_IGN);
                }
            });
        assert_eq!(said, format!("exited {}\nconfirmed\n", 3 << 8));
        assert_eq!(status.code(), Some(3));
        assert_eq!(look(&path), Look::Over);
    }

    /// An entry is never seen empty or free before a guard has it: it is made under another
    /// name, locked, says `new`, then renamed. One left under that name, free (its speaker died
    /// as it made it), is removed; one being made (locked) is not.
    #[tokio::test]
    async fn an_entry_is_made_whole_and_strays_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let entry = Live::create(&live, "command").unwrap();
        assert_eq!(entry.path.extension(), Some(OsStr::new("lock")));
        assert_eq!(std::fs::read_to_string(&entry.path).unwrap(), COMMAND_ENTRY);
        assert_eq!(look(&entry.path), Look::Held);
        assert_eq!(
            entries(&read_names(&live).unwrap()),
            std::slice::from_ref(&entry.path)
        );
        entry.discard();
        let stray = live.join("0123.new");
        std::fs::write(&stray, "").unwrap();
        let making = std::fs::File::create(live.join("4567.new")).unwrap();
        // SAFETY: an open descriptor of ours.
        assert_eq!(
            unsafe { libc::flock(making.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );
        quiet_dir(&live, Duration::from_millis(50)).await.unwrap();
        assert!(!stray.exists(), "a free stray is removed");
        assert!(live.join("4567.new").exists(), "one being made is kept");
        drop(making);
        // Once free: a process another test forks holds a copy of the lock until it execs.
        for _ in 0..500 {
            sweep(dir.path(), &dir.path().join("me"));
            if !live.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !live.exists(),
            "removed, once free, by another speaker's start"
        );
    }

    /// The guard gets its descriptors by number, where they are: nothing is moved onto a
    /// fixed one in the child, so the spawn's own report of an `exec` error still comes back.
    #[test]
    fn a_guard_that_cannot_run_is_an_error_of_the_spawn() {
        let dir = tempfile::tempdir().unwrap();
        let g = GuardCommand {
            program: dir.path().join("missing"),
            args: Vec::new(),
            env: Vec::new(),
        };
        let (_ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let c = dup_high(theirs.as_raw_fd()).unwrap();
        let e = guard_invocation(&g, c.as_raw_fd(), None, &[], Path::new("/bin/sh"), &[])
            .spawn()
            .unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}");
    }

    /// At most [`MAX_UNCONFIRMED`] unconfirmed entries stay in a speaker's directory: a
    /// silence counts them all, then the oldest beyond go. A speaker's start keeps other
    /// speakers' unconfirmed entries (within that) and removes what is over.
    #[tokio::test]
    async fn unconfirmed_entries_are_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let now = std::time::SystemTime::now();
        let mut made = Vec::new();
        for i in 0..MAX_UNCONFIRMED + 4 {
            let entry = Live::create(&live, "command").unwrap();
            let path = entry.path.clone();
            drop(entry);
            std::fs::write(&path, guard::UNCONFIRMED).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(now - Duration::from_secs(100 - i as u64))
                .unwrap();
            made.push(path);
        }
        let e = quiet_dir(&live, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(
            e.to_string()
                .contains(&format!("{} of the speaker's", MAX_UNCONFIRMED + 4)),
            "{e}"
        );
        assert!(made[..4].iter().all(|p| !p.exists()), "the oldest went");
        assert!(made[4..].iter().all(|p| p.exists()));
        // Another speaker's start: what is over goes, the rest stays.
        let over = Live::create(&live, "command").unwrap();
        let over_path = over.path.clone();
        drop(over);
        std::fs::write(&over_path, guard::CONFIRMED).unwrap();
        let empty = dir.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        sweep(dir.path(), &dir.path().join("me"));
        assert!(!over_path.exists() && !empty.exists());
        assert_eq!(entries(&read_names(&live).unwrap()).len(), MAX_UNCONFIRMED);
    }

    #[tokio::test]
    async fn silence_caps_only_entries_seen_in_the_initial_scan() {
        let dir = tempfile::tempdir().unwrap();
        let live = dir.path().join("live");
        let mut held = Live::create(&live, "command").unwrap();
        held.file.write_all(guard::UNCONFIRMED.as_bytes()).unwrap();
        for _ in 1..MAX_UNCONFIRMED {
            let entry = Live::create(&live, "command").unwrap();
            std::fs::write(&entry.path, guard::UNCONFIRMED).unwrap();
        }

        let quiet = quiet_dir(&live, Duration::from_secs(1));
        tokio::pin!(quiet);
        tokio::select! {
            biased;
            result = &mut quiet => panic!("the first scan should find a held entry: {result:?}"),
            _ = std::future::ready(()) => {}
        }

        let later = Live::create(&live, "command").unwrap();
        std::fs::write(&later.path, guard::UNCONFIRMED).unwrap();
        later
            .file
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        let later_path = later.path.clone();
        drop(later);
        drop(held);

        assert!(quiet
            .await
            .unwrap_err()
            .to_string()
            .contains("not confirmed gone"));
        assert!(
            later_path.exists(),
            "a new scan would have capped the oldest entry"
        );
        assert_eq!(
            entries(&read_names(&live).unwrap()).len(),
            MAX_UNCONFIRMED + 1
        );
    }

    /// An utterance whose entry can't be made in its speaker's tracking directory is not
    /// played: an error, and its program never ran.
    #[tokio::test]
    async fn an_utterance_that_cannot_be_tracked_is_not_played() {
        let dir = tempfile::tempdir().unwrap();
        let p = recorder(dir.path(), "say");
        let file = dir.path().join("a-file");
        std::fs::write(&file, "").unwrap();
        let e = run_program_in(
            "say",
            &p,
            &[],
            "hi",
            &[],
            Some("say"),
            Some(&file.join("live")),
        )
        .await
        .unwrap_err();
        assert!(e.to_string().contains("not played"), "{e}");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(read(&p, "args"), "", "the program ran");
    }

    /// The guard says how its program ended, and ends so itself: its exit code, or the
    /// signal that killed it; an utterance said to its end is confirmed at once, its entry
    /// removed.
    #[tokio::test]
    async fn the_guard_ends_as_its_program_did() {
        use std::os::unix::process::ExitStatusExt;
        let dir = tempfile::tempdir().unwrap();
        let seven = dir.path().join("seven");
        crate::test_support::install(&seven, "#!/bin/sh\nexit 7\n");
        let killed = dir.path().join("killed");
        crate::test_support::install(&killed, "#!/bin/sh\nkill -USR1 $$\nsleep 5\n");
        for (p, code, signal) in [
            (&seven, Some(7), None),
            (&killed, None, Some(libc::SIGUSR1)),
        ] {
            let mut run = Watched::spawn(p, &[], &[], None, false).await.unwrap();
            let Ended::Exited(raw) = run.ended().await else {
                panic!("not said");
            };
            let said = std::process::ExitStatus::from_raw(raw);
            assert_eq!((said.code(), said.signal()), (code, signal));
            let own = run.guard().wait().await.unwrap();
            assert_eq!((own.code(), own.signal()), (code, signal));
            run.finish(Duration::from_secs(1)).await;
            assert!(run.done);
        }
        let live = dir.path().join("live");
        let e = run_program_in(
            "seven",
            &seven,
            &[],
            "hi",
            &[],
            Some("command"),
            Some(&live),
        )
        .await
        .unwrap_err();
        assert!(e.to_string().contains("exit status: 7"), "{e}");
        assert!(
            entries(&read_names(&live).unwrap()).is_empty(),
            "confirmed: removed"
        );
    }

    /// An utterance said to its end has its guard cancel nothing, and nothing of it is
    /// left.
    #[tokio::test]
    async fn an_utterance_said_to_its_end_cancels_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = recorder(dir.path(), "spd-say");
        let mut e = SpdEngine::with_program(&p);
        e.speak("hello", &Prefs::default()).await.unwrap();
        e.speak("again", &Prefs::default()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!read(&p, "args").contains("-C"), "{}", read(&p, "args"));
        // The program's error is still its own, its status too.
        let failing = dir.path().join("failing");
        crate::test_support::install(&failing, "#!/bin/sh\necho 'no voice' >&2\nexit 3\n");
        let e = CommandEngine::new(vec![failing.display().to_string()])
            .unwrap()
            .speak("hi", &Prefs::default())
            .await
            .unwrap_err();
        assert!(e.to_string().contains("no voice"), "{e}");
        assert!(e.to_string().contains('3'), "{e}");
    }

    /// Whether process `pid` is still there (a zombie not yet reaped by init counts, for a
    /// moment).
    fn pid_alive(pid: i32) -> bool {
        // SAFETY: signal 0 only checks.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// A wrapper that starts its player in the background and exits at once, successfully:
    /// the player, left in its group, is killed as the utterance ends, not left playing (nor
    /// left past a speaker killed later, whose guard was done).
    #[tokio::test]
    async fn a_player_left_in_the_background_ends_with_its_utterance() {
        let dir = tempfile::tempdir().unwrap();
        let wrapper = dir.path().join("wrapper");
        let pid = dir.path().join("pid");
        crate::test_support::install(
            &wrapper,
            format!(
                "#!/bin/sh\ntrap '' TERM\nsleep 300 </dev/null >/dev/null 2>&1 &\necho $! > {}\nexit 0\n",
                pid.display()
            ),
        );
        let mut e = CommandEngine::new(vec![wrapper.display().to_string()]).unwrap();
        e.speak("hi", &Prefs::default()).await.unwrap();
        let player = pid_in(&pid, Duration::from_secs(1)).await;
        let begun = std::time::Instant::now();
        while pid_alive(player) && begun.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            !pid_alive(player),
            "the background player outlived its utterance"
        );
        // A failing one's leftovers go too.
        let failing = dir.path().join("failing");
        let pid2 = dir.path().join("pid2");
        crate::test_support::install(
            &failing,
            format!(
                "#!/bin/sh\nsleep 300 </dev/null >/dev/null 2>&1 &\necho $! > {}\nexit 4\n",
                pid2.display()
            ),
        );
        let mut e = CommandEngine::new(vec![failing.display().to_string()]).unwrap();
        assert!(e.speak("hi", &Prefs::default()).await.is_err());
        let player = pid_in(&pid2, Duration::from_secs(1)).await;
        let begun = std::time::Instant::now();
        while pid_alive(player) && begun.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            !pid_alive(player),
            "the failing wrapper's player outlived it"
        );
    }

    /// `spd-say -C` is waited for, however long it takes within the limit; one that takes
    /// longer, or fails, is an error, and is not left running.
    #[tokio::test]
    async fn silencing_waits_for_spd_say_and_says_when_it_could_not() {
        let dir = tempfile::tempdir().unwrap();
        let slow = dir.path().join("spd-say");
        crate::test_support::install(
            &slow,
            "#!/bin/sh\nsleep 0.4\nprintf '%s\\n' \"$@\" >> \"$0.args\"\n",
        );
        let begun = std::time::Instant::now();
        silence_spd(&slow, Duration::from_secs(3)).await.unwrap();
        assert!(begun.elapsed() >= Duration::from_millis(400));
        assert_eq!(read(&slow, "args"), "-C\n");

        let hung = dir.path().join("hung");
        let pid = dir.path().join("pid");
        crate::test_support::install(
            &hung,
            format!("#!/bin/sh\necho $$ > {}\nexec sleep 300\n", pid.display()),
        );
        let begun = std::time::Instant::now();
        let e = silence_spd(&hung, Duration::from_millis(500))
            .await
            .unwrap_err();
        assert!(
            begun.elapsed() < Duration::from_secs(2),
            "{:?}",
            begun.elapsed()
        );
        assert!(e.to_string().contains("did not finish"), "{e}");
        let hung_pid = pid_in(&pid, Duration::from_secs(1)).await;
        let begun = std::time::Instant::now();
        while pid_alive(hung_pid) && begun.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!pid_alive(hung_pid));

        let failing = dir.path().join("failing");
        crate::test_support::install(&failing, "#!/bin/sh\necho 'no daemon' >&2\nexit 1\n");
        let e = silence_spd(&failing, Duration::from_secs(3))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("no daemon"), "{e}");

        // An engine that plays nothing outside a speaker: nothing to do.
        let cfg = SpeechConfig {
            engine: SpeechEngine::Command,
            command: vec![slow.display().to_string()],
            ..SpeechConfig::default()
        };
        assert!(!silence(&cfg).await.unwrap());
    }

    /// `silence_engine` targets the engine named: `spd`'s `spd-say -C` of `PATH`, an error
    /// when it is missing, fails or is slow; nothing for the others, an unknown name an error.
    #[tokio::test]
    async fn silencing_a_named_engine_confirms_or_says_why_not() {
        let ok = tempfile::tempdir().unwrap();
        let p = recorder(ok.path(), "spd-say");
        let path = Some(ok.path().as_os_str());
        let limit = Duration::from_secs(3);
        assert!(silence_engine_in("spd", None, path, limit).await.unwrap());
        assert_eq!(read(&p, "args"), "-C\n--\n");
        for other in ["say", "avspeech", "command", "neural"] {
            assert!(!silence_engine_in(other, None, path, limit).await.unwrap());
        }
        assert_eq!(read(&p, "args"), "-C\n--\n", "only spd runs it");
        assert!(silence_engine_in("auto", None, path, limit).await.is_err());

        let empty = tempfile::tempdir().unwrap();
        let e = silence_engine_in("spd", None, Some(empty.path().as_os_str()), limit)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("not found"), "{e}");
        // Nothing outside a speaker to stop for the others, missing programs or not.
        assert!(
            !silence_engine_in("say", None, Some(empty.path().as_os_str()), limit)
                .await
                .unwrap()
        );

        let failing = tempfile::tempdir().unwrap();
        crate::test_support::install(
            &failing.path().join("spd-say"),
            "#!/bin/sh\necho 'no daemon' >&2\nexit 1\n",
        );
        let e = silence_engine_in("spd", None, Some(failing.path().as_os_str()), limit)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("no daemon"), "{e}");

        let slow = tempfile::tempdir().unwrap();
        crate::test_support::install(&slow.path().join("spd-say"), "#!/bin/sh\nexec sleep 30\n");
        let begun = std::time::Instant::now();
        let e = silence_engine_in(
            "spd",
            None,
            Some(slow.path().as_os_str()),
            Duration::from_millis(300),
        )
        .await
        .unwrap_err();
        assert!(e.to_string().contains("did not finish"), "{e}");
        assert!(
            begun.elapsed() < Duration::from_secs(2),
            "{:?}",
            begun.elapsed()
        );
    }

    /// `spd`'s stop fails when `spd-say -C` fails, is missing or does not finish: a speaker
    /// that quits says it may still be speaking.
    #[tokio::test]
    async fn an_spd_stop_that_fails_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let failing = dir.path().join("failing");
        crate::test_support::install(&failing, "#!/bin/sh\necho 'no daemon' >&2\nexit 1\n");
        let e = SpdEngine::with_program(&failing)
            .after_stop()
            .await
            .unwrap_err();
        assert!(e.to_string().contains("no daemon"), "{e}");
        let e = SpdEngine::with_program(dir.path().join("missing"))
            .after_stop()
            .await
            .unwrap_err();
        assert!(e.to_string().contains("not found"), "{e}");
        let slow = dir.path().join("slow");
        crate::test_support::install(&slow, "#!/bin/sh\nexec sleep 30\n");
        let begun = std::time::Instant::now();
        let e = SpdEngine::with_program(&slow)
            .after_stop()
            .await
            .unwrap_err();
        assert!(e.to_string().contains("did not finish"), "{e}");
        assert!(
            begun.elapsed() < Duration::from_secs(5),
            "{:?}",
            begun.elapsed()
        );
    }

    #[test]
    fn auto_is_say_on_macos_and_spd_on_linux_when_installed() {
        let dir = tempfile::tempdir().unwrap();
        let empty = tempfile::tempdir().unwrap();
        let spd = recorder(dir.path(), "spd-say");
        let say = recorder(dir.path(), "say");
        let path = Some(dir.path().as_os_str());
        let none = Some(empty.path().as_os_str());
        let auto = |os, path| resolve(SpeechEngine::Auto, &[], os, path);
        assert_eq!(auto("linux", path).unwrap(), Kind::Spd(spd));
        assert_eq!(auto("macos", path).unwrap(), Kind::Say(say));
        assert_eq!(auto("linux", none).unwrap_err().to_string(), NO_ENGINE);
        assert_eq!(auto("windows", path).unwrap_err().to_string(), NO_ENGINE);
        assert!(resolve(SpeechEngine::Avspeech, &[], "linux", path).is_err());
        assert_eq!(
            resolve(SpeechEngine::Avspeech, &[], "macos", path).unwrap(),
            Kind::AvSpeech
        );
        let cmd = vec!["spd-say".to_string(), "-x".to_string()];
        assert_eq!(
            resolve(SpeechEngine::Command, &cmd, "linux", path).unwrap(),
            Kind::Command(cmd.clone())
        );
        assert!(resolve(SpeechEngine::Command, &cmd, "linux", none).is_err());
        assert!(resolve(SpeechEngine::Command, &[], "linux", path).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn the_fake_says_in_time_pauses_in_place_and_records_a_stop() {
        let (mut e, h) = FakeEngine::timed(Duration::from_secs(2));
        let mut e2 = FakeEngine::timed(Duration::from_secs(2))
            .0
            .with_native_pause();
        let start = tokio::time::Instant::now();
        e.speak("one", &Prefs::default()).await.unwrap();
        assert_eq!(start.elapsed(), Duration::from_secs(2));
        assert_eq!(h.finished(), vec!["one"]);
        drop(e.speak("two", &Prefs::default()));
        assert!(matches!(h.events().last(), Some(FakeEvent::Speak { .. })));
        let fut = tokio::spawn(e.speak("three", &Prefs::default()));
        tokio::time::sleep(Duration::from_millis(500)).await;
        fut.abort();
        let _ = fut.await;
        assert_eq!(h.events().last(), Some(&FakeEvent::Stopped("three".into())));
        assert!(!e.pause(), "no native pause");
        // Native pause: the time paused doesn't count.
        let fut = tokio::spawn(e2.speak("four", &Prefs::default()));
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(e2.pause());
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert!(!fut.is_finished());
        assert!(e2.resume());
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(fut.is_finished());
    }
}

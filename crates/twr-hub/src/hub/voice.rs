//! Spoken approvals (`docs/voice.md`, "Spoken messages never answer by themselves").
//!
//! A transcript of the user's speech (`say` with `voice: true`) never answers a request by
//! itself: one that reads as a command is handed back (`hub::route`). When the client opted in
//! (`say` `voice_confirm: {session}`, a session the hub issued it with `voice.session`) and
//! the transcript reads, as a whole, as exactly one answer to exactly one open item the user
//! had seen (`twr_decisions::code::voice::spoken_answer`), the hand-back also carries a
//! proposal: a read-back the hub composed from trusted words only, a two-word confirm phrase,
//! and a single-use token. The client says the read-back, then tells the hub it listens
//! (`voice.listen`), which starts the token's window ([`LISTEN_WINDOW`]); a token nobody
//! listens for within [`ISSUED_WINDOW`] of the proposal dies. Only `voice.confirm` with that
//! token, from the same client and session, inside that window, while the item is still open
//! at the same revision, with the exact confirm phrase, answers the item: exactly as a tap on
//! the option would, recorded with `ext.twr.voice` ([`twr_core::event::VOICE_KEY`]). Anything
//! else burns the token, as does `voice.cancel`.
//!
//! # Sessions
//!
//! A session is the hub's: `voice.session` issues it (a random id) to the client that asks,
//! known by its identity (`user:<client>`, `user:device:<id>`) AND the process that opened its
//! connection (pid and start time, from the socket's peer credentials: [`VoiceOwner`]). Every
//! later call naming it (`say`, `voice.listen`, `voice.confirm`, `voice.cancel`) must come
//! from that same
//! client, on any of its connections: the desktop bridge keeps a pool of connections, all
//! opened by its one process, and `say` and `voice.confirm` may travel on different ones. A
//! session ends, with every proposal bound to it, when the last connection of its client
//! closes ([`Hub::voice_connection_closed`]): a client that reconnects, or another process
//! that says `hello` with the same client name, has to ask for a new one, and a proposal
//! never outlives the client it was read to. A connection whose opener can't be told (no peer
//! credentials) gets no session.
//!
//! The orchestrator never reaches this: `voice.session`, `voice.listen`, `voice.confirm` and
//! `voice.cancel` are not among its methods (`server::ORCHESTRATOR_METHODS`: its connection is refused with
//! `unauthorized`), nor tools of its MCP server, and each refuses it here too
//! (`relay_forbidden`). Items the hub may not propose are screen only
//! (`AttentionItem::screen_only`, [`twr_core::spoken::classify`], and where the worker's folder
//! is known, [`twr_core::spoken::describe`]): the hand-back says so.
//!
//! A client ends its sessions itself with `voice.session_end` (hands-free stopping, or the
//! gateway when a phone's connection closes while its companion keeps the hub connection up:
//! [`Hub::voice_session_end`]).
//!
//! # Where a request's paths are
//!
//! A path is said only inside the worker's folder ([`twr_core::spoken::describe`] checks its
//! words). The hub, which runs where a local worker's folder is, also resolves it
//! ([`checked_folder`]): the deepest part of each path that exists, symlinks followed, must be
//! inside the folder as resolved, or the request is answered on screen. A worker on another
//! box, or a folder that can't be resolved here, has no folder a path may be in.
//!
//! Sessions and proposals live in memory only: a restarted hub has none, and a token it never
//! issued is `voice_unknown`.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use twr_core::proto::{codes, RpcError};
use twr_decisions::code::command::Scene;
use twr_decisions::code::voice::{self, Item, NoProposal, SpokenRequest, TargetKind, Within};

use super::attention::Provenance;
use super::{rpc, AnswerFor, Caller, Core, Hub, Response};

/// How long a proposal's token waits for its client to listen (`voice.listen`) from when the
/// hub issues it: the read-back is said meanwhile, however long it is. A token nobody listens
/// for by then dies.
pub(super) const ISSUED_WINDOW: Duration = Duration::from_secs(60);

/// How long a token takes its confirmation once its client listens (`voice.listen`). The
/// client listens for ten seconds from just before it calls it (`docs/voice.md`); the rest is
/// for the round trips of `voice.listen` and `voice.confirm` (a phone's go through the
/// gateway), so a confirmation the client sent in its window is never late here.
pub(super) const LISTEN_WINDOW: Duration = Duration::from_secs(15);

/// The most proposals open at once, across clients: the oldest goes first.
const MAX_OPEN: usize = 64;

/// The most sessions one client holds at once: a new one ends its oldest.
const SESSIONS_PER_CLIENT: usize = 4;

/// The most sessions at once, across clients: the oldest goes first.
const MAX_SESSIONS: usize = 256;

/// The longest `session` a client may name (`say` `voice_confirm.session`).
pub const SESSION_MAX: usize = 128;

/// The longest phrase compared with a confirm phrase; a longer one is no match.
const PHRASE_MAX: usize = 256;

/// What the client may say when a confirmation fails, by error code.
pub(super) mod said {
    /// [`twr_core::proto::codes::VOICE_UNKNOWN`].
    pub const UNKNOWN: &str = "That confirmation is no longer open; look at the screen.";
    /// [`twr_core::proto::codes::VOICE_EXPIRED`].
    pub const EXPIRED: &str = "That took too long, so nothing was answered; look at the screen.";
    /// [`twr_core::proto::codes::VOICE_CHANGED`].
    pub const CHANGED: &str = "That request changed; look at the screen.";
    /// [`twr_core::proto::codes::VOICE_UNKNOWN`], for a confirmation sent before its client
    /// listened for it (`voice.listen`).
    pub const NOT_LISTENING: &str =
        "That confirmation wasn't being listened for, so nothing was answered; look at the screen.";
    /// Any other refusal of the answer itself (its code is `attention.respond`'s).
    pub const UNANSWERABLE: &str =
        "That request can't be answered right now, so nothing was answered; look at the screen.";
}

/// A client that may hold spoken-approval sessions (module docs, "Sessions"): its identity and
/// the process that opened its connection. Two connections of one process under one identity
/// (a pool) are one client; another process is another client, whatever its `hello` says.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VoiceOwner {
    /// The caller's source (`user:desktop`, `user:device:<id>`).
    pub source: String,
    /// The pid of the process that opened the connection.
    pub pid: u32,
    /// Its start time, so a reused pid is another process.
    pub start_time: u64,
}

/// Who a spoken-approval call comes from, as the server knows its connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceClient {
    /// The connection (the server's id of it).
    pub conn: u64,
    /// The client, when it may hold sessions: none for the orchestrator, a thread's agent, or
    /// a connection whose opener can't be told.
    pub owner: Option<VoiceOwner>,
}

/// One open proposal.
#[derive(Debug, Clone)]
pub(super) struct Pending {
    /// The client it was issued to.
    owner: VoiceOwner,
    /// The session it is bound to (hub-issued, of `owner`).
    session: String,
    attn_id: String,
    revision: u64,
    thread: String,
    /// The worker's name as the read-back said it.
    thread_name: String,
    option: String,
    option_index: Option<usize>,
    verb: String,
    confirm_phrase: String,
    readback: String,
    /// The transcript that asked for it.
    heard: String,
    issued: Instant,
    /// When its client said it listens for the confirmation (`voice.listen`): its window
    /// runs from then. None until then.
    listening: Option<Instant>,
}

impl Pending {
    /// Whether it may still be listened for (unarmed) or confirmed (armed) at `now`.
    fn live(&self, now: Instant) -> bool {
        match self.listening {
            None => now.duration_since(self.issued) < ISSUED_WINDOW,
            Some(at) => now.duration_since(at) < LISTEN_WINDOW,
        }
    }
}

/// One session.
#[derive(Debug, Clone)]
struct Session {
    owner: VoiceOwner,
    issued: Instant,
}

/// Spoken approvals' state (module docs). Memory only.
#[derive(Debug, Default)]
pub(super) struct VoiceState {
    /// The open proposals, by token.
    open: HashMap<String, Pending>,
    /// The sessions, by id.
    sessions: HashMap<String, Session>,
    /// The client of each open connection that may hold sessions, by connection.
    conns: HashMap<u64, VoiceOwner>,
}

impl VoiceState {
    /// Issues `p`: its token. Expired proposals go, and so does any other one of the same
    /// session (one confirmation waits per session), and the oldest when [`MAX_OPEN`] are
    /// open.
    fn issue(&mut self, p: Pending) -> Result<String, RpcError> {
        let now = Instant::now();
        self.open
            .retain(|_, o| o.live(now) && o.session != p.session);
        while self.open.len() >= MAX_OPEN {
            let Some(oldest) = self
                .open
                .iter()
                .min_by_key(|(_, o)| o.issued)
                .map(|(t, _)| t.clone())
            else {
                break;
            };
            self.open.remove(&oldest);
        }
        let token = twr_core::runner::new_nonce().map_err(super::internal)?;
        self.open.insert(token.clone(), p);
        Ok(token)
    }

    /// Takes the proposal of `token` out: it is used up (burned) whatever comes of it.
    fn take(&mut self, token: &str) -> Option<Pending> {
        self.open.remove(token)
    }

    /// Whether the proposal of `token` is `client`'s, in its session `session`.
    fn mine(&self, token: &str, client: &VoiceClient, session: &str) -> bool {
        match (client.owner.as_ref(), self.open.get(token)) {
            (Some(owner), Some(o)) => {
                o.owner == *owner && o.session == session && self.owns(owner, session)
            }
            _ => false,
        }
    }

    /// Whether `session` is open and `owner`'s.
    fn owns(&self, owner: &VoiceOwner, session: &str) -> bool {
        self.sessions
            .get(session)
            .is_some_and(|s| s.owner == *owner)
    }

    /// Connection `conn` is now of `owner` (None: it may hold no session). The client it was
    /// of before, if another, loses its sessions when that was its last connection.
    fn connect(&mut self, conn: u64, owner: Option<VoiceOwner>) {
        let before = match owner {
            Some(o) => self.conns.insert(conn, o),
            None => self.conns.remove(&conn),
        };
        if let Some(b) = before {
            self.end_if_gone(&b);
        }
    }

    /// Connection `conn` closed: its client loses its sessions when it was its last.
    fn disconnect(&mut self, conn: u64) {
        if let Some(o) = self.conns.remove(&conn) {
            self.end_if_gone(&o);
        }
    }

    /// Ends every session of `owner`, and its proposals, when no connection of it is open.
    fn end_if_gone(&mut self, owner: &VoiceOwner) {
        if self.conns.values().any(|o| o == owner) {
            return;
        }
        self.sessions.retain(|_, s| s.owner != *owner);
        self.open.retain(|_, p| p.owner != *owner);
    }

    /// Ends `owner`'s session `session`, or every session of `owner` without one, and their
    /// proposals: how many sessions ended. Another client's session is left as it is.
    fn end_sessions(&mut self, owner: &VoiceOwner, session: Option<&str>) -> usize {
        let ended: Vec<String> = self
            .sessions
            .iter()
            .filter(|(id, s)| s.owner == *owner && session.is_none_or(|w| w == id.as_str()))
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ended {
            self.end_session(id);
        }
        ended.len()
    }

    /// Ends session `id` and its proposals.
    fn end_session(&mut self, id: &str) {
        self.sessions.remove(id);
        self.open.retain(|_, p| p.session != id);
    }

    /// A new session of `owner`, on its connection `conn`: its id. The client's oldest goes
    /// past [`SESSIONS_PER_CLIENT`], the oldest of all past [`MAX_SESSIONS`].
    fn open_session(&mut self, conn: u64, owner: &VoiceOwner) -> Result<String, RpcError> {
        if self.conns.get(&conn) != Some(owner) {
            self.connect(conn, Some(owner.clone()));
        }
        loop {
            let mine: Vec<(&String, &Session)> = self
                .sessions
                .iter()
                .filter(|(_, s)| s.owner == *owner)
                .collect();
            if mine.len() < SESSIONS_PER_CLIENT {
                break;
            }
            let Some(oldest) = mine
                .iter()
                .min_by_key(|(_, s)| s.issued)
                .map(|(i, _)| (*i).clone())
            else {
                break;
            };
            self.end_session(&oldest);
        }
        while self.sessions.len() >= MAX_SESSIONS {
            let Some(oldest) = self
                .sessions
                .iter()
                .min_by_key(|(_, s)| s.issued)
                .map(|(i, _)| i.clone())
            else {
                break;
            };
            self.end_session(&oldest);
        }
        let id = twr_core::runner::new_nonce().map_err(super::internal)?;
        self.sessions.insert(
            id.clone(),
            Session {
                owner: owner.clone(),
                issued: Instant::now(),
            },
        );
        Ok(id)
    }
}

/// What `say` hands back with a spoken message that reads as a command ([`Core::voice_offer`]).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Offer {
    /// Nothing more: no single item, or the client did not opt in.
    None,
    /// The client opted in with a session that is not (or no longer) its own: it asks
    /// `voice.session` again (`voice_session_lost: true`).
    SessionLost,
    /// The item it answers is answered on screen only: its id and why.
    ScreenOnly { attn_id: String, why: String },
    /// A proposal (`say`'s `proposal`).
    Proposal(Value),
}

impl Offer {
    /// Adds what it says to `say`'s hand-back `out`.
    pub(super) fn add_to(self, out: &mut Value) {
        match self {
            Offer::None => {}
            Offer::SessionLost => out["voice_session_lost"] = json!(true),
            Offer::ScreenOnly { attn_id, why } => {
                out["screen_only"] = json!(true);
                out["screen_only_reason"] = json!(why);
                out["attn_id"] = json!(attn_id);
            }
            Offer::Proposal(p) => out["proposal"] = p,
        }
    }
}

/// Whether `session` is a session a client may name: 8 to [`SESSION_MAX`] of
/// `[A-Za-z0-9_-]`.
pub fn valid_session(session: &str) -> bool {
    (8..=SESSION_MAX).contains(&session.len())
        && session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The box a worker runs on this hub's host: the only one whose folder the hub can resolve.
pub(super) const LOCAL_BOX: &str = "local";

/// The folder `s`'s paths must be in, as [`twr_core::spoken::describe`] takes it (module docs,
/// "Where a request's paths are"): `folder` (the worker's worktree, or its repository) when
/// the worker is `local` to this host, the folder resolves, and every path of `s` (a file it
/// reads or changes, the folder it runs or searches in, a Glob pattern's fixed leading
/// parts) resolves inside it; None (no folder: every path is outside, a command with none is
/// still said) when the worker is on another box or its folder can't be resolved here;
/// [`voice::reasons::OUTSIDE`] when a path resolves elsewhere, through a symlink too, or can't
/// be resolved (a dangling link, a part that can't be read).
pub(super) fn checked_folder(
    folder: Option<&str>,
    local: bool,
    s: &SpokenRequest,
) -> Result<Option<String>, &'static str> {
    let Some(folder) = folder.filter(|_| local) else {
        return Ok(None);
    };
    let Ok(root) = std::fs::canonicalize(folder) else {
        return Ok(None);
    };
    let mut paths: Vec<&str> = Vec::new();
    if let Some(t) = s.target.as_deref() {
        match s.kind {
            TargetKind::Path => paths.push(t),
            // A Glob pattern names files; a Grep pattern is what it looks for.
            TargetKind::Pattern if s.tool == "Glob" => paths.push(glob_base(t)),
            _ => {}
        }
    }
    paths.extend(s.path.as_deref());
    for p in paths {
        // `~` is no path the hub resolves: `describe` says it is outside.
        if p.is_empty() || p.starts_with('~') {
            continue;
        }
        let full = Path::new(folder).join(p);
        if !resolved(&full).is_some_and(|r| r.starts_with(&root)) {
            return Err(voice::reasons::OUTSIDE);
        }
    }
    Ok(Some(folder.to_string()))
}

/// The parts of a search pattern before its first wildcard (`src/**/*.rs`: `src`), the folder
/// it searches under.
fn glob_base(pattern: &str) -> &str {
    let Some(wild) = pattern.find(['*', '?', '[', '{']) else {
        return pattern;
    };
    match pattern[..wild].rfind('/') {
        Some(slash) => &pattern[..slash],
        None => "",
    }
}

/// `path` (absolute) with every symlink followed: the deepest part of it that exists,
/// resolved, and the parts below it that don't (yet) as they are. None when a part that
/// exists can't be resolved (a dangling or looping link, a folder that can't be read) or a
/// part is `..` (never resolved by hand).
fn resolved(path: &Path) -> Option<PathBuf> {
    if path.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    let mut missing: Vec<&std::ffi::OsStr> = Vec::new();
    let mut at = path;
    loop {
        match std::fs::canonicalize(at) {
            Ok(mut real) => {
                for part in missing.iter().rev() {
                    real.push(part);
                }
                return Some(real);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // A link whose target is missing exists itself: it is not followed by hand.
                if std::fs::symlink_metadata(at).is_ok() {
                    return None;
                }
                missing.push(at.file_name()?);
                at = at.parent()?;
            }
            Err(_) => return None,
        }
    }
}

impl Core {
    /// What `say` hands back with `message`, a transcript that reads as a command, beside
    /// `heard` and `reason` (module docs). Nothing unless the client opted in: `session` its
    /// own ([`Offer::SessionLost`] when it is not, or no longer). Then, for exactly one answer
    /// to one item the user had seen (at control position `seen`), of a worker neither made
    /// nor renamed since: a proposal when the item may be confirmed by voice, `ScreenOnly`
    /// when it may not; nothing otherwise.
    pub(super) fn voice_offer(
        &mut self,
        message: &str,
        seen: Option<u64>,
        caller: &Caller,
        session: Option<&str>,
        client: Option<&VoiceClient>,
    ) -> Result<Offer, RpcError> {
        if caller.is_orchestrator() {
            return Ok(Offer::None);
        }
        // Opted in, with a session of its own, before anything else is said.
        let Some(session) = session else {
            return Ok(Offer::None);
        };
        let Some(owner) = client
            .and_then(|c| c.owner.as_ref())
            .filter(|o| self.voice.owns(o, session))
            .cloned()
        else {
            return Ok(Offer::SessionLost);
        };
        let Some(seen) = seen.map(|s| s.min(self.gseq)) else {
            return Ok(Offer::None);
        };
        let Some((threads, waiting)) = self.command_context(message, self.gseq, seen) else {
            return Ok(Offer::None);
        };
        let scene = Scene {
            message,
            threads: &threads,
            waiting: &waiting,
        };
        let Some(answer) = voice::spoken_answer(&scene) else {
            return Ok(Offer::None);
        };
        // Never a thread made or renamed after what the user saw, whose name a word of the
        // message could be.
        if self.names_unsettled(&scene, seen, self.gseq) {
            return Ok(Offer::None);
        }
        let Ok(item) = self.open_item(&answer.attn_id) else {
            return Ok(Offer::None);
        };
        // Nor an item whose worker was made or renamed since: a lone "allow it" names no
        // thread, but the read-back would say the new name.
        if item.thread != twr_core::event::HUB_THREAD
            && self.orch.made_or_renamed(&item.thread, seen, self.gseq)
        {
            return Ok(Offer::None);
        }
        if self
            .check_answer_basis(&answer.attn_id, &item, caller, AnswerFor::SeenBy(seen))
            .is_err()
        {
            return Ok(Offer::None);
        }
        // The hub's own cards, whatever the fold made of them: answered on screen (with the
        // fold's own reason when it has one).
        let id = item.attn_id.as_str();
        let hub_card = item.thread == twr_core::event::HUB_THREAD
            || self.hub_cards.contains_key(id)
            || self.delete_cards.contains_key(id)
            || self.land.cards.contains_key(id)
            || self.loops.cards.contains_key(id)
            || self.loops.stuck.contains_key(id)
            || self.disk.cards.contains_key(id)
            || self.after.cards.contains_key(id)
            || self.idle_offer(id).is_some()
            || self.hung_card(id)
            || self.hub_questions.contains_key(id);
        let screen_only = match (&item.screen_only, hub_card) {
            (Some(why), _) => Some(why.clone()),
            (None, true) => Some(voice::reasons::HUB.to_string()),
            (None, false) => None,
        };
        // Where its paths must be: the worker's worktree, or its repository without one, as
        // resolved on this host (module docs, "Where a request's paths are").
        let view = self.registry.get(&item.thread);
        let folder = view.and_then(|v| v.worktree.clone().or_else(|| v.repo.clone()));
        let local = view.is_some_and(|v| v.box_name == LOCAL_BOX);
        let folder = match item.spoken.as_ref() {
            Some(s) => match checked_folder(folder.as_deref(), local, s) {
                Ok(f) => f,
                Err(why) => {
                    return Ok(Offer::ScreenOnly {
                        attn_id: item.attn_id,
                        why: why.to_string(),
                    })
                }
            },
            None => folder,
        };
        let name = self.thread_name(&item.thread);
        let proposed = voice::propose(
            &name,
            Item {
                reason: item.reason,
                options: &item.options,
                spoken: item.spoken.as_ref(),
                screen_only: screen_only.as_deref(),
                within: match folder.as_deref() {
                    Some(f) => Within::Folder(f),
                    None => Within::Nowhere,
                },
            },
            &answer.answer,
        );
        let rb = match proposed {
            Ok(rb) => rb,
            Err(NoProposal::ScreenOnly(why)) => {
                return Ok(Offer::ScreenOnly {
                    attn_id: item.attn_id,
                    why,
                })
            }
            Err(NoProposal::Unmatched) => return Ok(Offer::None),
        };
        let expires_at = chrono::Utc::now()
            + chrono::Duration::from_std(ISSUED_WINDOW)
                .unwrap_or_else(|_| chrono::Duration::seconds(60));
        let token = self.voice.issue(Pending {
            owner,
            session: session.to_string(),
            attn_id: item.attn_id.clone(),
            revision: item.revision,
            thread: item.thread.clone(),
            thread_name: rb.thread_name.clone(),
            option: rb.option.clone(),
            option_index: rb.option_index,
            verb: rb.verb.clone(),
            confirm_phrase: rb.confirm_phrase.clone(),
            readback: rb.readback.clone(),
            heard: message.to_string(),
            issued: Instant::now(),
            listening: None,
        })?;
        Ok(Offer::Proposal(json!({
            "token": token,
            "attn_id": item.attn_id,
            "revision": item.revision,
            "thread": item.thread,
            "thread_name": rb.thread_name,
            "reason": item.reason,
            "option": rb.option,
            "option_index": rb.option_index,
            "verb": rb.verb,
            "readback": rb.readback,
            "confirm_phrase": rb.confirm_phrase,
            "expires_at": expires_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "window_ms": ISSUED_WINDOW.as_millis() as u64,
            "listen_ms": LISTEN_WINDOW.as_millis() as u64,
        })))
    }
}

/// `voice.confirm` parameters.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmParams {
    /// The proposal's token (`say` `proposal.token`).
    pub token: String,
    /// The session the proposal was asked for in (`say` `voice_confirm.session`).
    pub session: String,
    /// What the client heard: the confirm phrase, exactly (case, spaces and end punctuation
    /// aside).
    pub phrase: String,
}

/// `voice.listen` parameters.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListenParams {
    /// The proposal's token.
    pub token: String,
    /// The session it was asked for in.
    pub session: String,
}

/// `voice.cancel` parameters.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelParams {
    /// The proposal's token.
    pub token: String,
    /// The session it was asked for in.
    pub session: String,
}

/// `voice.session_end` parameters.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionEndParams {
    /// The session to end; without it, every session of the calling client.
    #[serde(default)]
    pub session: Option<String>,
}

/// The longest token looked up (a token is 64 hex digits).
const TOKEN_MAX: usize = 128;

impl Hub {
    /// Connection `conn` is now of `owner`'s client (None: it may hold no spoken-approval
    /// session): the server calls this when a connection opens and after each `hello`.
    pub fn voice_connection(&self, conn: u64, owner: Option<VoiceOwner>) {
        self.inner.core().voice.connect(conn, owner);
    }

    /// Connection `conn` closed: when it was its client's last, the client's sessions end, and
    /// every proposal bound to them (module docs, "Sessions").
    pub fn voice_connection_closed(&self, conn: u64) {
        self.inner.core().voice.disconnect(conn);
    }

    /// `voice.session {}`: a new spoken-approval session for the calling client (module docs,
    /// "Sessions"): `{session}`, to name in `say` `voice_confirm` and in `voice.confirm` /
    /// `voice.cancel`. It lasts while the client keeps a connection open. `unsupported` for a
    /// connection whose opening process twr can't tell; the orchestrator: `relay_forbidden`.
    pub fn voice_session(&self, caller: &Caller, client: &VoiceClient) -> Result<Value, RpcError> {
        if caller.is_orchestrator() {
            return Err(rpc(
                codes::RELAY_FORBIDDEN,
                "only the user's clients confirm spoken approvals",
            ));
        }
        let Some(owner) = client.owner.as_ref() else {
            return Err(rpc(
                codes::UNSUPPORTED,
                "this connection can't hold a spoken-approval session: twr can't tell which \
                 process opened it",
            ));
        };
        let session = self.inner.core().voice.open_session(client.conn, owner)?;
        Ok(json!({ "session": session }))
    }

    /// `voice.session_end {session?}`: ends the calling client's session `session`, or every
    /// session of it without one, and every proposal bound to them (module docs, "Sessions"):
    /// `{ended}`, how many ended (another client's session is left as it is, and counts
    /// none). Hands-free calls it as it stops; the gateway calls it through a phone's
    /// companion when the phone's connection closes, since the companion keeps its own
    /// connection to the hub open for a while after. The orchestrator: `relay_forbidden`.
    pub fn voice_session_end(
        &self,
        p: SessionEndParams,
        caller: &Caller,
        client: &VoiceClient,
    ) -> Result<Value, RpcError> {
        if caller.is_orchestrator() {
            return Err(rpc(
                codes::RELAY_FORBIDDEN,
                "only the user's clients end spoken-approval sessions",
            ));
        }
        let ended = match client.owner.as_ref() {
            Some(owner) => self
                .inner
                .core()
                .voice
                .end_sessions(owner, p.session.as_deref()),
            None => 0,
        };
        Ok(json!({ "ended": ended }))
    }

    /// `voice.confirm {token, session, phrase}`: answers the proposal's item with its option,
    /// as the user (module docs). A token the hub knows is used up whatever happens. Refused,
    /// nothing answered, each with a sentence the client may say as its message:
    /// `voice_unknown` (no such open token, or another client's or session's, or a session
    /// that ended, or one its client never listened for: `voice.listen`), `voice_expired`
    /// (past [`LISTEN_WINDOW`] of `voice.listen`), `voice_mismatch` (not the confirm
    /// phrase, an overlong phrase included), `voice_changed` (the item was answered, withdrawn
    /// or raised again since); and as `attention.respond` would refuse the answer (`conflict`
    /// when its runtime stopped, `box_offline`, a device's scope: `forbidden`), with
    /// [`said::UNANSWERABLE`]. The orchestrator: `relay_forbidden`.
    pub fn voice_confirm(
        &self,
        p: ConfirmParams,
        caller: &Caller,
        client: &VoiceClient,
    ) -> Result<Value, RpcError> {
        if caller.is_orchestrator() {
            return Err(rpc(
                codes::RELAY_FORBIDDEN,
                "only the user confirms a spoken approval",
            ));
        }
        if p.token.len() > TOKEN_MAX {
            return Err(rpc(codes::VOICE_UNKNOWN, said::UNKNOWN));
        }
        let mut core = self.inner.core();
        // Taken first: any refusal below has used it up.
        let Some(pending) = core.voice.take(&p.token) else {
            return Err(rpc(codes::VOICE_UNKNOWN, said::UNKNOWN));
        };
        let mine = client.owner.as_ref() == Some(&pending.owner)
            && pending.session == p.session
            && core.voice.owns(&pending.owner, &p.session);
        if !mine {
            return Err(rpc(codes::VOICE_UNKNOWN, said::UNKNOWN));
        }
        // Only once its client said it listens (the read-back said), and within the window
        // from then.
        match pending.listening {
            None => return Err(rpc(codes::VOICE_UNKNOWN, said::NOT_LISTENING)),
            Some(at) if at.elapsed() >= LISTEN_WINDOW => {
                return Err(rpc(codes::VOICE_EXPIRED, said::EXPIRED))
            }
            Some(_) => {}
        }
        if p.phrase.len() > PHRASE_MAX
            || !voice::confirm_phrase_matches(&p.phrase, &pending.confirm_phrase)
        {
            return Err(rpc(
                codes::VOICE_MISMATCH,
                format!(
                    "I didn't hear {}, so nothing was answered; look at the screen.",
                    pending.confirm_phrase
                ),
            ));
        }
        match core.attention.get(&pending.attn_id) {
            Some(i) if i.revision == pending.revision => {}
            _ => return Err(rpc(codes::VOICE_CHANGED, said::CHANGED)),
        }
        let response = match pending.option_index {
            Some(index) => Response::Option {
                index,
                message: None,
            },
            None => Response::Answer(twr_core::adapter::Answer::new(&pending.option)),
        };
        let provenance = Provenance::Voice(json!({
            "heard": pending.heard,
            "phrase": p.phrase,
            "confirm_phrase": pending.confirm_phrase,
            "readback": pending.readback,
            "verb": pending.verb,
        }));
        let relay = core
            .respond_locked(
                &self.inner,
                &pending.attn_id,
                response,
                caller,
                AnswerFor::Revision(pending.revision),
                provenance,
            )
            // Checked above: what is left is why the item can't be answered at all now (its
            // runtime stopped, its box is offline, the device's scope): that code, with a
            // sentence the client can say, since the hub's own message names ids.
            .map_err(|e| {
                tracing::info!(attn = %pending.attn_id, "spoken approval not applied: {}", e.message);
                RpcError::new(e.code, said::UNANSWERABLE)
            })?;
        let event = relay.into_json()?;
        // The name the read-back said: the worker may have been renamed since.
        let name = &pending.thread_name;
        let done = match pending.verb.as_str() {
            "allow" => format!("Allowed {name}."),
            "deny" => format!("Denied {name}."),
            verb => format!("Answered {verb} for {name}."),
        };
        Ok(json!({
            "applied": true,
            "attn_id": pending.attn_id,
            "revision": pending.revision,
            "thread": pending.thread,
            "option": pending.option,
            "verb": pending.verb,
            "said": done,
            "event": event,
        }))
    }

    /// Test hook: makes every open proposal `by` older (a test of the window). Never used
    /// outside tests.
    #[doc(hidden)]
    pub fn age_voice_proposals(&self, by: Duration) {
        let mut core = self.inner.core();
        for p in core.voice.open.values_mut() {
            p.issued = p.issued.checked_sub(by).unwrap_or(p.issued);
            p.listening = p.listening.map(|at| at.checked_sub(by).unwrap_or(at));
        }
    }

    /// Test hook: whether spoken-approval session `session` is open. Never used outside
    /// tests.
    #[doc(hidden)]
    pub fn voice_session_open(&self, session: &str) -> bool {
        self.inner.core().voice.sessions.contains_key(session)
    }

    /// `voice.cancel {token, session}`: drops the proposal ("never mind", the client's Never
    /// mind button, its window closing): `{cancelled}`, false when no such proposal of this
    /// client and session was open (another's is left as it is). The orchestrator:
    /// `relay_forbidden`.
    pub fn voice_cancel(
        &self,
        p: CancelParams,
        caller: &Caller,
        client: &VoiceClient,
    ) -> Result<Value, RpcError> {
        if caller.is_orchestrator() {
            return Err(rpc(
                codes::RELAY_FORBIDDEN,
                "only the user cancels a spoken approval",
            ));
        }
        let mut core = self.inner.core();
        let mine = core.voice.mine(&p.token, client, &p.session);
        if mine {
            core.voice.take(&p.token);
        }
        Ok(json!({ "cancelled": mine }))
    }

    /// `voice.listen {token, session}`: the client said the proposal's read-back to its end and
    /// listens for the confirmation now: the token's window ([`LISTEN_WINDOW`]) starts here
    /// (module docs). `{listening: true, window_ms}`. Once per token: a second call burns it.
    /// Refused: `voice_unknown` (no such open token of this client and session, left as it
    /// is; or listened for already, burned), `voice_expired` (nobody listened within
    /// [`ISSUED_WINDOW`] of the proposal, burned). The orchestrator: `relay_forbidden`.
    pub fn voice_listen(
        &self,
        p: ListenParams,
        caller: &Caller,
        client: &VoiceClient,
    ) -> Result<Value, RpcError> {
        if caller.is_orchestrator() {
            return Err(rpc(
                codes::RELAY_FORBIDDEN,
                "only the user's clients listen for a spoken approval",
            ));
        }
        let mut core = self.inner.core();
        if p.token.len() > TOKEN_MAX || !core.voice.mine(&p.token, client, &p.session) {
            return Err(rpc(codes::VOICE_UNKNOWN, said::UNKNOWN));
        }
        let now = Instant::now();
        let Some(pending) = core.voice.open.get_mut(&p.token) else {
            return Err(rpc(codes::VOICE_UNKNOWN, said::UNKNOWN));
        };
        if pending.listening.is_some() {
            core.voice.take(&p.token);
            return Err(rpc(codes::VOICE_UNKNOWN, said::UNKNOWN));
        }
        if now.duration_since(pending.issued) >= ISSUED_WINDOW {
            core.voice.take(&p.token);
            return Err(rpc(codes::VOICE_EXPIRED, said::EXPIRED));
        }
        pending.listening = Some(now);
        Ok(json!({
            "listening": true,
            "window_ms": LISTEN_WINDOW.as_millis() as u64,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(source: &str, pid: u32) -> VoiceOwner {
        VoiceOwner {
            source: source.into(),
            pid,
            start_time: 7,
        }
    }

    fn pending(owner: &VoiceOwner, session: &str) -> Pending {
        Pending {
            owner: owner.clone(),
            session: session.into(),
            attn_id: "a".into(),
            revision: 1,
            thread: "t".into(),
            thread_name: "web".into(),
            option: "allow".into(),
            option_index: Some(0),
            verb: "allow".into(),
            confirm_phrase: "confirm allow".into(),
            readback: String::new(),
            heard: String::new(),
            issued: Instant::now(),
            listening: None,
        }
    }

    #[test]
    fn one_proposal_per_session_and_tokens_are_single_use() {
        let mut v = VoiceState::default();
        let desk = owner("user:desktop", 1);
        let a = v.issue(pending(&desk, "s1234567")).unwrap();
        let b = v.issue(pending(&desk, "s1234567")).unwrap();
        assert_ne!(a, b);
        assert!(
            v.take(&a).is_none(),
            "a later proposal of the session replaces it"
        );
        let c = v
            .issue(pending(&owner("user:device:x", 2), "s7654321"))
            .unwrap();
        assert!(v.take(&b).is_some());
        assert!(v.take(&b).is_none(), "used up");
        assert!(v.take(&c).is_some());
    }

    #[test]
    fn the_oldest_goes_when_full() {
        let mut v = VoiceState::default();
        let a = owner("user:a", 1);
        let first = v.issue(pending(&a, "session-0")).unwrap();
        for i in 1..MAX_OPEN {
            v.issue(pending(&a, &format!("session-{i}"))).unwrap();
        }
        assert!(v.open.contains_key(&first));
        v.issue(pending(&a, "session-new")).unwrap();
        assert!(!v.open.contains_key(&first));
        assert_eq!(v.open.len(), MAX_OPEN);
    }

    /// A session is its client's (identity and process), on any of its connections, and ends
    /// with its client's last connection, taking its proposals with it.
    #[test]
    fn sessions_end_with_their_clients_last_connection() {
        let mut v = VoiceState::default();
        let desk = owner("user:desktop", 1);
        v.connect(1, Some(desk.clone()));
        v.connect(2, Some(desk.clone()));
        let s = v.open_session(1, &desk).unwrap();
        assert_eq!(s.len(), 64);
        assert!(v.owns(&desk, &s));
        // Another process with the same name, or another name in the same process: not its.
        assert!(!v.owns(&owner("user:desktop", 9), &s));
        assert!(!v.owns(&owner("user:phone", 1), &s));
        let t = v.issue(pending(&desk, &s)).unwrap();
        // One connection of the pool goes: the session stays.
        v.disconnect(1);
        assert!(v.owns(&desk, &s) && v.open.contains_key(&t));
        // The last goes: the session and its proposal end.
        v.disconnect(2);
        assert!(!v.owns(&desk, &s) && !v.open.contains_key(&t));
        // A connection that says `hello` as another client is no longer the old one's.
        v.connect(3, Some(desk.clone()));
        let s = v.open_session(3, &desk).unwrap();
        v.connect(3, Some(owner("user:other", 1)));
        assert!(!v.owns(&desk, &s));
        // A client holds a few sessions at most: a new one ends its oldest.
        let mine: Vec<String> = (0..=SESSIONS_PER_CLIENT)
            .map(|_| v.open_session(4, &desk).unwrap())
            .collect();
        assert!(!v.owns(&desk, &mine[0]));
        assert!(mine[1..].iter().all(|s| v.owns(&desk, s)));
    }

    /// `voice.session_end`: the client's own sessions only, one or all, with their proposals.
    #[test]
    fn a_client_ends_its_own_sessions() {
        let mut v = VoiceState::default();
        let phone = owner("user:device:p", 3);
        let desk = owner("user:desktop", 1);
        v.connect(1, Some(phone.clone()));
        v.connect(2, Some(desk.clone()));
        let a = v.open_session(1, &phone).unwrap();
        let b = v.open_session(1, &phone).unwrap();
        let d = v.open_session(2, &desk).unwrap();
        let ta = v.issue(pending(&phone, &a)).unwrap();
        let td = v.issue(pending(&desk, &d)).unwrap();
        assert_eq!(v.end_sessions(&phone, Some(&d)), 0, "not its own");
        assert_eq!(v.end_sessions(&phone, Some(&b)), 1);
        assert!(v.owns(&phone, &a) && !v.owns(&phone, &b));
        assert_eq!(v.end_sessions(&phone, None), 1);
        assert!(!v.owns(&phone, &a) && !v.open.contains_key(&ta));
        assert!(v.owns(&desk, &d) && v.open.contains_key(&td));
    }

    fn edit(target: &str) -> SpokenRequest {
        SpokenRequest {
            tool: "Edit".into(),
            kind: TargetKind::Path,
            target: Some(target.into()),
            ..Default::default()
        }
    }

    /// A path is inside the worker's folder as resolved: a symlink in it that leads out is
    /// outside, however its words read.
    #[cfg(unix)]
    #[test]
    fn paths_are_resolved_inside_the_folder() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let wt = dir.path().join("wt");
        let away = dir.path().join("away");
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::create_dir_all(&away).unwrap();
        std::fs::write(away.join("secret"), "x").unwrap();
        std::fs::write(wt.join("src/app.rs"), "x").unwrap();
        symlink(&away, wt.join("out")).unwrap();
        symlink(away.join("secret"), wt.join("src/notes.rs")).unwrap();
        symlink(away.join("missing"), wt.join("dangling")).unwrap();
        symlink(wt.join("src/app.rs"), wt.join("src/alias.rs")).unwrap();
        let folder = wt.to_str().unwrap();
        let ok = |t: &str| checked_folder(Some(folder), true, &edit(t));
        // Inside: a file, a file not made yet, a link to a file inside.
        for t in [
            "src/app.rs",
            "src/new/deep/file.rs",
            &format!("{folder}/src/app.rs"),
            "src/alias.rs",
        ] {
            assert_eq!(ok(t), Ok(Some(folder.to_string())), "{t}");
        }
        // Through a link that leads out, a dangling link, a new file under a link out.
        for t in [
            "out/secret",
            "out/new.rs",
            "src/notes.rs",
            "dangling",
            &format!("{folder}/out/x"),
            "/etc/passwd",
        ] {
            assert_eq!(ok(t), Err(voice::reasons::OUTSIDE), "{t}");
        }
        // A search under a link out, by its folder or its pattern.
        let mut grep = SpokenRequest {
            tool: "Grep".into(),
            kind: TargetKind::Pattern,
            target: Some("TODO".into()),
            path: Some(format!("{folder}/out")),
            ..Default::default()
        };
        assert_eq!(
            checked_folder(Some(folder), true, &grep),
            Err(voice::reasons::OUTSIDE)
        );
        grep.path = Some(folder.into());
        assert_eq!(
            checked_folder(Some(folder), true, &grep),
            Ok(Some(folder.into()))
        );
        let glob = SpokenRequest {
            tool: "Glob".into(),
            kind: TargetKind::Pattern,
            target: Some("out/**/*.rs".into()),
            ..Default::default()
        };
        assert_eq!(
            checked_folder(Some(folder), true, &glob),
            Err(voice::reasons::OUTSIDE)
        );
        // The same request end to end: the read-back is refused.
        let within = Within::Folder(folder);
        assert!(voice::describe(&edit("out/secret"), within).is_ok());
        // Another box, a folder that isn't here, no folder: no folder to be in.
        assert_eq!(
            checked_folder(Some(folder), false, &edit("src/app.rs")),
            Ok(None)
        );
        assert_eq!(
            checked_folder(Some("/no/such/folder"), true, &edit("src/app.rs")),
            Ok(None)
        );
        assert_eq!(checked_folder(None, true, &edit("src/app.rs")), Ok(None));
        // A command with no path is not placed.
        let cmd = SpokenRequest {
            tool: "Bash".into(),
            kind: TargetKind::Command,
            target: Some("cargo test".into()),
            ..Default::default()
        };
        assert_eq!(
            checked_folder(Some(folder), true, &cmd),
            Ok(Some(folder.into()))
        );
    }

    #[test]
    fn glob_bases() {
        assert_eq!(glob_base("src/**/*.rs"), "src");
        assert_eq!(glob_base("*.rs"), "");
        assert_eq!(glob_base("out/x"), "out/x");
        assert_eq!(glob_base("a/b?/c"), "a");
    }

    #[test]
    fn sessions() {
        assert!(valid_session("abcd-1234_XY"));
        assert!(!valid_session("short"));
        assert!(!valid_session("has space in it"));
        assert!(!valid_session(&"x".repeat(SESSION_MAX + 1)));
    }
}

//! Spoken approvals (`docs/voice.md`, "Spoken messages never answer by themselves").
//!
//! A transcript of the user's speech (`say` with `voice: true`) never answers a request by
//! itself: one that reads as a command is handed back (`hub::route`). When the device opted in
//! (`say` `voice_confirm: {session}`) and the transcript reads as exactly one answer to exactly
//! one open item the user had seen (`twr_decisions::code::voice::spoken_answer`), the hand-back
//! also carries a proposal: a read-back the hub composed from structured fields only, a
//! two-word confirm phrase, and a single-use token. Only `voice.confirm` with that token, from
//! the same device (the caller's identity) and session, within [`WINDOW`] of the proposal,
//! while the item is still open at the same revision, with the exact confirm phrase, answers
//! the item: exactly as a tap on the option would, recorded with `ext.twr.voice`
//! ([`twr_core::event::VOICE_KEY`]). Anything else burns the token, as does `voice.cancel`.
//!
//! The orchestrator never reaches this: `voice.confirm` and `voice.cancel` are not among its
//! methods (`server::ORCHESTRATOR_METHODS`), nor tools of its MCP server, and both refuse it
//! here too (`relay_forbidden`). Items the hub may not propose are screen only
//! (`AttentionItem::screen_only`, [`twr_core::spoken::classify`]): the hand-back says so.
//!
//! Proposals live in memory only: a restarted hub has none, and a token it never issued is
//! `voice_unknown`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use twr_core::proto::{codes, RpcError};
use twr_decisions::code::command::Scene;
use twr_decisions::code::voice::{self, Item, NoProposal};

use super::attention::Provenance;
use super::{rpc, AnswerFor, Caller, Core, Hub, Response};

/// How long a proposal's token lives from when the hub issues it. The client closes its own
/// window sooner: ten seconds after the read-back finished playing and the echo gap after it
/// (`docs/voice.md`); the hub's bound covers the read-back itself.
pub(super) const WINDOW: Duration = Duration::from_secs(20);

/// The most proposals open at once, across devices: the oldest goes first.
const MAX_OPEN: usize = 64;

/// The longest `session` a client may name (`say` `voice_confirm.session`).
pub const SESSION_MAX: usize = 128;

/// What the client may say when a confirmation fails, by error code.
pub(super) mod said {
    /// [`twr_core::proto::codes::VOICE_UNKNOWN`].
    pub const UNKNOWN: &str = "That confirmation is no longer open; look at the screen.";
    /// [`twr_core::proto::codes::VOICE_EXPIRED`].
    pub const EXPIRED: &str = "That took too long, so nothing was answered; look at the screen.";
    /// [`twr_core::proto::codes::VOICE_CHANGED`].
    pub const CHANGED: &str = "That request changed; look at the screen.";
    /// Any other refusal of the answer itself (its code is `attention.respond`'s).
    pub const UNANSWERABLE: &str =
        "That request can't be answered right now, so nothing was answered; look at the screen.";
}

/// One open proposal.
#[derive(Debug, Clone)]
pub(super) struct Pending {
    /// The caller it was issued to (`Caller::source`, as text): a paired device's identity,
    /// or a local client's name.
    owner: String,
    /// The client's session (`say` `voice_confirm.session`).
    session: String,
    attn_id: String,
    revision: u64,
    thread: String,
    option: String,
    option_index: Option<usize>,
    verb: String,
    confirm_phrase: String,
    readback: String,
    /// The transcript that asked for it.
    heard: String,
    issued: Instant,
}

/// The open proposals, by token. Memory only.
#[derive(Debug, Default)]
pub(super) struct Proposals {
    open: HashMap<String, Pending>,
}

impl Proposals {
    /// Issues `p`: its token. Expired proposals go, and so does any other one of the same
    /// device and session (one confirmation waits per session), and the oldest when
    /// [`MAX_OPEN`] are open.
    fn issue(&mut self, p: Pending) -> Result<String, RpcError> {
        let now = Instant::now();
        self.open.retain(|_, o| {
            now.duration_since(o.issued) < WINDOW && !(o.owner == p.owner && o.session == p.session)
        });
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
}

/// What `say` hands back with a spoken message that reads as a command ([`Core::voice_offer`]).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Offer {
    /// Nothing more: no single item, or the device did not opt in.
    None,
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

impl Core {
    /// What `say` hands back with `message`, a transcript that reads as a command, beside
    /// `heard` and `reason` (module docs): for exactly one answer to one item the user had
    /// seen (at control position `seen`), a proposal when `session` is the device's opt-in
    /// session and the item may be confirmed by voice, `ScreenOnly` when it may not; nothing
    /// otherwise.
    pub(super) fn voice_offer(
        &mut self,
        message: &str,
        seen: Option<u64>,
        caller: &Caller,
        session: Option<&str>,
    ) -> Result<Offer, RpcError> {
        if caller.is_orchestrator() {
            return Ok(Offer::None);
        }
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
        if self
            .check_answer_basis(&answer.attn_id, &item, caller, AnswerFor::SeenBy(seen))
            .is_err()
        {
            return Ok(Offer::None);
        }
        // The hub's own cards, whatever the fold made of them: answered on screen.
        let id = item.attn_id.as_str();
        let hub_card = item.thread == twr_core::event::HUB_THREAD
            || self.hub_cards.contains_key(id)
            || self.delete_cards.contains_key(id)
            || self.loops.cards.contains_key(id)
            || self.loops.stuck.contains_key(id)
            || self.disk.cards.contains_key(id)
            || self.after.cards.contains_key(id)
            || self.idle_offer(id).is_some()
            || self.hung_card(id)
            || self.hub_questions.contains_key(id);
        let screen_only = if hub_card {
            Some(voice::reasons::HUB.to_string())
        } else {
            item.screen_only.clone()
        };
        let name = self.thread_name(&item.thread);
        let proposed = voice::propose(
            &name,
            Item {
                reason: item.reason,
                options: &item.options,
                spoken: item.spoken.as_ref(),
                screen_only: screen_only.as_deref(),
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
        let Some(session) = session else {
            return Ok(Offer::None);
        };
        let expires_at = chrono::Utc::now()
            + chrono::Duration::from_std(WINDOW).unwrap_or_else(|_| chrono::Duration::seconds(20));
        let token = self.voice.issue(Pending {
            owner: caller.source().to_string(),
            session: session.to_string(),
            attn_id: item.attn_id.clone(),
            revision: item.revision,
            thread: item.thread.clone(),
            option: rb.option.clone(),
            option_index: rb.option_index,
            verb: rb.verb.clone(),
            confirm_phrase: rb.confirm_phrase.clone(),
            readback: rb.readback.clone(),
            heard: message.to_string(),
            issued: Instant::now(),
        })?;
        Ok(Offer::Proposal(json!({
            "token": token,
            "attn_id": item.attn_id,
            "revision": item.revision,
            "thread": item.thread,
            "thread_name": name,
            "reason": item.reason,
            "option": rb.option,
            "option_index": rb.option_index,
            "verb": rb.verb,
            "readback": rb.readback,
            "confirm_phrase": rb.confirm_phrase,
            "expires_at": expires_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "window_ms": WINDOW.as_millis() as u64,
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
    /// What the device heard: the confirm phrase, exactly (case, punctuation and spacing
    /// aside).
    pub phrase: String,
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

/// The longest token accepted (a token is 64 hex digits).
const TOKEN_MAX: usize = 128;

impl Hub {
    /// `voice.confirm {token, session, phrase}`: answers the proposal's item with its option,
    /// as the user (module docs). The token is used up whatever happens. Refused, nothing
    /// answered, each with a sentence the client may say as its message:
    /// `voice_unknown` (no such open token, or another device's or session's),
    /// `voice_expired` (past [`WINDOW`]), `voice_mismatch` (not the confirm phrase),
    /// `voice_changed` (the item was answered, withdrawn or raised again since); and as
    /// `attention.respond` would refuse the answer (`conflict` when its runtime stopped,
    /// `box_offline`, a device's scope: `forbidden`), with [`said::UNANSWERABLE`].
    /// The orchestrator: `relay_forbidden`.
    pub fn voice_confirm(&self, p: ConfirmParams, caller: &Caller) -> Result<Value, RpcError> {
        if caller.is_orchestrator() {
            return Err(rpc(
                codes::RELAY_FORBIDDEN,
                "only the user confirms a spoken approval",
            ));
        }
        if p.token.len() > TOKEN_MAX || p.session.len() > SESSION_MAX || p.phrase.len() > 256 {
            return Err(rpc(
                codes::BAD_REQUEST,
                "token, session or phrase is too long",
            ));
        }
        let mut core = self.inner.core();
        let Some(pending) = core.voice.take(&p.token) else {
            return Err(rpc(codes::VOICE_UNKNOWN, said::UNKNOWN));
        };
        if pending.owner != caller.source().to_string() || pending.session != p.session {
            return Err(rpc(codes::VOICE_UNKNOWN, said::UNKNOWN));
        }
        if pending.issued.elapsed() >= WINDOW {
            return Err(rpc(codes::VOICE_EXPIRED, said::EXPIRED));
        }
        if !voice::confirm_phrase_matches(&p.phrase, &pending.confirm_phrase) {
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
        let name = core.thread_name(&pending.thread);
        let name = voice::speakable_name(&name);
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
        }
    }

    /// `voice.cancel {token, session}`: drops the proposal ("never mind", the client's Never
    /// mind button, its window closing): `{cancelled}`, false when no such proposal of this
    /// device and session was open (another's is left as it is). The orchestrator:
    /// `relay_forbidden`.
    pub fn voice_cancel(&self, p: CancelParams, caller: &Caller) -> Result<Value, RpcError> {
        if caller.is_orchestrator() {
            return Err(rpc(
                codes::RELAY_FORBIDDEN,
                "only the user cancels a spoken approval",
            ));
        }
        let mut core = self.inner.core();
        let owner = caller.source().to_string();
        let mine = core
            .voice
            .open
            .get(&p.token)
            .is_some_and(|o| o.owner == owner && o.session == p.session);
        if mine {
            core.voice.take(&p.token);
        }
        Ok(json!({ "cancelled": mine }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(owner: &str, session: &str) -> Pending {
        Pending {
            owner: owner.into(),
            session: session.into(),
            attn_id: "a".into(),
            revision: 1,
            thread: "t".into(),
            option: "allow".into(),
            option_index: Some(0),
            verb: "allow".into(),
            confirm_phrase: "confirm allow".into(),
            readback: String::new(),
            heard: String::new(),
            issued: Instant::now(),
        }
    }

    #[test]
    fn one_proposal_per_session_and_tokens_are_single_use() {
        let mut p = Proposals::default();
        let a = p.issue(pending("user:desktop", "s1234567")).unwrap();
        let b = p.issue(pending("user:desktop", "s1234567")).unwrap();
        assert_ne!(a, b);
        assert!(
            p.take(&a).is_none(),
            "a later proposal of the session replaces it"
        );
        let c = p.issue(pending("user:device:x", "s1234567")).unwrap();
        assert!(p.take(&b).is_some());
        assert!(p.take(&b).is_none(), "used up");
        assert!(p.take(&c).is_some());
    }

    #[test]
    fn the_oldest_goes_when_full() {
        let mut p = Proposals::default();
        let first = p.issue(pending("user:a", "session-0")).unwrap();
        for i in 1..MAX_OPEN {
            p.issue(pending("user:a", &format!("session-{i}"))).unwrap();
        }
        assert!(p.open.contains_key(&first));
        p.issue(pending("user:a", "session-new")).unwrap();
        assert!(!p.open.contains_key(&first));
        assert_eq!(p.open.len(), MAX_OPEN);
    }

    #[test]
    fn sessions() {
        assert!(valid_session("abcd-1234_XY"));
        assert!(!valid_session("short"));
        assert!(!valid_session("has space in it"));
        assert!(!valid_session(&"x".repeat(SESSION_MAX + 1)));
    }
}

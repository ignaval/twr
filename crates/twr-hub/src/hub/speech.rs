//! Reading the orchestrator's messages aloud (`speech.*`, `docs/read-aloud.md`): the speakers
//! attached to the hub (`twr speak`, the TUI's own), what each one is sent, and the user's
//! requests and controls for them. The hub sends; whether a message plays is the speaker's
//! (its live switch, its queue).
//!
//! - **Speakers** (`speech.attach`): kept in memory while their connection lasts, never
//!   recorded. One per device: a second speaker of a device attached meanwhile is `conflict`
//!   (it retries: that is its standby). Its connection closing detaches it and ends its feed.
//!   `speech.state` on that connection reports what it plays, for `speech.status`.
//! - **The feed** of a speaker: the orchestrator's thread, followed across switches and
//!   resets. The control stream is subscribed first, then the orchestrator thread read, then
//!   that thread subscribed (its head taken with the subscription): a switch at any point is
//!   seen at the read or as a control item after it. At attach, a thread the speaker has a
//!   watermark for goes on after it, what was said longer than `catchup_secs` ago counted in
//!   one `missed` (sent before the next message), the rest sent as `catchup`; one it has none
//!   for goes on from its head (nothing older). On a switch the feed first handles what the
//!   thread left has logged already (without waiting) and sends a text it still holds as its
//!   turn's reply (the switch ends that turn), then sends `orchestrator` and reads the new
//!   thread from its start (after the attach's watermark for it, if any), all of it live: the
//!   speaker was there while it was said, so nothing is aged into `missed`. A request-only
//!   speaker ([`SpeechAttachParams::request_only`]) has no feed: nothing live, no catch-up, no
//!   `missed` and no `orchestrator` item (its ack names no orchestrator), so it never handles
//!   what the device's other speakers have yet to hear.
//!   A subscription that fails (a store read) is made again after a pause (1 s, doubling up
//!   to 30 s), after the last event handled: nothing repeated, nothing lost.
//! - **What is read:** the final `agent.text`s (never a delta, thinking, a tool call or its
//!   result) of conversation turns ([`speakable_turn`]: never a handoff or a compaction, and a
//!   turn whose `turn.started` cannot be read, or its `ext` from the blob store, is silent),
//!   the user's own only with `turn_from = mine`, none of a turn the user took back
//!   (`turn.withdrawn`) from then on (one sent before cannot be unsaid; one held is dropped). A
//!   text is a reply (the turn's last) or commentary (one before):
//!   Codex says which (`ext.codex.phase`); otherwise a speaker that reads both gets it at once
//!   as a `message`, and one that reads either kind alone gets it once the turn says
//!   (the next text of the turn: commentary; the turn's end: its reply). Each text is read
//!   whole from the blob store when it was capped (`truncated` when that fails), at most
//!   [`TEXT_MAX`] bytes.
//! - **Requests** (`speech.request`): the last `last` messages of a thread (the orchestrator's
//!   by default), or the one `seq` names (its final `agent.text`, or a delta of it), sent to
//!   the speakers asked (a name or device; all by default) as one batch: a `replace` and its
//!   messages, oldest first, with nothing else sent to that speaker in between (one sender at
//!   a time per speaker), so two requests never interleave.
//! - **Follows** (`speech.request` with `follow`): a turn's answer read as it is written, by a
//!   [`Follower`] task reading the turn from its start (see there): Codex's final answer from
//!   its first sentence (its deltas carry `ext.codex.phase`), another runtime's reply at the
//!   turn's end (only of a turn that completed); a turn that had ended is read as stored, a
//!   batch as `seq` would. The `follow` item goes to each speaker as the request is taken,
//!   before anything its feed sends after (a live message of the turn is then the follow's,
//!   not read twice), and `follow_end` once the follow is over. A request or a `stop` sent to
//!   a speaker since ends it there ([`Outbox::follows`]), and a follow with no speaker left
//!   ends at once ([`Speakers::moved`]).
//! - **Controls** (`speech.control`): stop, pause, resume, skip, live, voice, rate, sent to the
//!   speakers asked.
//! - **Announcements**, only to a speaker whose attach reads `attention` (an older speaker
//!   never asks, and never gets an item it doesn't know): when an attention item is raised
//!   after the speaker attached, its feed says so in a fixed sentence naming the thread
//!   ([`announcement`]: `api needs your permission`, `twr has a question for you` for the
//!   hub's own), never the item's summary, command or any agent's words. Which raises count is
//!   the notifications' rule ([`Policy`]): a new item, not one raised again while open, nor a
//!   delete card a user client asked for. A raise is held for [`Candidate::hold`] (an answer
//!   given at once, a crash retried, says nothing) and a thread's raises held together are
//!   one announcement, of the most urgent; one whose items are all closed by then is not
//!   sent. Its key is the thread's id: the speaker replaces one of the same key still
//!   waiting, and once every item an announcement said is closed (answered, withdrawn, its
//!   thread stopped or deleted) the feed sends `retract` for its key, which drops it if it
//!   still waits. Live only: an item raised while the speaker was away is never announced
//!   (the control stream is read from the attach on), nothing is counted in `missed`, and no
//!   watermark moves.
//!
//! Nothing any `speech.*` method does is recorded in the event log. Users only: the
//! orchestrator gets `unauthorized` (and the server lets neither it nor agents call them).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use twr_core::blob::{has_capped, hydrate_with};
use twr_core::event::*;
use twr_core::notify::{still_due, Candidate, NotifyEvent, Policy};
use twr_core::proto::{codes, RpcError};
use twr_core::speech::{
    announcement, cap_text, clean, name_error, speakable_turn, turn_is_users, CtlOp, MsgKind,
    Origin, ReadKind, SpeakerStatus, SpeechAttachAck, SpeechAttachParams, SpeechControlParams,
    SpeechControlResult, SpeechItem, SpeechReadParams, SpeechRequestResult, SpeechStateParams,
    SpeechStatus, Streamed, TurnsRead, FOLLOW_BUFFER_BYTES, FOLLOW_BUFFER_MESSAGES,
    FOLLOW_MAX_SECS, FOLLOW_START_SECS, REQUEST_MAX, TEXT_MAX,
};

use super::{internal, rpc, Caller, ControlSubscription, Hub, ThreadSubscription};
use crate::store;

/// Items waiting for a speaker's connection, at most: past it the feed waits (no item is
/// lost), and so do requests and controls, up to [`SEND_WAIT`].
pub const QUEUE: usize = 1024;
/// How long a request or a control waits to be sent to one speaker (another batch being
/// sent to it, its queue full) before it leaves that speaker out.
pub const SEND_WAIT: Duration = Duration::from_secs(5);
/// Turns whose readability a feed remembers.
const TURNS_KEPT: usize = 256;
/// Final texts a request reads per page, and pages at most.
const PAGE: usize = 64;
const PAGES: usize = 20;
/// The longest `error` of a speaker's state kept, in characters.
const STATE_ERROR_MAX: usize = 300;
/// How long a feed whose subscription failed waits before it subscribes again, first and at
/// most (doubling in between).
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);
/// How long a feed reads on in the orchestrator it leaves for a new one, through what that
/// thread had when the switch was seen (`Feed::leave`): the rest is stored, so it comes at
/// once; this only bounds a store that stopped answering.
const LEAVE_WAIT: Duration = Duration::from_secs(10);

/// The speakers attached, by key (the order they attached in).
#[derive(Default)]
pub(super) struct Speakers {
    next_key: u64,
    next_batch: u64,
    by_key: BTreeMap<u64, Speaker>,
    /// Woken whenever a speaker's follows are replaced ([`Outbox::supersede`]: a
    /// request, a `stop`, a new follow) or it detaches: a [`Follower`] waiting on a quiet turn
    /// checks then whether any of its speakers is left, and ends without one.
    moved: Arc<tokio::sync::Notify>,
    /// The [`Follower`]s running ([`Hub::speech_followers`]).
    followers: Arc<std::sync::atomic::AtomicUsize>,
}

/// An attached speaker.
struct Speaker {
    device: String,
    /// This registration's id ([`SpeechAttachAck::attachment`]): random, new per attach.
    attachment: String,
    name: String,
    engine: String,
    voice: Option<String>,
    live: bool,
    /// [`SpeechAttachParams::request_only`]: only a request naming it reaches it.
    request_only: bool,
    attached_at: DateTime<Utc>,
    /// What it last reported (`speech.state`).
    state: Option<SpeechStateParams>,
    out: Arc<Outbox>,
    feed: tokio::task::AbortHandle,
}

/// Where everything sent to one speaker goes, one sender at a time. Only its feed holds the
/// channel's sender for good: once the feed ends, the speaker's stream ends.
struct Outbox {
    turn: tokio::sync::Mutex<()>,
    tx: mpsc::WeakSender<SpeechItem>,
    /// Which follow may send here ([`Follows`]). A follow checks it under [`Outbox::turn`],
    /// as it sends ([`Outbox::send_following`]): a request or stop takes that lock after it
    /// moved it on, so nothing of a follow it ended can be sent after it.
    follows: std::sync::Mutex<Follows>,
    /// [`Speakers::moved`], woken each time `follows` moves.
    moved: Arc<tokio::sync::Notify>,
}

/// What may send to a speaker: what began under the current `gen`. Every request and every
/// `stop` sent to it moves `gen` on before it is sent ([`Outbox::supersede`]), so a follow
/// begun under an older value sends it nothing more ([`Follower`]), but only a newer one than
/// the last that did (by batch: a hub numbers them in the order it takes them): one that
/// waited on another speaker and reaches this one after a newer one never ends the newer.
#[derive(Debug, Default)]
struct Follows {
    /// The batch of the last request or stop that moved `gen`.
    batch: u64,
    gen: u64,
    /// The follow (its batch) the speaker was last sent the start of, while nothing it was
    /// sent since ended it there (its end, a request, a stop): what is replaced next must end
    /// it on the speaker, even when what replaces it finds no room ([`Outbox::send_replacing`]).
    unended: Option<u64>,
}

/// How a send to a speaker went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivery {
    Sent,
    /// A request or a stop replaced the follow that sent it: nothing was sent.
    Replaced,
    /// The speaker is gone.
    Gone,
    /// No room in its queue in time (another sender held it, or the speaker reads slowly):
    /// nothing was sent.
    Full,
}

/// How long the end of a follow ([`SpeechItem::FollowEnd`]) a speaker had no room for is tried
/// again ([`Outbox::end_follow_later`]), at most, and how often.
const FOLLOW_END_WAIT: Duration = Duration::from_secs(FOLLOW_MAX_SECS);
const FOLLOW_END_RETRY: Duration = Duration::from_millis(250);

impl Outbox {
    fn follows(&self) -> std::sync::MutexGuard<'_, Follows> {
        self.follows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Ends the follows that send to this speaker for request or stop `batch` (and wakes
    /// them, so one with no speaker left ends now): the value what replaces them is sent
    /// under. `None` when a newer request or stop did already: this one must not end what
    /// that one began, nor reach the speaker after it. Called before what replaces them is
    /// sent.
    fn supersede(&self, batch: u64) -> Option<u64> {
        let gen = {
            let mut f = self.follows();
            if batch <= f.batch {
                return None;
            }
            f.batch = batch;
            f.gen += 1;
            f.gen
        };
        self.moved.notify_waiters();
        Some(gen)
    }

    /// Ends the follows that send to this speaker, whatever comes next (it detaches).
    fn end_follows(&self) {
        self.follows().gen += 1;
        self.moved.notify_waiters();
    }

    /// Ends follow `batch` here if it is still the last request this speaker got (the user
    /// stopped it on the speaker itself): nothing more of it is sent here.
    fn stop_follow(&self, batch: u64) {
        {
            let mut f = self.follows();
            if f.unended == Some(batch) {
                f.unended = None;
            }
            if f.batch != batch {
                return;
            }
            f.gen += 1;
        }
        self.moved.notify_waiters();
    }

    /// The speaker was sent the end of follow `batch`: it has nothing left to end.
    fn follow_over(&self, batch: u64) {
        let mut f = self.follows();
        if f.unended == Some(batch) {
            f.unended = None;
        }
    }

    /// Whether the speaker is gone (detached): nothing sent here reaches anyone.
    fn gone(&self) -> bool {
        self.tx.upgrade().is_none_or(|tx| tx.is_closed())
    }

    /// Whether a follow begun under `gen` may still send here.
    fn follows_at(&self, gen: u64) -> bool {
        self.follows().gen == gen
    }
}

impl Outbox {
    /// Sends `items` in order with nothing of another sender's between them, all or none:
    /// room for every one is reserved first, so a batch is never cut short; `false` when the
    /// speaker is gone or no room came within [`SEND_WAIT`] (then none was sent).
    async fn send_all(&self, items: &[SpeechItem]) -> bool {
        self.send_if(items, None).await == Delivery::Sent
    }

    /// [`Outbox::send_all`] for what began under `gen` (a follow, a request): nothing sent
    /// once a request or a stop replaced it, checked under the lock, right before sending.
    async fn send_following(&self, items: &[SpeechItem], gen: u64) -> Delivery {
        self.send_if(items, Some(gen)).await
    }

    async fn send_if(&self, items: &[SpeechItem], gen: Option<u64>) -> Delivery {
        self.send_noting(items, gen, None).await
    }

    /// What replaces the follows here, sent for request or stop `batch` (`follow`: the start
    /// of follow `batch`) under `gen`, the value [`Outbox::supersede`] gave it. Sent, the
    /// speaker ends there the follow it was sent before (and follows this one). Not sent for
    /// want of room ([`Delivery::Full`]), the follow it was sent before (already ended here)
    /// still gets its end, once the speaker has room ([`Outbox::end_follow_later`]): without
    /// it the speaker would report that follow under way for as long as it waits.
    async fn send_replacing(
        self: &Arc<Self>,
        items: &[SpeechItem],
        gen: u64,
        batch: u64,
        follow: bool,
    ) -> Delivery {
        let sent = self
            .send_noting(items, Some(gen), Some((batch, follow)))
            .await;
        if sent == Delivery::Full {
            let unended = self.follows().unended;
            if let Some(u) = unended {
                Arc::clone(self).end_follow_later(u, gen);
            }
        }
        sent
    }

    /// [`Outbox::send_if`]; once sent, still under the lock, with `replacing` (what
    /// [`Outbox::send_replacing`] sends: its batch, and whether it starts a follow), the follow
    /// the speaker has left to end is this one, or none.
    async fn send_noting(
        &self,
        items: &[SpeechItem],
        gen: Option<u64>,
        replacing: Option<(u64, bool)>,
    ) -> Delivery {
        tokio::time::timeout(SEND_WAIT, async {
            let _turn = self.turn.lock().await;
            if gen.is_some_and(|g| !self.follows_at(g)) {
                return Delivery::Replaced;
            }
            let Some(tx) = self.tx.upgrade() else {
                return Delivery::Gone;
            };
            // More than its whole queue: there is never room for it (tokio refuses such a
            // reservation at once, as it does for a closed queue). The speaker is still
            // there: what a replacement it was would have ended must still end
            // ([`Outbox::send_replacing`]). [`fit_batch`] keeps batches within it.
            if items.len() > tx.max_capacity() {
                tracing::warn!(items = items.len(), "a send larger than a speaker's queue");
                return Delivery::Full;
            }
            let Ok(permits) = tx.reserve_many(items.len()).await else {
                return Delivery::Gone;
            };
            // Replaced while room was awaited: the room goes unused.
            if gen.is_some_and(|g| !self.follows_at(g)) {
                return Delivery::Replaced;
            }
            for (permit, item) in permits.zip(items) {
                permit.send(item.clone());
            }
            if let Some((batch, follow)) = replacing {
                let mut f = self.follows();
                if f.unended.is_none_or(|u| u < batch) {
                    f.unended = follow.then_some(batch);
                }
            }
            Delivery::Sent
        })
        .await
        .unwrap_or(Delivery::Full)
    }

    /// The end of follow `batch`, begun under `gen`, which found no room ([`Delivery::Full`]): sent
    /// as soon as the speaker's queue has room, unless a request or a stop replaced the
    /// follow meanwhile (the speaker ends it then) or the speaker went away, for up to
    /// [`FOLLOW_END_WAIT`]. Without it the speaker would report the follow under way for
    /// as long as it waits for an end that never comes. The lock is never held while it waits.
    fn end_follow_later(self: Arc<Self>, batch: u64, gen: u64) {
        tokio::spawn(async move {
            let until = tokio::time::Instant::now() + FOLLOW_END_WAIT;
            loop {
                match self
                    .try_send_following(SpeechItem::FollowEnd { batch }, gen)
                    .await
                {
                    Delivery::Full => {}
                    Delivery::Sent => return self.follow_over(batch),
                    Delivery::Replaced | Delivery::Gone => return,
                }
                if tokio::time::Instant::now() >= until {
                    tracing::debug!(batch, "a follow's end found no room");
                    return;
                }
                tokio::time::sleep(FOLLOW_END_RETRY).await;
            }
        });
    }

    /// [`Outbox::send_following`] of one item without waiting for room: [`Delivery::Full`] at once
    /// when there is none.
    async fn try_send_following(&self, item: SpeechItem, gen: u64) -> Delivery {
        let Ok(_turn) = tokio::time::timeout(SEND_WAIT, self.turn.lock()).await else {
            return Delivery::Full;
        };
        if !self.follows_at(gen) {
            return Delivery::Replaced;
        }
        let Some(tx) = self.tx.upgrade() else {
            return Delivery::Gone;
        };
        let sent = match tx.try_reserve() {
            Ok(permit) => {
                permit.send(item);
                Delivery::Sent
            }
            Err(mpsc::error::TrySendError::Full(())) => Delivery::Full,
            Err(mpsc::error::TrySendError::Closed(())) => Delivery::Gone,
        };
        sent
    }
}

/// An attached speaker as its connection serves it ([`Hub::speech_attach`]): the ack, then its
/// items. Dropping it detaches the speaker and ends its feed.
pub struct SpeechAttachment {
    ack: SpeechAttachAck,
    rx: mpsc::Receiver<SpeechItem>,
    detach: Detach,
}

impl SpeechAttachment {
    /// The ack: the orchestrator thread followed and its head.
    pub fn ack(&self) -> &SpeechAttachAck {
        &self.ack
    }

    /// The speaker's key (`speech.state` names it).
    pub fn key(&self) -> u64 {
        self.detach.key
    }

    /// The next item; `None` once the feed ended (the hub stopped).
    pub async fn next(&mut self) -> Option<SpeechItem> {
        self.rx.recv().await
    }
}

/// Removes a speaker and ends its feed when dropped.
struct Detach {
    hub: Hub,
    key: u64,
}

impl Drop for Detach {
    fn drop(&mut self) {
        let gone = self.hub.speakers().by_key.remove(&self.key);
        if let Some(s) = gone {
            // Its follows end now, not when they next have something to send.
            s.out.end_follows();
            s.feed.abort();
        }
    }
}

/// What a speaker reads, from its attach.
struct Wants {
    /// Sent the orchestrator's messages, live and caught up (not a request-only speaker).
    feed: bool,
    replies: bool,
    commentary: bool,
    /// Announcements of attention items ([`ReadKind::Attention`]).
    attention: bool,
    mine_only: bool,
    watermarks: BTreeMap<String, u64>,
}

impl Wants {
    /// Whether a text of `kind` is read.
    fn reads(&self, kind: MsgKind) -> bool {
        match kind {
            MsgKind::Reply => self.replies,
            MsgKind::Commentary => self.commentary,
            MsgKind::Message => true,
        }
    }
}

/// The backlog a feed reads after a watermark: the events up to `head`, those of before
/// `cutoff` counted (`count`, the newest `upto`) instead of sent.
struct Backlog {
    head: u64,
    cutoff: DateTime<Utc>,
    count: u64,
    upto: u64,
}

/// The thread a feed follows.
struct Follow {
    thread: String,
    sub: ThreadSubscription,
    /// The last seq handled (or skipped at the start): a subscription made again goes on
    /// after it.
    last: u64,
    backlog: Option<Backlog>,
    /// Whether each turn's texts are read.
    turns: BTreeMap<u64, bool>,
    /// A text held until its turn says what it is (a speaker reading one kind alone).
    held: Option<Arc<Event>>,
}

impl Follow {
    /// Follows `thread` after `watermark`, or from its head without one. With `catchup` (an
    /// attach's), the catch-up rule applies to what comes after the watermark, from now back
    /// `catchup`; without it (a new orchestrator), all of it is live.
    fn open(
        hub: &Hub,
        thread: &str,
        watermark: Option<u64>,
        catchup: Option<chrono::Duration>,
    ) -> Result<Follow, RpcError> {
        let mut sub = hub.subscribe_thread(thread, 0)?;
        let head = sub.head();
        let last = watermark.unwrap_or(head);
        sub.start_after(last);
        let backlog = match (watermark, catchup) {
            (Some(w), Some(catchup)) if w < head => Some(Backlog {
                head,
                cutoff: Utc::now() - catchup,
                count: 0,
                upto: 0,
            }),
            _ => None,
        };
        Ok(Follow {
            thread: sub.thread().to_string(),
            sub,
            last,
            backlog,
            turns: BTreeMap::new(),
            held: None,
        })
    }

    /// Why `ev` goes (live, or catch-up after the watermark); `None` when it is counted as
    /// missed instead.
    fn origin(&mut self, ev: &Event) -> Option<Origin> {
        match self.backlog.as_mut() {
            Some(b) if ev.seq <= b.head => {
                if ev.ts < b.cutoff {
                    b.count += 1;
                    b.upto = b.upto.max(ev.seq);
                    None
                } else {
                    Some(Origin::Catchup)
                }
            }
            _ => Some(Origin::Live),
        }
    }

    /// The `missed` item of what was counted since the last one, if anything was.
    fn take_missed(&mut self) -> Option<SpeechItem> {
        let b = self.backlog.as_mut().filter(|b| b.count > 0)?;
        let item = SpeechItem::Missed {
            thread: self.thread.clone(),
            count: b.count,
            upto: b.upto,
        };
        b.count = 0;
        Some(item)
    }

    /// Subscribes to the thread again, after the last event handled; what it remembers (the
    /// backlog, the turns, a text held) stays.
    fn resubscribe(&mut self, hub: &Hub) -> Result<(), RpcError> {
        let mut sub = hub.subscribe_thread(&self.thread, 0)?;
        sub.start_after(self.last);
        self.sub = sub;
        Ok(())
    }

    /// Remembers whether `turn`'s texts are read.
    fn remember(&mut self, turn: u64, readable: bool) {
        self.turns.insert(turn, readable);
        while self.turns.len() > TURNS_KEPT {
            self.turns.pop_first();
        }
    }
}

/// The attention events an announcement can be about: all of an item's, none of a report's
/// or a reply's.
const ANNOUNCED: &[NotifyEvent] = &[
    NotifyEvent::Permission,
    NotifyEvent::Question,
    NotifyEvent::Confirm,
    NotifyEvent::Error,
    NotifyEvent::Review,
    NotifyEvent::Hung,
    NotifyEvent::Offline,
    NotifyEvent::Stalled,
];

/// The announcements of a feed whose speaker reads `attention` (see the module docs): the
/// raises held, and what each thread's last announcement said while any of it is open. Its
/// candidates carry no text: the item's summary is never kept.
struct Announcer {
    /// Which raises are news.
    policy: Policy,
    /// Per thread, the raises held and when they are due.
    held: BTreeMap<String, (tokio::time::Instant, Vec<Candidate>)>,
    /// Per thread (the announcements' key), the raises announced whose items may be open.
    said: BTreeMap<String, Vec<Candidate>>,
}

impl Announcer {
    fn new() -> Announcer {
        Announcer {
            policy: Policy::new(ANNOUNCED),
            held: BTreeMap::new(),
            said: BTreeMap::new(),
        }
    }

    /// When the next held raises are due.
    fn next_due(&self) -> Option<tokio::time::Instant> {
        self.held.values().map(|(at, _)| *at).min()
    }

    /// Live control event `ev` at `gseq`: a raise that is news is held (with its thread's
    /// other raises held, until the latest of their holds); the keys of announcements none of
    /// whose items is open any more, to retract.
    fn observe(&mut self, hub: &Hub, gseq: u64, ev: &Event) -> Vec<String> {
        let closes = matches!(
            ev.body,
            EventBody::AttentionResolved(_)
                | EventBody::ThreadCrashed(_)
                | EventBody::ThreadStopped(_)
                | EventBody::ThreadParked(_)
                | EventBody::ThreadDeleted(_)
        );
        let raised = matches!(ev.body, EventBody::AttentionRaised(_));
        if !raised && !(closes && !self.said.is_empty()) {
            return Vec::new();
        }
        let core = hub.inner.core();
        if raised {
            // Judged by the state now, which may be past `ev`: an item closed meanwhile is no
            // news, and one opened again since is the later raise's.
            let c = self
                .policy
                .observe(ev, Some(gseq), &core.registry, &core.attention);
            if let Some(mut c) = c {
                c.text.clear();
                let at = tokio::time::Instant::now() + c.hold();
                let (due, held) = self
                    .held
                    .entry(c.thread.clone())
                    .or_insert_with(|| (at, Vec::new()));
                *due = (*due).max(at);
                held.push(c);
            }
            return Vec::new();
        }
        let mut gone = Vec::new();
        self.said.retain(|key, said| {
            said.retain(|c| still_due(c, &core.registry, &core.attention));
            if said.is_empty() {
                gone.push(key.clone());
            }
            !said.is_empty()
        });
        gone
    }

    /// The announcements due at `now`: per thread whose held raises are due, one of the most
    /// urgent of them still open, if any is.
    fn take_due(&mut self, hub: &Hub, now: tokio::time::Instant) -> Vec<SpeechItem> {
        let due: Vec<String> = self
            .held
            .iter()
            .filter(|(_, (at, _))| *at <= now)
            .map(|(t, _)| t.clone())
            .collect();
        if due.is_empty() {
            return Vec::new();
        }
        let core = hub.inner.core();
        let mut out = Vec::new();
        for thread in due {
            let Some((_, held)) = self.held.remove(&thread) else {
                continue;
            };
            let open: Vec<Candidate> = held
                .into_iter()
                .filter(|c| still_due(c, &core.registry, &core.attention))
                .collect();
            let Some(top) = open.iter().min_by_key(|c| c.event) else {
                continue;
            };
            let text = announcement(top.event, &top.who, thread == HUB_THREAD);
            out.push(SpeechItem::Announce {
                key: thread.clone(),
                text,
            });
            let said = self.said.entry(thread).or_default();
            said.retain(|c| still_due(c, &core.registry, &core.attention));
            said.extend(open);
        }
        out
    }
}

/// Waits until `at`; never, without it.
async fn sleep_until_opt(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// A speaker's feed task.
struct Feed {
    hub: Hub,
    wants: Wants,
    tx: mpsc::Sender<SpeechItem>,
    out: Arc<Outbox>,
}

/// What a feed woke for.
enum Wake {
    Control(anyhow::Result<Option<super::ControlItem>>),
    Event(anyhow::Result<Option<Arc<Event>>>),
    /// Time to subscribe again to the thread whose subscription failed.
    Retry,
    /// Held raises are due: sent at the top of the loop ([`Announcer::take_due`]).
    Announce,
}

/// The next event of `follow`; never, without one.
async fn next_event(follow: &mut Option<Follow>) -> anyhow::Result<Option<Arc<Event>>> {
    match follow {
        Some(f) => f.sub.next().await,
        None => std::future::pending().await,
    }
}

impl Feed {
    /// Runs until the hub stops or the speaker goes: `following` is the orchestrator thread
    /// as the attach read it, `follow` its subscription (none when there is no orchestrator
    /// or it could not be subscribed).
    async fn run(
        self,
        mut control: ControlSubscription,
        mut following: Option<String>,
        mut follow: Option<Follow>,
        seen: u64,
    ) {
        // The thread followed while its subscription is failed, subscribed again at
        // `retry_at`; the pause before the next try.
        let mut broken: Option<Follow> = None;
        let mut retry_at = tokio::time::Instant::now();
        let mut backoff = RETRY_FIRST;
        let mut announcer = self.wants.attention.then(Announcer::new);
        loop {
            // What is due goes out first, also while control events keep coming (the select
            // below is biased to them).
            if let Some(a) = announcer.as_mut() {
                for item in a.take_due(&self.hub, tokio::time::Instant::now()) {
                    if !self.send(item).await {
                        return;
                    }
                }
            }
            let announce_at = announcer.as_ref().and_then(Announcer::next_due);
            let wake = tokio::select! {
                biased;
                c = control.next() => Wake::Control(c),
                e = next_event(&mut follow) => Wake::Event(e),
                () = tokio::time::sleep_until(retry_at), if broken.is_some() => Wake::Retry,
                () = sleep_until_opt(announce_at) => Wake::Announce,
            };
            match wake {
                // A switch the orchestrator read at attach already reflects (it came between
                // the control subscription and that read) is no switch: the feed began there.
                // Nor is anything else of before the attach news to announce.
                Wake::Control(Ok(Some((gseq, _)))) if gseq <= seen => continue,
                Wake::Control(Ok(Some((gseq, ev)))) => {
                    if let Some(a) = announcer.as_mut() {
                        for key in a.observe(&self.hub, gseq, &ev) {
                            if !self.send(SpeechItem::Retract { key }).await {
                                return;
                            }
                        }
                    }
                    // A switch or a reset is a new orchestrator thread, read from its start,
                    // one after the other in the log's order: each one left is read through
                    // what it said, even when several switches came before the feed got here.
                    // (One made before the control stream was subscribed is the one the feed
                    // started with.)
                    let Some(created) = orchestrator_created(&ev) else {
                        continue;
                    };
                    let now = Some(created);
                    if now == following {
                        continue;
                    }
                    following = now;
                    if let Some(old) = follow.take().or_else(|| broken.take()) {
                        if !self.leave(old).await {
                            return;
                        }
                    }
                    backoff = RETRY_FIRST;
                    let Some(thread) = following.clone().filter(|_| self.wants.feed) else {
                        continue;
                    };
                    let item = SpeechItem::Orchestrator {
                        thread: thread.clone(),
                    };
                    if !self.send(item).await {
                        return;
                    }
                    let from = self.wants.watermarks.get(&thread).copied().unwrap_or(0);
                    match Follow::open(&self.hub, &thread, Some(from), None) {
                        Ok(f) => follow = Some(f),
                        Err(e) => {
                            tracing::debug!(%thread, error = %e.message, "a speaker's feed cannot follow the orchestrator");
                        }
                    }
                }
                Wake::Control(Ok(None)) | Wake::Event(Ok(None)) => return,
                Wake::Control(Err(e)) => {
                    tracing::warn!(error = %format!("{e:#}"), "a speaker's feed lost the control stream");
                    return;
                }
                Wake::Event(Ok(Some(ev))) => {
                    let Some(f) = follow.as_mut() else {
                        continue;
                    };
                    backoff = RETRY_FIRST;
                    if !self.on_event(f, ev).await {
                        return;
                    }
                }
                // A store read failed: subscribed again after a pause, after the last event
                // handled, what the feed remembers of the thread kept.
                Wake::Event(Err(e)) => {
                    tracing::warn!(error = %format!("{e:#}"), retry_in = ?backoff, "a speaker's feed lost the orchestrator thread");
                    broken = follow.take();
                    retry_at = tokio::time::Instant::now() + backoff;
                    backoff = (backoff * 2).min(RETRY_MAX);
                }
                // Sent at the top of the loop.
                Wake::Announce => {}
                Wake::Retry => {
                    let Some(mut f) = broken.take() else {
                        continue;
                    };
                    match f.resubscribe(&self.hub) {
                        Ok(()) => follow = Some(f),
                        // Gone (deleted): the next orchestrator change is followed.
                        Err(e) if e.code == codes::NOT_FOUND => {
                            tracing::debug!(thread = %f.thread, error = %e.message, "a speaker's feed cannot follow the orchestrator");
                        }
                        Err(e) => {
                            tracing::warn!(thread = %f.thread, error = %e.message, retry_in = ?backoff, "a speaker's feed cannot subscribe to the orchestrator again");
                            broken = Some(f);
                            retry_at = tokio::time::Instant::now() + backoff;
                            backoff = (backoff * 2).min(RETRY_MAX);
                        }
                    }
                }
            }
        }
    }

    /// Leaves `f`, the thread followed before a switch: the events it has logged up to now
    /// are handled as usual (all of them, through its head; [`LEAVE_WAIT`] bounds a store
    /// that stopped answering), then
    /// a text it still holds is sent as its turn's reply (the switch ends that turn for this
    /// feed), then what it counted as missed. `false` once the speaker is gone.
    async fn leave(&self, mut f: Follow) -> bool {
        // Through the thread's head as it is now: everything it said before the switch, however
        // much (a long turn's deltas and tools come before its last text).
        let head = match self.hub.subscribe_thread(&f.thread, 0) {
            Ok(s) => s.head(),
            Err(_) => f.last,
        };
        let deadline = tokio::time::Instant::now() + LEAVE_WAIT;
        let mut read = 0u64;
        while f.last < head {
            match tokio::time::timeout_at(deadline, f.sub.next()).await {
                Ok(Ok(Some(ev))) => {
                    if !self.on_event(&mut f, ev).await {
                        return false;
                    }
                    read += 1;
                    if read.is_multiple_of(256) {
                        tokio::task::yield_now().await;
                    }
                }
                Ok(Err(e)) => {
                    tracing::debug!(thread = %f.thread, error = %format!("{e:#}"), "a speaker's feed cannot read the rest of the orchestrator it left");
                    break;
                }
                Ok(Ok(None)) => break,
                Err(_) => {
                    tracing::debug!(thread = %f.thread, "a speaker's feed gave up reading the rest of the orchestrator it left");
                    break;
                }
            }
        }
        if let Some(h) = f.held.take() {
            if !self.deliver(&mut f, &h, MsgKind::Reply).await {
                return false;
            }
        }
        match f.take_missed() {
            Some(m) => self.send(m).await,
            None => true,
        }
    }

    /// Sends `item`; `false` once the speaker is gone.
    async fn send(&self, item: SpeechItem) -> bool {
        let _turn = self.out.turn.lock().await;
        self.tx.send(item).await.is_ok()
    }

    /// Handles one event of the thread followed; `false` once the speaker is gone.
    async fn on_event(&self, f: &mut Follow, ev: Arc<Event>) -> bool {
        f.last = f.last.max(ev.seq);
        let turn = ev.turn;
        let held_turn = f.held.as_ref().and_then(|h| h.turn);
        let ok = match &ev.body {
            EventBody::TurnStarted(_) => {
                // A text held of a turn before is that turn's last: its reply.
                let ok = match f.held.take() {
                    Some(h) if held_turn != turn => self.deliver(f, &h, MsgKind::Reply).await,
                    h => {
                        f.held = h;
                        true
                    }
                };
                if let Some(t) = turn {
                    let readable = self.start_readable(&ev);
                    f.remember(t, readable);
                }
                ok
            }
            EventBody::TurnEnded(_) | EventBody::TurnInterrupted(_) if held_turn == turn => {
                match f.held.take() {
                    Some(h) => self.deliver(f, &h, MsgKind::Reply).await,
                    None => true,
                }
            }
            // Taken back: nothing more of the turn is read, nor what it held.
            EventBody::TurnWithdrawn(_) => {
                if held_turn == turn {
                    f.held = None;
                }
                if let Some(t) = turn {
                    f.remember(t, false);
                }
                true
            }
            EventBody::AgentText(t) if t.is_final && readable_final(&self.hub, &ev) => {
                self.on_final(f, ev.clone(), t).await
            }
            _ => true,
        };
        if !ok {
            return false;
        }
        // The backlog read: what it missed is said now, not with the next message.
        if f.backlog.as_ref().is_some_and(|b| ev.seq >= b.head) {
            if let Some(m) = f.take_missed() {
                return self.send(m).await;
            }
        }
        true
    }

    /// A final text: classified, then sent if the speaker reads its kind (see the module
    /// docs).
    async fn on_final(&self, f: &mut Follow, ev: Arc<Event>, t: &AgentText) -> bool {
        let Some(turn) = ev.turn else {
            return true;
        };
        let readable = match f.turns.get(&turn) {
            Some(r) => *r,
            None => {
                let r = turn_readable(&self.hub, &f.thread, turn, self.wants.mine_only);
                f.remember(turn, r);
                r
            }
        };
        if !readable {
            return true;
        }
        // A text held of this turn had one after it: commentary. Of a turn before: its reply.
        if let Some(h) = f.held.take() {
            let kind = if h.turn == ev.turn {
                MsgKind::Commentary
            } else {
                MsgKind::Reply
            };
            if !self.deliver(f, &h, kind).await {
                return false;
            }
        }
        match phase_kind(t) {
            Some(kind) => self.deliver(f, &ev, kind).await,
            None if self.wants.replies && self.wants.commentary => {
                self.deliver(f, &ev, MsgKind::Message).await
            }
            None => {
                f.held = Some(ev);
                true
            }
        }
    }

    /// Sends final text `ev` as `kind`, when the speaker reads that kind and it is not counted
    /// as missed (what was counted before it goes first).
    async fn deliver(&self, f: &mut Follow, ev: &Event, kind: MsgKind) -> bool {
        if !self.wants.reads(kind) {
            return true;
        }
        let Some(origin) = f.origin(ev) else {
            return true;
        };
        if let Some(m) = f.take_missed() {
            if !self.send(m).await {
                return false;
            }
        }
        match message(&self.hub, ev, kind, origin, None) {
            Some(m) => self.send(m).await,
            None => true,
        }
    }

    /// Whether the texts of the turn `ev` (its `turn.started`) starts are read.
    fn start_readable(&self, ev: &Event) -> bool {
        let withdrawn = ev
            .turn
            .is_none_or(|t| turn_withdrawn(&self.hub, &ev.thread, t));
        !withdrawn && start_readable(&self.hub, ev, self.wants.mine_only)
    }
}

/// The thread a control event makes the orchestrator, if it makes one: an orchestrator's
/// `thread.created` (`ext.twr.role`), as the hub's own fold takes it (`hub::orch`).
fn orchestrator_created(ev: &Event) -> Option<String> {
    let EventBody::ThreadCreated(p) = &ev.body else {
        return None;
    };
    let role = p
        .ext
        .as_ref()
        .and_then(|m| m.get("twr"))
        .and_then(|t| t.get("role"))
        .and_then(Value::as_str);
    (role == Some("orchestrator")).then(|| ev.thread.clone())
}

/// The phase evidence on a text, including phases this version does not classify.
fn codex_phase(t: &AgentText) -> Option<&Value> {
    t.ext
        .as_ref()?
        .get("codex")?
        .get("phase")
        .filter(|p| !p.is_null())
}

/// What Codex says a text is (`ext.codex.phase`), if known.
fn phase_kind(t: &AgentText) -> Option<MsgKind> {
    match codex_phase(t)?.as_str()? {
        "final_answer" => Some(MsgKind::Reply),
        "commentary" => Some(MsgKind::Commentary),
        _ => None,
    }
}

/// Whether the texts of the turn `start` (a `turn.started`) starts are read: a conversation
/// turn ([`speakable_turn`]), the user's when `mine_only`. Read from the blob store first
/// where it was capped; a part of `ext` that could not be is a marker for all it says
/// ([`speakable_turn`] fails closed), a long prompt is not (`ext` itself never moves).
fn start_readable(hub: &Hub, start: &Event, mine_only: bool) -> bool {
    let (start, _) = hydrated(hub, start);
    match &start.body {
        EventBody::TurnStarted(t) => speakable_turn(t) && (!mine_only || turn_is_users(t)),
        _ => false,
    }
}

/// Whether the texts of turn `turn` of `thread` are read: its `turn.started` (from `twr.db`,
/// then the archive), hydrated, says a conversation turn, and the user did not take it back.
/// One that cannot be read is not.
fn turn_readable(hub: &Hub, thread: &str, turn: u64, mine_only: bool) -> bool {
    let start = {
        let hot = store::turn_start(&hub.inner.reader(), thread, turn);
        match hot {
            Ok(Some(e)) => Ok(Some(e)),
            Ok(None) => match hub.inner.archive_reader().as_ref() {
                Some(a) => store::turn_start(a, thread, turn),
                None => Ok(None),
            },
            Err(e) => Err(e),
        }
    };
    let start = match start {
        Ok(Some(e)) => e,
        Ok(None) => return false,
        Err(e) => {
            tracing::warn!(%thread, turn, error = %format!("{e:#}"), "cannot read a turn's start; its texts are not read aloud");
            return false;
        }
    };
    start_readable(hub, &start, mine_only) && !turn_withdrawn(hub, thread, turn)
}

/// Whether the user took turn `turn` of `thread` back (`turn.withdrawn`); also when that
/// cannot be read.
fn turn_withdrawn(hub: &Hub, thread: &str, turn: u64) -> bool {
    store::last_of_kind(&hub.inner.reader(), thread, Some(turn), "turn.withdrawn")
        .map_or(true, |e| e.is_some())
}

/// `ev` with its capped fields restored (blobs from `twr.db`, then the archive), and whether
/// every one came back. One that cannot be read stays as it is.
fn hydrated(hub: &Hub, ev: &Event) -> (Event, bool) {
    if !ev.body.maybe_capped() {
        return (ev.clone(), true);
    }
    let full = (|| -> anyhow::Result<Option<(Event, bool)>> {
        let mut data = ev.body.data()?;
        if !has_capped(&data) {
            return Ok(None);
        }
        hydrate_with(&mut data, &mut |r: &str| hub.blob(r), true)?;
        let whole = !has_capped(&data);
        let body = EventBody::from_kind_data(ev.kind(), data)?;
        Ok(Some((Event { body, ..ev.clone() }, whole)))
    })();
    match full {
        Ok(Some(full)) => full,
        Ok(None) => (ev.clone(), true),
        Err(e) => {
            tracing::debug!(event = %ev.id, error = %format!("{e:#}"), "cannot hydrate a text to read aloud");
            (ev.clone(), false)
        }
    }
}

/// Ordinary previews already show whether the text has anything to read. A
/// blank capped preview needs its blob before it can be discarded.
fn readable_final(hub: &Hub, ev: &Event) -> bool {
    let EventBody::AgentText(t) = &ev.body else {
        return false;
    };
    !t.text.trim().is_empty()
        || (t
            .extra
            .get(twr_core::blob::CAPPED_KEY)
            .and_then(Value::as_array)
            .is_some_and(|fields| fields.iter().any(|f| f.as_str() == Some("text")))
            && matches!(hydrated(hub, ev).0.body, EventBody::AgentText(full)
                if !full.text.trim().is_empty()))
}

/// The `msg` of final text `ev`: its whole text (hydrated) up to [`TEXT_MAX`].
fn message(
    hub: &Hub,
    ev: &Event,
    kind: MsgKind,
    origin: Origin,
    batch: Option<u64>,
) -> Option<SpeechItem> {
    let (full, whole) = hydrated(hub, ev);
    let EventBody::AgentText(t) = &full.body else {
        return None;
    };
    if t.text.trim().is_empty() {
        return None;
    }
    let (text, cut) = cap_text(&t.text, TEXT_MAX);
    Some(SpeechItem::Msg {
        thread: ev.thread.clone(),
        seq: ev.seq,
        turn: ev.turn,
        ts: ev.ts.to_rfc3339_opts(SecondsFormat::Millis, true),
        kind,
        text,
        truncated: cut || !whole || codex_truncated(t),
        origin,
        batch,
    })
}

/// Further items can still be read in full when their finals arrive.
const FOLLOW_ITEMS_MAX: usize = 32;
/// A completed whole-turn follow can still receive finals tagged with its turn.
const FOLLOW_FINAL_GRACE: Duration = Duration::from_secs(1);
/// Bound the ID-only state separately from buffered text.
const FOLLOW_FINISHED_MAX: usize = 512;
const FOLLOW_ITEM_ID_MAX: usize = 256;

fn follow_item_id_fits(item: &str) -> bool {
    item.chars().nth(FOLLOW_ITEM_ID_MAX).is_none()
}

/// An answer message a [`Follower`] reads as it streams.
struct Answer {
    /// Which of the follow's messages it is, once a part of it was sent.
    n: Option<u32>,
    /// Its first delta's seq.
    seq: u64,
    text: Streamed,
    /// Bytes of it sent.
    sent: usize,
    /// No more deltas are read. A silent capped item still waits for its final.
    done: bool,
}

impl Answer {
    /// The text that fits in this answer's remaining budget, and whether it was cut.
    fn cap(&mut self, text: String) -> (String, bool) {
        let (text, cut) = cap_text(&text, TEXT_MAX.saturating_sub(self.sent));
        self.sent += text.len();
        (text, cut)
    }
}

/// What a [`Follower`] does after an event.
enum Next {
    Go,
    /// The turn is over: send what it holds and end.
    Finish,
    /// End now (the turn is not read, or no speaker is left).
    Quit,
}

/// A follow (`speech.request` with `follow`): reads the answer of turn `turn` of `thread`
/// to `targets` as it is written (`docs/read-aloud.md`, "As it is written"). Items that
/// began by the optional cutoff are read whole when their final arrives past it:
///
/// - **Answer only.** A delta Codex marks `final_answer` (`ext.codex.phase`, from its item's
///   start) is read as it comes, cut where it reads by itself ([`Streamed`]); commentary, and
///   a delta of no phase, never. Its final text sends what was not read yet (none of it again),
///   and ends the message; a final text that does not go on from what was read sends nothing
///   more of it (`truncated`). A final answer that streamed nothing (no phase on its deltas)
///   is sent whole as it is stored.
/// - **Other runtimes** say what a text is only with the turn's end: the turn's last final
///   text is its reply, sent whole at the end; texts before it are commentary. Only of a turn
///   that completed (`turn.ended` with `completed`): one interrupted, failed or cut off (its
///   thread stopped, a later turn begun without its end) may have stopped at a text written
///   before a tool, no answer. Nor when a tool call or result came after it: it was written
///   before that tool. And never once any text of the turn said what it is (a phase): its
///   answer is the phased one.
/// - **What is not read:** a turn that is not a conversation turn ([`speakable_turn`]), or the
///   user took back (`turn.withdrawn`: what was not said yet of it is dropped).
/// - **Until:** the turn's end (or its thread's crash, stop, or a later turn's start), at most
///   [`FOLLOW_MAX_SECS`]; [`FOLLOW_START_SECS`] for a turn that had not started. A completed
///   whole-turn follow waits up to [`FOLLOW_FINAL_GRACE`] for late finals before `follow_end`.
///   A speaker sent a request or a `stop` since gets nothing more of it ([`Outbox::follows`]).
///   With none left, it ends at once ([`Speakers::moved`]).
struct Follower {
    hub: Hub,
    thread: String,
    turn: u64,
    /// When it ends at the latest ([`FOLLOW_MAX_SECS`] from the request).
    deadline: tokio::time::Instant,
    /// When it ends if its turn has not started by then ([`FOLLOW_START_SECS`]).
    start_by: tokio::time::Instant,
    /// The speakers, each with the value of [`Outbox::follows`] it began under.
    targets: Vec<(Arc<Outbox>, u64)>,
    /// [`Speakers::moved`].
    moved: Arc<tokio::sync::Notify>,
    /// Its batch (its `follow` item was sent with the request).
    batch: u64,
    /// The next message's `n`.
    next_n: u32,
    /// Stream only items that began after this sequence and read only finals past it.
    cutoff: Option<u64>,
    /// Cutoff verdicts for tagged items and the current itemless answer, if any.
    cutoff_items: HashMap<Option<String>, bool>,
    /// An itemless answer ended by a final that supplied its first item ID.
    itemless_end: Option<u64>,
    /// Each answer still buffering text.
    answers: HashMap<Option<String>, Answer>,
    /// Silent capped drafts closed by a blank final. Only their exact ID can recover them.
    silent_finals: HashMap<String, Answer>,
    /// Items already ended in speech but still awaiting a phased final in the log.
    pending_finals: HashSet<String>,
    /// Tagged items left for their finals after they could not start buffering.
    /// At capacity, all new streams are left for their finals for the rest of the turn.
    deferred: HashSet<String>,
    /// Cache of phased finals already processed. The event log covers overflow.
    finished: HashSet<String>,
    /// The turn's last final text of no phase: its reply, at the turn's end.
    held: Option<Arc<Event>>,
    /// A text of the turn said what it is (`ext.codex.phase`): no unphased text is its reply.
    phased: bool,
    /// The turn ended completed (`turn.ended` with `completed`, not interrupted).
    completed: bool,
    /// Its `turn.started` was seen (or stored before the request).
    started: bool,
    /// Where its subscription started: after this seq (subscribed again from here, until an
    /// event came).
    after: u64,
}

/// Counts a [`Follower`] while it runs.
struct Running(Arc<std::sync::atomic::AtomicUsize>);

impl Running {
    fn new(count: Arc<std::sync::atomic::AtomicUsize>) -> Running {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Running(count)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Follower {
    async fn run(mut self, sub: ThreadSubscription, _running: Running) {
        // Over for its speakers still there: they hear so. (None left, or the hub stopping:
        // nothing to tell.)
        if self.read(sub).await {
            let end = [SpeechItem::FollowEnd { batch: self.batch }];
            self.send(&end).await;
        }
    }

    /// Reads the turn until it is over; `false` when no speaker is left or the hub stops.
    async fn read(&mut self, mut sub: ThreadSubscription) -> bool {
        // Not 0: subscribed again before any event came, it would read the thread from its
        // start, and a stop of before the turn would end it.
        let mut last = self.after;
        let mut retry = RETRY_FIRST;
        // After a subscription error, when to subscribe again: the failed one is never read
        // again, whatever wakes this meanwhile.
        let mut resubscribe: Option<tokio::time::Instant> = None;
        loop {
            // Made before the check, so a stop that comes after it still wakes this.
            let notify = Arc::clone(&self.moved);
            let moved = notify.notified();
            tokio::pin!(moved);
            self.targets.retain(|(out, gen)| out.follows_at(*gen));
            if self.targets.is_empty() {
                return false;
            }
            let until = if self.started {
                self.deadline
            } else {
                self.start_by.min(self.deadline)
            };
            if self.completed && tokio::time::Instant::now() >= until {
                break;
            }
            if let Some(at) = resubscribe {
                // Its wait as any other: a request or a stop ends it now (checked above once
                // woken), its deadline as it would have ended.
                tokio::select! {
                    () = tokio::time::sleep_until(at) => {}
                    () = &mut moved => continue,
                    () = tokio::time::sleep_until(until) => {
                        if self.completed {
                            break;
                        }
                        tracing::debug!(thread = %self.thread, turn = self.turn, "a follow timed out");
                        return !self.started || self.end_answers(false).await;
                    }
                }
                match self.hub.subscribe_thread(&self.thread, 0) {
                    Ok(mut s) => {
                        s.start_after(last);
                        sub = s;
                        resubscribe = None;
                        continue;
                    }
                    // What it has is said, and its end.
                    Err(_) => break,
                }
            }
            let next = tokio::select! {
                n = tokio::time::timeout_at(until, sub.next()) => n,
                () = &mut moved => continue,
            };
            let ev = match next {
                Ok(Ok(Some(ev))) => ev,
                // The hub stops: its speakers' connections end with it.
                Ok(Ok(None)) => return false,
                Ok(Err(e)) => {
                    tracing::debug!(thread = %self.thread, error = %format!("{e:#}"), "a follow lost its thread; subscribing again");
                    resubscribe = Some(tokio::time::Instant::now() + retry);
                    retry = (retry * 2).min(RETRY_MAX);
                    continue;
                }
                Err(_) if self.completed => break,
                Err(_) => {
                    tracing::debug!(thread = %self.thread, turn = self.turn, "a follow timed out");
                    return !self.started || self.end_answers(false).await;
                }
            };
            last = last.max(ev.seq);
            match self.on_event(&ev).await {
                Next::Go => {}
                Next::Finish => break,
                Next::Quit => return !self.targets.is_empty(),
            }
        }
        self.finish().await
    }

    async fn on_event(&mut self, ev: &Arc<Event>) -> Next {
        if ev.turn != Some(self.turn) {
            // A later turn begun, or the thread stopped, without this one's end: not
            // completed (`completed` stays false).
            if !self.completed && self.started && ev.turn.is_some_and(|t| t > self.turn) {
                return Next::Finish;
            }
            return match ev.body {
                EventBody::ThreadCrashed(_)
                | EventBody::ThreadStopped(_)
                | EventBody::ThreadDeleted(_)
                    if self.started =>
                {
                    Next::Finish
                }
                _ => Next::Go,
            };
        }
        if self.completed
            && !matches!(&ev.body, EventBody::AgentText(t) if t.is_final)
            && !matches!(ev.body, EventBody::TurnWithdrawn(_))
        {
            return Next::Go;
        }
        if let EventBody::AgentText(t) = &ev.body {
            self.phased |= codex_phase(t).is_some();
        }
        match &ev.body {
            EventBody::TurnStarted(_) => {
                self.started = true;
                let readable = !turn_withdrawn(&self.hub, &self.thread, self.turn)
                    && start_readable(&self.hub, ev, false);
                if !readable {
                    return Next::Quit;
                }
                Next::Go
            }
            EventBody::TurnWithdrawn(_) => {
                self.end_answers(true).await;
                Next::Quit
            }
            EventBody::TurnEnded(e) => {
                self.completed = e.result == TurnResult::Completed;
                if self.completed && self.cutoff.is_none() {
                    self.deadline = self
                        .deadline
                        .min(tokio::time::Instant::now() + FOLLOW_FINAL_GRACE);
                    Next::Go
                } else {
                    Next::Finish
                }
            }
            // Interrupted (a message sent now): its end comes, not completed.
            EventBody::TurnInterrupted(_) => Next::Finish,
            EventBody::AgentText(t)
                if t.delta && !t.is_final && phase_kind(t) == Some(MsgKind::Reply) =>
            {
                self.on_delta(ev, t).await
            }
            EventBody::AgentText(t) if t.is_final => match phase_kind(t) {
                Some(MsgKind::Reply) => {
                    let next = self.on_answer(ev, t, true).await;
                    if codex_item(t).is_none() {
                        self.cutoff_items.remove(&None);
                    }
                    next
                }
                Some(_) => Next::Go,
                None if codex_phase(t).is_none()
                    && codex_item(t).is_some_and(|id| {
                        follow_item_id_fits(id)
                            && (self.answers.contains_key(&Some(id.to_owned()))
                                || self.silent_finals.contains_key(id))
                    }) =>
                {
                    self.on_answer(ev, t, false).await
                }
                None => {
                    if !self.completed && !self.phased && readable_final(&self.hub, ev) {
                        self.held = Some(Arc::clone(ev));
                    }
                    Next::Go
                }
            },
            // A tool after the text held: it was written before the tool ("I'll run the
            // tests"), no reply. Only a text after the turn's last tool is.
            EventBody::AgentToolCall(_) | EventBody::AgentToolResult(_) => {
                self.held = None;
                Next::Go
            }
            _ => Next::Go,
        }
    }

    fn before_cutoff(&mut self, ev: &Event, text: &AgentText, key: &Option<String>) -> bool {
        let Some(cutoff) = self.cutoff else {
            return false;
        };
        if self.answers.contains_key(key) {
            return false;
        }
        if let Some(&before) = self.cutoff_items.get(key) {
            return before;
        }
        let before = self
            .hub
            .answer_started_by(ev, text, self.turn, cutoff, self.itemless_end)
            .unwrap_or_else(|e| {
                tracing::warn!(thread = %self.thread, seq = ev.seq, error = %e, "cannot check when an answer began; waiting for its final");
                true
            });
        // Always track the itemless answer, whose key is reused at each boundary.
        if key.is_none() || self.cutoff_items.len() < FOLLOW_FINISHED_MAX {
            self.cutoff_items.insert(key.clone(), before);
        }
        before
    }

    /// Find a stream, allowing undifferentiated fragments to continue an unambiguous stream.
    fn answer_key(&mut self, item: Option<&str>, match_unlabelled: bool) -> Option<Option<String>> {
        let key = item.map(str::to_owned);
        if self.answers.contains_key(&key) || !match_unlabelled {
            return Some(key);
        }
        if key.is_none() {
            let mut open = self.answers.keys();
            if let Some(only) = open.next() {
                return open.next().is_none().then(|| only.clone());
            }
        } else if let Some(answer) = self.answers.remove(&None) {
            self.answers.insert(key.clone(), answer);
        }
        Some(key)
    }

    fn finished_before(&self, item: &str, seq: u64) -> bool {
        if self.finished.contains(item) {
            return true;
        }
        if self.finished.len() < FOLLOW_FINISHED_MAX && follow_item_id_fits(item) {
            return false;
        }
        // The completed-ID cache is bounded. Check older events for a duplicate once
        // the cache fills, without losing newly arrived finals.
        let prior = self
            .hub
            .earlier_answer_final(&self.thread, self.turn, self.after, seq, item);
        prior.unwrap_or_else(|e| {
            tracing::warn!(thread = %self.thread, seq, error = %e, "cannot check for an earlier answer final");
            false
        })
    }

    /// A delta of the final answer.
    async fn on_delta(&mut self, ev: &Event, t: &AgentText) -> Next {
        if self.cutoff.is_some_and(|cutoff| ev.seq <= cutoff) {
            return Next::Go;
        }
        let item = codex_item(t);
        if item.is_some_and(|id| {
            !follow_item_id_fits(id)
                || self.pending_finals.contains(id)
                || self.silent_finals.contains_key(id)
                || self.deferred.contains(id)
                || self.finished_before(id, ev.seq)
        }) {
            return Next::Go;
        }
        let key = item.map(str::to_owned);
        if !self.answers.contains_key(&key) {
            if self.deferred.len() >= FOLLOW_FINISHED_MAX {
                return Next::Go;
            }
            if let Some(id) = item.filter(|_| {
                self.cutoff.is_some()
                    && self.cutoff_items.len() >= FOLLOW_FINISHED_MAX
                    && !self.cutoff_items.contains_key(&key)
            }) {
                // A new item without room for its verdict can still be read whole.
                self.deferred.insert(id.to_owned());
                return Next::Go;
            }
        }
        if self.before_cutoff(ev, t, &key) {
            return Next::Go;
        }
        let Some(key) = self.answer_key(item, true) else {
            return Next::Go;
        };
        // If buffering is full, wait for the new item's final and read that whole.
        // Reserve space for every open item's ID in case it ends before its phased final.
        if !self.answers.contains_key(&key)
            && (self.answers.len() >= FOLLOW_ITEMS_MAX
                || self.pending_finals.len() + self.answers.len() + self.silent_finals.len()
                    >= FOLLOW_FINISHED_MAX)
        {
            if let Some(id) = item {
                self.deferred.insert(id.to_owned());
            }
            return Next::Go;
        }
        let cur = self.answers.entry(key.clone()).or_insert_with(|| Answer {
            n: None,
            seq: ev.seq,
            text: Streamed::new(),
            sent: 0,
            done: false,
        });
        if cur.done {
            return Next::Go;
        }
        let piece = cur.text.push(&t.text);
        let last = cur.text.exhausted();
        if last && piece.is_none() && cur.n.is_none() {
            // Keep a marker for the final, which may have lost its phase in the adapter.
            cur.text = Streamed::new();
            cur.done = true;
            return Next::Go;
        }
        let Some(piece) = piece.or_else(|| last.then(String::new)) else {
            return Next::Go;
        };
        let n = *cur.n.get_or_insert_with(|| {
            let n = self.next_n;
            self.next_n += 1;
            n
        });
        let (text, cut) = cur.cap(piece);
        let cut = cut || last;
        cur.done = cut;
        let seq = cur.seq;
        if let Some(item) = key.filter(|_| cut) {
            self.answers.remove(&Some(item.clone()));
            self.pending_finals.insert(item);
        }
        if self.send_part(n, seq, text, cut, cut, false).await {
            Next::Go
        } else {
            Next::Quit
        }
    }

    /// A final text of the final answer: what was not read of its item, and its end.
    async fn on_answer(&mut self, ev: &Event, t: &AgentText, phased: bool) -> Next {
        let item = codex_item(t);
        let oversized = item.is_some_and(|id| !follow_item_id_fits(id));
        let pending = item.is_some_and(|id| self.pending_finals.contains(id));
        if !pending && item.is_some_and(|id| self.finished_before(id, ev.seq)) {
            return Next::Go;
        }
        let (full, whole) = hydrated(&self.hub, ev);
        let text = match &full.body {
            EventBody::AgentText(f) => f,
            _ => t,
        };
        let blank = text.text.trim().is_empty();
        if let Some(id) = item.filter(|_| pending) {
            if phased && !blank {
                self.pending_finals.remove(id);
                self.mark_finished(id.to_owned());
            }
            return Next::Go;
        }
        if phased && !blank && !oversized {
            if let Some(id) = item {
                self.close_deferred_itemless(ev, t, id);
            }
        }
        if self.cutoff.is_some_and(|cutoff| ev.seq <= cutoff) {
            // Remember readable finals from the live portion so later copies stay silent.
            if let Some(id) = item.filter(|_| phased && !blank && !oversized) {
                self.mark_finished(id.to_owned());
            }
            return Next::Go;
        }
        let cut = !whole || codex_truncated(text);
        let answer = if oversized {
            None
        } else {
            let match_unlabelled = phased
                && !blank
                && item.is_none_or(|id| {
                    self.deferred.len() < FOLLOW_FINISHED_MAX
                        && !self.deferred.contains(id)
                        && !self.silent_finals.contains_key(id)
                });
            let key = item.map(str::to_owned);
            // An item waiting to be read whole must leave other drafts alone.
            let can_relabel = if item.is_some() {
                self.answers.contains_key(&None)
            } else {
                !self.answers.is_empty()
            };
            let match_unlabelled =
                match_unlabelled && !(can_relabel && self.before_cutoff(ev, t, &key));
            self.answer_key(item, match_unlabelled).and_then(|key| {
                // With several drafts and no matching ID, read a nonblank final
                // whole. Each draft can still be completed by its own final.
                let answer = match (self.answers.remove(&key), key.as_deref()) {
                    (Some(cur), Some(id)) if blank && cur.done && cur.n.is_none() => {
                        self.silent_finals.insert(id.to_owned(), cur);
                        None
                    }
                    (None, Some(id)) if !blank => self.silent_finals.remove(id),
                    (answer, _) => answer,
                };
                let readable = !blank
                    || answer
                        .as_ref()
                        .is_some_and(|cur| cur.n.is_some() || !cur.text.text().trim().is_empty());
                if let Some(id) = key.filter(|_| readable) {
                    if phased && (!blank || self.finished.len() < FOLLOW_FINISHED_MAX) {
                        self.mark_finished(id);
                    } else {
                        // A blank or phaseless final can close a draft. Keep its ID
                        // until a readable phased final is available in the event log.
                        self.pending_finals.insert(id);
                    }
                }
                answer
            })
        };
        let (n, text, cut) = match answer {
            Some(mut cur) if !cur.done || cur.n.is_none() => {
                // Codex can lose its copy of the prefix and still send a blank final
                // for this item. Finish with the prefix this follower actually saw.
                let buffered;
                let full = if blank {
                    buffered = cur.text.text().to_owned();
                    &buffered
                } else {
                    &text.text
                };
                let n = cur.n;
                match cur.text.finish(full) {
                    Some(rest) if blank && n.is_none() && rest.trim().is_empty() => {
                        return Next::Go
                    }
                    Some(rest) => {
                        let (text, capped) = cur.cap(rest);
                        (n, text, (if blank { !whole } else { cut }) || capped)
                    }
                    // It changed from what was read: nothing more of it.
                    None => (n, String::new(), true),
                }
            }
            None if !blank => {
                let (text, capped) = cap_text(&text.text, TEXT_MAX);
                (None, text, cut || capped)
            }
            _ => return Next::Go,
        };
        let n = n.unwrap_or_else(|| {
            let n = self.next_n;
            self.next_n += 1;
            n
        });
        if self.send_part(n, ev.seq, text, true, cut, false).await {
            Next::Go
        } else {
            Next::Quit
        }
    }

    /// A final can supply the first ID for an itemless answer we left for its final.
    fn close_deferred_itemless(&mut self, ev: &Event, text: &AgentText, id: &str) {
        let Some(cutoff) = self.cutoff else {
            return;
        };
        if self.cutoff_items.get(&None) == Some(&false)
            || self.answers.contains_key(&Some(id.to_owned()))
            || self.silent_finals.contains_key(id)
            || self.deferred.contains(id)
        {
            return;
        }
        let before = ev.seq.saturating_sub(1);
        let deferred = self.cutoff_items.get(&None).copied().unwrap_or_else(|| {
            self.hub
                .itemless_started_by(ev, text, self.turn, cutoff.min(before), self.itemless_end)
                .unwrap_or(true)
        });
        if deferred {
            if self
                .hub
                .answer_started_by(ev, text, self.turn, before, None)
                .is_ok_and(|started| !started)
            {
                self.itemless_end = Some(ev.seq);
                self.cutoff_items.remove(&None);
            }
        } else if ev.seq > cutoff {
            self.cutoff_items.insert(None, false);
        }
    }

    fn mark_finished(&mut self, id: String) {
        self.cutoff_items.remove(&Some(id.clone()));
        if self.finished.len() < FOLLOW_FINISHED_MAX {
            self.finished.insert(id);
        }
    }

    /// Ends open items in their playback order. A withdrawn turn discards their
    /// remaining audio; otherwise report a cut when a delta was left unread.
    async fn end_answers(&mut self, drop: bool) -> bool {
        let mut open: Vec<_> = self
            .answers
            .drain()
            .map(|(_, cur)| cur)
            .filter(|cur| !cur.done && cur.n.is_some())
            .collect();
        open.sort_unstable_by_key(|cur| cur.n);
        for cur in open {
            let unsaid = !drop
                && cur.text.text()[cur.text.said().len()..]
                    .chars()
                    .any(char::is_alphanumeric);
            if !self
                .send_part(cur.n.unwrap(), cur.seq, String::new(), true, unsaid, drop)
                .await
            {
                return false;
            }
        }
        !self.targets.is_empty()
    }

    /// The turn is over: the answer streaming ends, and a reply held is sent whole, if it is
    /// one (see [`Follower`]: a completed turn none of whose texts had a phase). `false` once
    /// no speaker is left.
    async fn finish(&mut self) -> bool {
        if !self.end_answers(false).await {
            return false;
        }
        let reply = self.held.take().filter(|ev| {
            self.completed && !self.phased && self.cutoff.is_none_or(|cutoff| ev.seq > cutoff)
        });
        if let Some(h) = reply {
            let (full, whole) = hydrated(&self.hub, &h);
            if let EventBody::AgentText(t) = &full.body {
                if t.text.trim().is_empty() {
                    return !self.targets.is_empty();
                }
                let (text, cut) = cap_text(&t.text, TEXT_MAX);
                let n = self.next_n;
                self.next_n += 1;
                return self
                    .send_part(
                        n,
                        h.seq,
                        text,
                        true,
                        cut || !whole || codex_truncated(t),
                        false,
                    )
                    .await;
            }
        }
        !self.targets.is_empty()
    }

    /// Sends a part to every speaker still following; `false` once none is.
    async fn send_part(
        &mut self,
        n: u32,
        seq: u64,
        text: String,
        end: bool,
        truncated: bool,
        drop: bool,
    ) -> bool {
        let part = [SpeechItem::Part {
            batch: self.batch,
            n,
            seq,
            text,
            end,
            truncated,
            drop,
        }];
        self.send(&part).await
    }

    /// Sends `items` to every speaker still following; `false` once none is. A speaker with
    /// no room for them in time gets nothing more of the follow but its end, once it has room
    /// ([`Outbox::end_follow_later`]): no way a follow ends for a speaker leaves it waiting.
    async fn send(&mut self, items: &[SpeechItem]) -> bool {
        let mut kept = Vec::with_capacity(self.targets.len());
        for (out, gen) in std::mem::take(&mut self.targets) {
            match out.send_following(items, gen).await {
                Delivery::Sent => {
                    if let [SpeechItem::FollowEnd { batch }] = items {
                        out.follow_over(*batch);
                    }
                    kept.push((out, gen))
                }
                Delivery::Full => {
                    tracing::debug!(thread = %self.thread, batch = self.batch, "a speaker had no room for a follow; it gets its end");
                    out.end_follow_later(self.batch, gen);
                }
                Delivery::Replaced | Delivery::Gone => {}
            }
        }
        self.targets = kept;
        !self.targets.is_empty()
    }
}

/// The last `room` of `finals` (a batch's messages, in order): what one batch sends a speaker
/// fits in its queue with the `replace` before it.
fn fit_batch(finals: &[Event], room: usize) -> &[Event] {
    &finals[finals.len().saturating_sub(room)..]
}

/// The runtime item a text is of, as Codex names it (`ext.codex.item`).
fn codex_item(t: &AgentText) -> Option<&str> {
    t.ext
        .as_ref()?
        .get("codex")?
        .get("item")?
        .as_str()
        .filter(|id| !id.is_empty())
}

/// Whether Codex reconstructed only a prefix of the final from its streamed deltas.
fn codex_truncated(t: &AgentText) -> bool {
    t.ext
        .as_ref()
        .and_then(|ext| ext.get("codex")?.get("truncated")?.as_bool())
        == Some(true)
}

/// Refuses the orchestrator.
/// A request or control named an attachment ([`SpeechAttachAck::attachment`]) that is gone:
/// that speaker detached, or another (of the same device, perhaps) attached in its place.
fn speaker_gone() -> RpcError {
    rpc(
        codes::NOT_FOUND,
        "the speaker is gone (that attachment detached or was replaced): nothing was read",
    )
}

/// [`speaker_gone`] when `attachment` named the speaker of `targets`, it got nothing (`sent`
/// to none) and it is gone: it went away while it was sent to (nothing reached any speaker).
fn still_there(
    attachment: Option<&str>,
    targets: &[Arc<Outbox>],
    sent: u32,
) -> Result<(), RpcError> {
    if attachment.is_some() && sent == 0 && targets.iter().all(|o| o.gone()) {
        return Err(speaker_gone());
    }
    Ok(())
}

fn users_only(caller: &Caller) -> Result<(), RpcError> {
    if caller.is_orchestrator() {
        return Err(rpc(codes::UNAUTHORIZED, "reading aloud is the user's"));
    }
    Ok(())
}

impl Hub {
    fn speakers(&self) -> std::sync::MutexGuard<'_, Speakers> {
        self.inner
            .speech
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `speech.attach` (users only): attaches a speaker and starts its feed (see the module
    /// docs). `conflict` while a speaker of the same device is attached.
    pub fn speech_attach(
        &self,
        p: SpeechAttachParams,
        caller: &Caller,
    ) -> Result<SpeechAttachment, RpcError> {
        users_only(caller)?;
        if let Some(e) = p.error() {
            return Err(rpc(codes::BAD_REQUEST, e));
        }
        let conflict = || {
            rpc(
                codes::CONFLICT,
                format!("a speaker of device {} is attached", p.device),
            )
        };
        if self
            .speakers()
            .by_key
            .values()
            .any(|s| s.device == p.device)
        {
            return Err(conflict());
        }
        // This registration's id: 128 random bits, never another's.
        let attachment = twr_core::runner::new_nonce()
            .map(|n| n[..32].to_string())
            .map_err(|e| rpc(codes::INTERNAL, format!("{e:#}")))?;
        let catchup = chrono::Duration::seconds(p.catchup_secs.min(i64::MAX as u64) as i64);
        // The control stream first, then the orchestrator: a switch after the read comes as a
        // control item.
        let since = self.inner.core().gseq;
        let control = self.subscribe_control(since);
        // The orchestrator and the control position it is as of, read together: control items
        // up to that position are already in it.
        let (following, seen) = {
            let core = self.inner.core();
            (core.orch.thread.clone(), core.gseq)
        };
        // A request-only speaker follows nothing: what it is sent names it.
        let follow = following.as_deref().filter(|_| !p.request_only).and_then(|t| {
            Follow::open(self, t, p.watermarks.get(t).copied(), Some(catchup))
                .inspect_err(|e| {
                    tracing::debug!(thread = %t, error = %e.message, "a speaker's feed cannot follow the orchestrator");
                })
                .ok()
        });
        let ack = SpeechAttachAck {
            orchestrator: follow.as_ref().map(|f| f.thread.clone()),
            head: follow.as_ref().map_or(0, |f| f.sub.head()),
            attachment: Some(attachment.clone()),
        };
        let wants = Wants {
            feed: !p.request_only,
            replies: p.read.contains(&ReadKind::Replies),
            commentary: p.read.contains(&ReadKind::Commentary),
            // A request-only speaker announces nothing (it reads nothing of its own).
            attention: p.read.contains(&ReadKind::Attention) && !p.request_only,
            mine_only: p.turn_from == TurnsRead::Mine,
            watermarks: p.watermarks,
        };
        let (tx, rx) = mpsc::channel(QUEUE);
        let out = Arc::new(Outbox {
            turn: tokio::sync::Mutex::new(()),
            tx: tx.downgrade(),
            follows: std::sync::Mutex::default(),
            moved: Arc::clone(&self.speakers().moved),
        });
        let key = {
            let mut speakers = self.speakers();
            if speakers.by_key.values().any(|s| s.device == p.device) {
                return Err(conflict());
            }
            let key = speakers.next_key;
            speakers.next_key += 1;
            let feed = Feed {
                hub: self.clone(),
                wants,
                tx,
                out: Arc::clone(&out),
            };
            let task = tokio::spawn(feed.run(control, following, follow, seen));
            speakers.by_key.insert(
                key,
                Speaker {
                    device: p.device,
                    attachment,
                    name: p.name,
                    engine: p.engine,
                    voice: p.voice,
                    live: p.live && !p.request_only,
                    request_only: p.request_only,
                    attached_at: Utc::now(),
                    state: None,
                    out,
                    feed: task.abort_handle(),
                },
            );
            key
        };
        Ok(SpeechAttachment {
            ack,
            rx,
            detach: Detach {
                hub: self.clone(),
                key,
            },
        })
    }

    /// `speech.state` from the connection of speaker `key`: what it plays, for
    /// `speech.status`.
    pub fn speech_state(&self, key: u64, mut p: SpeechStateParams) -> Result<Value, RpcError> {
        if let Some(v) = &p.voice {
            if let Some(e) = name_error("voice", v, 128) {
                return Err(rpc(codes::BAD_REQUEST, e));
            }
        }
        if let Some(playing) = &p.playing {
            if playing.thread.len() > 64 {
                return Err(rpc(codes::BAD_REQUEST, "playing.thread: no thread id"));
            }
        }
        p.error = p
            .error
            .map(|e| clean(&e).chars().take(STATE_ERROR_MAX).collect());
        let mut speakers = self.speakers();
        let Some(s) = speakers.by_key.get_mut(&key) else {
            return Err(rpc(
                codes::BAD_REQUEST,
                "the speaker of this connection is no longer attached",
            ));
        };
        // Stopped on the speaker itself: nothing more of that follow is sent to it. A signal
        // to this hub, not part of what `speech.status` shows.
        if let Some(batch) = p.stopped_follow.take() {
            s.out.stop_follow(batch);
        }
        s.state = Some(p);
        Ok(json!({ "ok": true }))
    }

    /// How many follows are running (each holds a subscription to its thread until it ends).
    #[doc(hidden)]
    pub fn speech_followers(&self) -> usize {
        self.speakers()
            .followers
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// `speech.status` (users only): the speakers attached, in the order they attached.
    pub fn speech_status(&self, caller: &Caller) -> Result<SpeechStatus, RpcError> {
        users_only(caller)?;
        let speakers = self.speakers();
        Ok(SpeechStatus {
            speakers: speakers
                .by_key
                .values()
                .map(|s| SpeakerStatus {
                    device: s.device.clone(),
                    name: s.name.clone(),
                    engine: s.engine.clone(),
                    since: s.attached_at.to_rfc3339_opts(SecondsFormat::Secs, true),
                    state: s.state.clone().unwrap_or_else(|| SpeechStateParams {
                        live: s.live,
                        voice: s.voice.clone(),
                        ..Default::default()
                    }),
                })
                .collect(),
            workspace: self.workspace().to_string(),
        })
    }

    /// The speakers `speaker` names (by name or device; every one attached without it, but a
    /// request-only one: [`SpeechAttachParams::request_only`]) and `attachment` (only that
    /// registration, [`SpeechAttachAck::attachment`]), and a new batch id. `not_found` when
    /// they name none ([`speaker_gone`] for an attachment).
    fn speech_targets(
        &self,
        speaker: Option<&str>,
        attachment: Option<&str>,
    ) -> Result<(Vec<Arc<Outbox>>, u64), RpcError> {
        let mut speakers = self.speakers();
        let targets: Vec<Arc<Outbox>> = speakers
            .by_key
            .values()
            .filter(|s| speaker.is_none_or(|n| s.name == n || s.device == n))
            .filter(|s| attachment.is_none_or(|a| s.attachment == a))
            // A request-only speaker hears only what names it.
            .filter(|s| !s.request_only || speaker.is_some() || attachment.is_some())
            .map(|s| Arc::clone(&s.out))
            .collect();
        if targets.is_empty() {
            if attachment.is_some() {
                return Err(speaker_gone());
            }
            if let Some(n) = speaker {
                return Err(rpc(
                    codes::NOT_FOUND,
                    format!("no speaker named {n} is attached"),
                ));
            }
        }
        speakers.next_batch += 1;
        Ok((targets, speakers.next_batch))
    }

    /// `speech.request` without `follow` (users only): reads messages to the speakers now.
    pub async fn speech_request(
        &self,
        p: &twr_core::speech::SpeechRequestParams,
        caller: &Caller,
    ) -> Result<SpeechRequestResult, RpcError> {
        self.speech_read(&p.clone().into(), caller).await
    }

    /// `speech.request` (users only): reads messages to the speakers now, or follows a turn's
    /// answer (`follow`; see the module docs).
    pub async fn speech_read(
        &self,
        p: &SpeechReadParams,
        caller: &Caller,
    ) -> Result<SpeechRequestResult, RpcError> {
        users_only(caller)?;
        let thread = match &p.thread {
            Some(q) => self.resolve(q)?,
            None => self
                .orchestrator_thread()
                .ok_or_else(|| rpc(codes::NOT_FOUND, "there is no orchestrator yet"))?,
        };
        if p.follow {
            return self.speech_follow(p, thread).await;
        }
        if p.turn.is_some() {
            return Err(rpc(codes::BAD_REQUEST, "turn goes with follow"));
        }
        if p.after.is_some() {
            return Err(rpc(codes::BAD_REQUEST, "after goes with follow"));
        }
        let finals = match (p.last, p.seq) {
            (Some(n), None) if (1..=REQUEST_MAX).contains(&n) => {
                self.last_messages(&thread, n as usize)?
            }
            (Some(_), None) => {
                return Err(rpc(codes::BAD_REQUEST, format!("last: 1 to {REQUEST_MAX}")))
            }
            (None, Some(seq)) => vec![self.message_at(&thread, seq)?],
            _ => return Err(rpc(codes::BAD_REQUEST, "give exactly one of last and seq")),
        };
        let (targets, batch) =
            self.speech_targets(p.speaker.as_deref(), p.attachment.as_deref())?;
        let (count, speakers) = self.send_batch(&finals, &targets, batch, false).await;
        still_there(p.attachment.as_deref(), &targets, speakers)?;
        Ok(SpeechRequestResult {
            count,
            speakers,
            thread,
            ..Default::default()
        })
    }

    /// Sends `finals` to `targets` as batch `batch` (a `replace` and its messages), ending the
    /// follows that send to them: how many messages, and to how many speakers.
    async fn send_batch(
        &self,
        finals: &[Event],
        targets: &[Arc<Outbox>],
        batch: u64,
        completed_follow: bool,
    ) -> (u32, u32) {
        // Kept within a speaker's queue, its `replace` with them, before any follow is
        // ended for it: a batch that could never be sent would end the follow it replaces
        // here and leave the speaker waiting for that follow's end.
        let finals = fit_batch(finals, QUEUE - 1);
        let mut msgs = Vec::new();
        let mut bytes = 0;
        let mut overflow = false;
        for ev in finals.iter().rev() {
            let kind = match &ev.body {
                EventBody::AgentText(t) => phase_kind(t).unwrap_or(MsgKind::Message),
                _ => MsgKind::Message,
            };
            let Some(msg) = message(self, ev, kind, Origin::Request, Some(batch)) else {
                continue;
            };
            if let (true, SpeechItem::Msg { text, .. }) = (completed_follow, &msg) {
                bytes += text.len();
                if msgs.len() == FOLLOW_BUFFER_MESSAGES || bytes > FOLLOW_BUFFER_BYTES {
                    overflow = true;
                    break;
                }
            }
            msgs.push(msg);
        }
        // Completed follows replay the newest window. Use the batch's existing
        // truncation flag to announce any omitted text after playback.
        if overflow {
            if let Some(SpeechItem::Msg { truncated, .. }) = msgs.first_mut() {
                *truncated = true;
            }
        }
        msgs.reverse();
        let count = msgs.len() as u32;
        let mut items = vec![SpeechItem::Ctl {
            op: CtlOp::Replace,
            value: Some(json!({ "batch": batch, "count": count })),
        }];
        items.extend(msgs);
        let mut speakers = 0;
        for out in targets {
            // A newer request reached this speaker first: this one is not sent to it.
            let Some(gen) = out.supersede(batch) else {
                continue;
            };
            if out.send_replacing(&items, gen, batch, false).await == Delivery::Sent {
                speakers += 1;
            }
        }
        (count, speakers)
    }

    /// `speech.request` with `follow`: the turn's answer as it is written, by a [`Follower`]
    /// (one that ended: its answer as stored, as a batch).
    async fn speech_follow(
        &self,
        p: &SpeechReadParams,
        thread: String,
    ) -> Result<SpeechRequestResult, RpcError> {
        let bad = |m: String| rpc(codes::BAD_REQUEST, m);
        if p.last.is_some() {
            return Err(bad("follow reads one turn: no last".into()));
        }
        let view = self.thread_view(&thread)?;
        let turn = match (p.turn, p.seq) {
            (Some(t), None) => t,
            (None, Some(seq)) => self
                .event_at(&thread, seq)
                .map_err(internal)?
                .ok_or_else(|| rpc(codes::NOT_FOUND, format!("{thread} has no event {seq}")))?
                .turn
                .ok_or_else(|| bad(format!("event {seq} of {thread} is of no turn")))?,
            (None, None) => view.current_turn.unwrap_or(view.turns),
            (Some(_), Some(_)) => return Err(bad("give at most one of turn and seq".into())),
        };
        if turn == 0 {
            return Err(rpc(codes::NOT_FOUND, format!("{thread} has no turn yet")));
        }
        let started = turn <= view.turns;
        if started && !turn_readable(self, &thread, turn, false) {
            return Err(bad(format!(
                "turn {turn} is not read aloud (a handoff, a compaction or a turn taken back)"
            )));
        }
        let running = !started || view.current_turn == Some(turn);
        let (targets, batch) =
            self.speech_targets(p.speaker.as_deref(), p.attachment.as_deref())?;
        if !running {
            let answers = self
                .turn_answers(&thread, turn, p.after)
                .map_err(internal)?;
            let (count, speakers) = self.send_batch(&answers, &targets, batch, true).await;
            still_there(p.attachment.as_deref(), &targets, speakers)?;
            return Ok(SpeechRequestResult {
                count,
                speakers,
                thread,
                turn: Some(turn),
                following: Some(false),
                streaming: Some(false),
            });
        }
        // Subscribed first, then its start looked up: a start after the subscription's head
        // comes through it, one before is read from there.
        let mut sub = self.subscribe_thread(&thread, 0)?;
        let start = self.turn_start(&thread, turn).map_err(internal)?;
        let after = match &start {
            Some(ev) => ev.seq.saturating_sub(1),
            None => sub.head(),
        };
        sub.start_after(after);
        // Each speaker gets the follow now, before anything its feed sends after: a live
        // message of the turn that comes later is the follow's to read, so it is not read a
        // second time ([`SpeechItem::Follow`]).
        let begin = [SpeechItem::Follow {
            thread: thread.clone(),
            turn,
            batch,
        }];
        let mut following = Vec::with_capacity(targets.len());
        for out in &targets {
            // A newer request reached this speaker while this one waited on another: this
            // follow is not its (and never ends that one).
            let Some(gen) = out.supersede(batch) else {
                continue;
            };
            if out.send_replacing(&begin, gen, batch, true).await == Delivery::Sent {
                following.push((Arc::clone(out), gen));
            }
        }
        let speakers = following.len() as u32;
        still_there(p.attachment.as_deref(), &targets, speakers)?;
        let streaming = view.runtime == "codex";
        if !following.is_empty() {
            let now = tokio::time::Instant::now();
            let follower = Follower {
                hub: self.clone(),
                thread: thread.clone(),
                turn,
                deadline: now + Duration::from_secs(FOLLOW_MAX_SECS),
                start_by: now + Duration::from_secs(FOLLOW_START_SECS),
                targets: following,
                moved: Arc::clone(&self.speakers().moved),
                batch,
                next_n: 0,
                cutoff: p.after,
                cutoff_items: HashMap::new(),
                itemless_end: None,
                answers: HashMap::new(),
                silent_finals: HashMap::new(),
                pending_finals: HashSet::new(),
                deferred: HashSet::new(),
                finished: HashSet::new(),
                held: None,
                phased: false,
                completed: false,
                started: start.is_some(),
                after,
            };
            let running = Running::new(Arc::clone(&self.speakers().followers));
            tokio::spawn(follower.run(sub, running));
        }
        Ok(SpeechRequestResult {
            count: 0,
            speakers,
            thread,
            turn: Some(turn),
            following: Some(true),
            streaming: Some(streaming),
        })
    }

    /// Turn `turn` of `thread`'s `turn.started`, from `twr.db`, then the archive.
    fn turn_start(&self, thread: &str, turn: u64) -> anyhow::Result<Option<Event>> {
        match store::turn_start(&self.inner.reader(), thread, turn)? {
            Some(e) => Ok(Some(e)),
            None => match self.inner.archive_reader().as_ref() {
                Some(a) => store::turn_start(a, thread, turn),
                None => Ok(None),
            },
        }
    }

    /// The answer of turn `turn` of `thread`, as stored, oldest first: its final texts Codex
    /// says are the final answer; without a phase, its last final text (its reply), only when
    /// the turn completed ([`Hub::turn_completed`]: one interrupted or cut off may have
    /// stopped at a text written before a tool) and no tool came after it (as followed).
    fn turn_answers(
        &self,
        thread: &str,
        turn: u64,
        cutoff: Option<u64>,
    ) -> anyhow::Result<Vec<Event>> {
        let mut phased = store::turn_has_phase(&self.inner.reader(), thread, turn)?;
        if !phased {
            if let Some(archive) = self.inner.archive_reader().as_ref() {
                phased = store::turn_has_phase(archive, thread, turn)?;
            }
        }
        if !phased && !self.turn_completed(thread, turn)? {
            return Ok(Vec::new());
        }

        let limit = if phased {
            // Look one readable answer beyond the window to detect overflow.
            FOLLOW_BUFFER_MESSAGES + 1
        } else {
            1
        };
        let start = cutoff.unwrap_or(0).saturating_add(1);
        let mut end = i64::MAX as u64;
        let mut answers = Vec::new();
        let mut first_finals = HashMap::new();
        // Use the turn tag, even for finals that arrived after a later turn started.
        // Only readable canonical answers consume slots in the newest-answer window.
        while start <= end && answers.len() < limit {
            let page = |db: &rusqlite::Connection| {
                store::turn_final_page(db, thread, turn, start..=end, phased, PAGE)
            };
            let mut texts = page(&self.inner.reader())?;
            if let Some(archive) = self.inner.archive_reader().as_ref() {
                texts.extend(page(archive)?);
                texts.sort_unstable_by_key(|ev| std::cmp::Reverse(ev.seq));
                texts.dedup_by_key(|ev| ev.seq);
                texts.truncate(PAGE);
            }
            let Some(oldest) = texts.last() else {
                break;
            };
            end = if texts.len() < PAGE {
                0
            } else {
                oldest.seq.saturating_sub(1)
            };
            for ev in texts {
                if !readable_final(self, &ev) {
                    continue;
                }
                if let Some(item) = phased
                    .then(|| match &ev.body {
                        EventBody::AgentText(text) => codex_item(text),
                        _ => None,
                    })
                    .flatten()
                {
                    let first = if let Some(&first) = first_finals.get(item) {
                        first
                    } else {
                        let first = self.first_answer_final(thread, turn, item, 1..=ev.seq)?;
                        if follow_item_id_fits(item) {
                            // Keep admitting items as we scan older pages. Duplicates whose
                            // first final is before the cutoff can fill the whole cache.
                            if first_finals.len() == limit {
                                first_finals.clear();
                            }
                            first_finals.insert(item.to_owned(), first);
                        }
                        first
                    };
                    if first.is_some_and(|seq| seq < ev.seq) {
                        continue;
                    }
                }
                answers.push(ev);
                if answers.len() == limit {
                    break;
                }
            }
        }
        if phased {
            answers.reverse();
        } else if let Some(last) = answers.first() {
            for kind in ["agent.tool_call", "agent.tool_result"] {
                if self
                    .turn_last_of_kind(thread, turn, kind)?
                    .is_some_and(|tool| tool.seq >= last.seq)
                {
                    return Ok(Vec::new());
                }
            }
        }
        Ok(answers)
    }

    /// First readable `final_answer` final for an exact turn and item, including late finals.
    pub(crate) fn thread_first_final(
        &self,
        thread: &str,
        turn: u64,
        item: &str,
    ) -> Result<Option<u64>, RpcError> {
        let bad = |message| rpc(codes::BAD_REQUEST, message);
        if thread.trim().is_empty() {
            return Err(bad("thread must be non-empty"));
        }
        if turn == 0 || turn > i64::MAX as u64 {
            return Err(bad("turn must be a positive sequence number"));
        }
        if item.is_empty() || !follow_item_id_fits(item) {
            return Err(bad("item must be 1 to 256 characters"));
        }
        let thread = self.resolve(thread)?;
        self.first_answer_final(&thread, turn, item, 1..=i64::MAX as u64)
            .map_err(internal)
    }

    /// Read the live store first so an event being copied to the archive can't be missed.
    /// Release each reader before checking capped previews, which may open either store.
    fn first_answer_final(
        &self,
        thread: &str,
        turn: u64,
        item: &str,
        seqs: std::ops::RangeInclusive<u64>,
    ) -> anyhow::Result<Option<u64>> {
        let mut first = None;
        let mut end = *seqs.end();
        for archived in [false, true] {
            let mut start = *seqs.start();
            while start <= end {
                let page = |db: &rusqlite::Connection| {
                    store::item_final_page(db, thread, turn, item, start..=end, true, PAGE)
                };
                let events = if archived {
                    match self.inner.archive_reader().as_ref() {
                        Some(db) => page(db)?,
                        None => break,
                    }
                } else {
                    page(&self.inner.reader())?
                };
                if let Some(ev) = events.iter().find(|ev| readable_final(self, ev)) {
                    first = Some(ev.seq);
                    end = ev.seq.saturating_sub(1);
                    break;
                }
                if events.len() < PAGE {
                    break;
                }
                start = events.last().expect("full page").seq + 1;
            }
        }
        Ok(first)
    }

    fn earlier_answer_final(
        &self,
        thread: &str,
        turn: u64,
        after: u64,
        before: u64,
        item: &str,
    ) -> anyhow::Result<bool> {
        Ok(self
            .first_answer_final(
                thread,
                turn,
                item,
                after.saturating_add(1)..=before.saturating_sub(1),
            )?
            .is_some())
    }

    /// Whether this text's item began at or before the request cutoff.
    fn answer_started_by(
        &self,
        ev: &Event,
        text: &AgentText,
        turn: u64,
        cutoff: u64,
        itemless_end: Option<u64>,
    ) -> anyhow::Result<bool> {
        if ev.seq <= cutoff {
            return Ok(true);
        }
        let Some(id) = codex_item(text) else {
            return self.itemless_started_by(ev, text, turn, cutoff, itemless_end);
        };
        let check =
            |db: &rusqlite::Connection| store::item_started_by(db, &ev.thread, turn, cutoff, id);
        if check(&self.inner.reader())? {
            return Ok(true);
        }
        self.inner
            .archive_reader()
            .as_ref()
            .map_or(Ok(false), check)
    }

    fn itemless_started_by(
        &self,
        ev: &Event,
        text: &AgentText,
        turn: u64,
        cutoff: u64,
        itemless_end: Option<u64>,
    ) -> anyhow::Result<bool> {
        if itemless_end.is_some_and(|seq| seq >= cutoff) {
            return Ok(false);
        }
        let bounds = |db: &rusqlite::Connection| {
            store::itemless_text_bounds(
                db,
                &ev.thread,
                turn,
                ev.seq,
                cutoff,
                codex_phase(text).and_then(Value::as_str),
            )
        };
        let (mut final_seq, mut delta_seq) = bounds(&self.inner.reader())?;
        if let Some(archive) = self.inner.archive_reader().as_ref() {
            let (archived_final, archived_delta) = bounds(archive)?;
            final_seq = final_seq.max(archived_final);
            delta_seq = delta_seq.max(archived_delta);
        }
        Ok(delta_seq > final_seq
            && delta_seq.is_some_and(|seq| itemless_end.is_none_or(|end| seq as u64 > end)))
    }

    /// The latest event of `kind` of turn `turn` of `thread`: `twr.db`'s, else the archive's
    /// (what is archived is older).
    fn turn_last_of_kind(
        &self,
        thread: &str,
        turn: u64,
        kind: &str,
    ) -> anyhow::Result<Option<Event>> {
        match store::last_of_kind(&self.inner.reader(), thread, Some(turn), kind)? {
            Some(e) => Ok(Some(e)),
            None => match self.inner.archive_reader().as_ref() {
                Some(a) => store::last_of_kind(a, thread, Some(turn), kind),
                None => Ok(None),
            },
        }
    }

    /// Whether turn `turn` of `thread` ended completed: its `turn.ended` (`twr.db`, then the
    /// archive) says `completed`, and nothing interrupted it (`turn.interrupted`).
    fn turn_completed(&self, thread: &str, turn: u64) -> anyhow::Result<bool> {
        let of_kind = |kind: &str| self.turn_last_of_kind(thread, turn, kind);
        let completed = matches!(
            of_kind("turn.ended")?.map(|e| e.body),
            Some(EventBody::TurnEnded(TurnEnded {
                result: TurnResult::Completed,
                ..
            }))
        );
        Ok(completed && of_kind("turn.interrupted")?.is_none())
    }

    /// `speech.control` (users only): sends a control to the speakers asked.
    pub async fn speech_control(
        &self,
        p: &SpeechControlParams,
        caller: &Caller,
    ) -> Result<SpeechControlResult, RpcError> {
        users_only(caller)?;
        if let Some(e) = p.error() {
            return Err(rpc(codes::BAD_REQUEST, e));
        }
        let (targets, batch) =
            self.speech_targets(p.speaker.as_deref(), p.attachment.as_deref())?;
        let item = [SpeechItem::Ctl {
            op: p.op,
            value: p.value.clone(),
        }];
        let mut speakers = 0;
        for out in &targets {
            let sent = if p.op == CtlOp::Stop {
                // Stopped: nothing more of a turn being followed is read. A request taken
                // after it that reached the speaker first stands.
                match out.supersede(batch) {
                    Some(gen) => {
                        out.send_replacing(&item, gen, batch, false).await == Delivery::Sent
                    }
                    None => false,
                }
            } else {
                out.send_all(&item).await
            };
            if sent {
                speakers += 1;
            }
        }
        still_there(p.attachment.as_deref(), &targets, speakers)?;
        Ok(SpeechControlResult { speakers })
    }

    /// A page of the final texts of `thread` before `before` (all without it), newest first:
    /// `twr.db`'s, then the archive's, merged by seq.
    fn finals_page(
        &self,
        thread: &str,
        before: Option<u64>,
        limit: usize,
    ) -> anyhow::Result<Vec<Event>> {
        let mut page = store::speakable_finals(&self.inner.reader(), thread, before, limit)?;
        let archived = match self.inner.archive_reader().as_ref() {
            Some(a) => store::speakable_finals(a, thread, before, limit)?,
            None => Vec::new(),
        };
        if !archived.is_empty() {
            let have: std::collections::HashSet<u64> = page.iter().map(|e| e.seq).collect();
            page.extend(archived.into_iter().filter(|e| !have.contains(&e.seq)));
            page.sort_by_key(|e| std::cmp::Reverse(e.seq));
            page.truncate(limit);
        }
        Ok(page)
    }

    /// The last `n` messages of `thread` read aloud, oldest first: its final texts of
    /// conversation turns, read backwards a page at a time, [`PAGES`] pages at most.
    fn last_messages(&self, thread: &str, n: usize) -> Result<Vec<Event>, RpcError> {
        let mut out = Vec::new();
        let mut turns: HashMap<u64, bool> = HashMap::new();
        let mut before = None;
        'pages: for _ in 0..PAGES {
            let page = self.finals_page(thread, before, PAGE).map_err(internal)?;
            let Some(last) = page.last() else {
                break;
            };
            before = Some(last.seq);
            let full = page.len() == PAGE;
            for ev in page {
                let Some(turn) = ev.turn else {
                    continue;
                };
                if !readable_final(self, &ev) {
                    continue;
                }
                let readable = *turns
                    .entry(turn)
                    .or_insert_with(|| turn_readable(self, thread, turn, false));
                if readable {
                    out.push(ev);
                    if out.len() == n {
                        break 'pages;
                    }
                }
            }
            if !full {
                break;
            }
        }
        out.reverse();
        Ok(out)
    }

    /// The event `seq` of `thread`, from `twr.db`, then the archive.
    fn event_at(&self, thread: &str, seq: u64) -> anyhow::Result<Option<Event>> {
        let hot = store::event_at(&self.inner.reader(), thread, seq)?;
        match hot {
            Some(e) => Ok(Some(e)),
            None => match self.inner.archive_reader().as_ref() {
                Some(a) => store::event_at(a, thread, seq),
                None => Ok(None),
            },
        }
    }

    /// The message of `thread` `seq` names: its final `agent.text`, or one of its deltas (the
    /// turn's next final text from there: the TUI may know only the first delta's seq), of a
    /// turn read aloud.
    fn message_at(&self, thread: &str, seq: u64) -> Result<Event, RpcError> {
        let bad = |m: String| rpc(codes::BAD_REQUEST, m);
        let ev = self
            .event_at(thread, seq)
            .map_err(internal)?
            .ok_or_else(|| rpc(codes::NOT_FOUND, format!("{thread} has no event {seq}")))?;
        let EventBody::AgentText(t) = &ev.body else {
            return Err(bad(format!("event {seq} of {thread} is no message")));
        };
        let Some(turn) = ev.turn else {
            return Err(bad(format!("event {seq} of {thread} is no message")));
        };
        let ev = if t.is_final {
            ev
        } else {
            let hot = store::next_final_text(&self.inner.reader(), thread, turn, seq)
                .map_err(internal)?;
            let found = match hot {
                Some(e) => Some(e),
                None => match self.inner.archive_reader().as_ref() {
                    Some(a) => store::next_final_text(a, thread, turn, seq).map_err(internal)?,
                    None => None,
                },
            };
            found.ok_or_else(|| bad(format!("the message at {seq} is still being written")))?
        };
        if !readable_final(self, &ev) {
            return Err(bad(format!("event {seq} of {thread} is no message")));
        }
        if !turn_readable(self, thread, turn, false) {
            return Err(bad(format!(
                "the message at {seq} is not read aloud (a handoff, a compaction or a turn \
                 taken back)"
            )));
        }
        Ok(ev)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outbox() -> (
        Arc<Outbox>,
        mpsc::Sender<SpeechItem>,
        mpsc::Receiver<SpeechItem>,
    ) {
        let (tx, rx) = mpsc::channel(8);
        let out = Arc::new(Outbox {
            turn: tokio::sync::Mutex::new(()),
            tx: tx.downgrade(),
            follows: std::sync::Mutex::default(),
            moved: Arc::default(),
        });
        (out, tx, rx)
    }

    fn part() -> SpeechItem {
        SpeechItem::Part {
            batch: 1,
            n: 0,
            seq: 1,
            text: "Hola.".into(),
            end: false,
            truncated: false,
            drop: false,
        }
    }

    /// A stop that comes while a follow waits to send: the follow's part is not sent after
    /// it (the follow checks, under the lock, that nothing replaced it).
    #[tokio::test]
    async fn a_stop_while_a_follow_waits_to_send_ends_it_there() {
        let (out, _tx, mut rx) = outbox();
        let gen = out.supersede(1).unwrap();
        // Another sender holds the speaker: the follow waits for its turn, its generation
        // still current.
        let held = out.turn.lock().await;
        let follow = {
            let out = out.clone();
            tokio::spawn(async move { out.send_following(&[part()], gen).await })
        };
        tokio::task::yield_now().await;
        assert!(!follow.is_finished());
        // `/read stop`: the generation moves before the stop is sent, the stop waits behind.
        let stop = {
            let out = out.clone();
            tokio::spawn(async move {
                let gen = out.supersede(2).unwrap();
                out.send_following(
                    &[SpeechItem::Ctl {
                        op: CtlOp::Stop,
                        value: None,
                    }],
                    gen,
                )
                .await
            })
        };
        tokio::task::yield_now().await;
        drop(held);
        assert_eq!(
            follow.await.unwrap(),
            Delivery::Replaced,
            "the follow sends nothing more"
        );
        assert_eq!(stop.await.unwrap(), Delivery::Sent);
        assert!(matches!(
            rx.try_recv(),
            Ok(SpeechItem::Ctl {
                op: CtlOp::Stop,
                ..
            })
        ));
        assert!(
            rx.try_recv().is_err(),
            "nothing of the follow after the stop"
        );
    }

    /// A follow still current sends; one replaced while it waited for room sends nothing.
    #[tokio::test]
    async fn a_follow_replaced_while_it_waits_for_room_sends_nothing() {
        let (out, _tx, mut rx) = outbox();
        let gen = out.supersede(1).unwrap();
        assert_eq!(out.send_following(&[part()], gen).await, Delivery::Sent);
        assert!(matches!(rx.try_recv(), Ok(SpeechItem::Part { .. })));
        // The channel full: the follow waits for room under the lock.
        for _ in 0..8 {
            assert!(out.send_all(&[part()]).await);
        }
        let follow = {
            let out = out.clone();
            tokio::spawn(async move { out.send_following(&[part()], gen).await })
        };
        tokio::task::yield_now().await;
        out.supersede(2).unwrap();
        let _ = rx.recv().await;
        assert_eq!(follow.await.unwrap(), Delivery::Replaced);
        let mut left = 0;
        while rx.try_recv().is_ok() {
            left += 1;
        }
        assert_eq!(left, 7, "only what was there before");
    }

    /// Requests reach a speaker in any order (one waited on another speaker): an older one
    /// that comes after a newer one ends nothing of it, and is not sent. A stop on the
    /// speaker itself ends only the follow it names, if it is still the last.
    #[tokio::test]
    async fn an_older_request_never_ends_a_newer_follow() {
        let (out, _tx, _rx) = outbox();
        let newer = out.supersede(5).unwrap();
        assert_eq!(out.supersede(4), None, "the older request reached it last");
        assert_eq!(out.supersede(5), None);
        assert!(out.follows_at(newer), "the newer follow goes on");
        out.stop_follow(4);
        assert!(
            out.follows_at(newer),
            "a stop of another follow ends nothing"
        );
        out.stop_follow(5);
        assert!(!out.follows_at(newer), "stopped on the speaker");
        assert!(out.supersede(6).is_some());
        out.end_follows();
        assert_eq!(out.supersede(6), None, "detached: still in order");
    }

    /// A follow whose subscription failed before any event came subscribes again where it
    /// started, after the turn's start: not from the thread's start, where a stop of before
    /// the turn would end it with nothing read.
    #[tokio::test]
    async fn a_follow_subscribed_again_before_any_event_goes_on_from_its_start() {
        use twr_core::config::Config;
        use twr_core::event::{Source, ThreadCreated, TurnEnded, TurnStarted};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("twr.db");
        let mut o = crate::HubOptions::new(&db, Config::default());
        o.wake_after = Some(Duration::ZERO);
        o.stall_after = Some(Duration::ZERO);
        let hub = Hub::open(o).await.unwrap();
        let on = |turn: Option<u64>, body: EventBody| {
            hub.append("c1", turn, Source::Hub, body, None).unwrap()
        };
        on(
            None,
            EventBody::ThreadCreated(ThreadCreated {
                name: "c1".into(),
                box_name: "local".into(),
                runtime: "claude".into(),
                ..Default::default()
            }),
        );
        // Turn 1, then its thread stopped: history before the turn followed.
        on(
            Some(1),
            EventBody::TurnStarted(TurnStarted {
                prompt: "one".into(),
                ..Default::default()
            }),
        );
        on(Some(1), EventBody::TurnEnded(TurnEnded::default()));
        on(None, EventBody::ThreadStopped(Default::default()));
        let start = on(
            Some(2),
            EventBody::TurnStarted(TurnStarted {
                prompt: "two".into(),
                ..Default::default()
            }),
        );
        let (out, _tx, mut rx) = outbox();
        let gen = out.supersede(1).unwrap();
        let mut sub = hub.subscribe_thread("c1", 0).unwrap();
        let after = start.seq - 1;
        sub.start_after(after);
        let now = tokio::time::Instant::now();
        let follower = Follower {
            hub: hub.clone(),
            thread: "c1".into(),
            turn: 2,
            deadline: now + Duration::from_secs(FOLLOW_MAX_SECS),
            start_by: now + Duration::from_secs(FOLLOW_START_SECS),
            targets: vec![(out, gen)],
            moved: Arc::default(),
            batch: 1,
            next_n: 0,
            cutoff: None,
            cutoff_items: HashMap::new(),
            itemless_end: None,
            answers: HashMap::new(),
            silent_finals: HashMap::new(),
            pending_finals: HashSet::new(),
            deferred: HashSet::new(),
            finished: HashSet::new(),
            held: None,
            phased: false,
            completed: false,
            started: true,
            after,
        };
        // Its first read fails: the events are out of reach until it subscribes again.
        let c = rusqlite::Connection::open(&db).unwrap();
        c.busy_timeout(Duration::from_secs(5)).unwrap();
        c.execute_batch("ALTER TABLE events RENAME TO events_hidden")
            .unwrap();
        let task = tokio::spawn(follower.run(sub, Running::new(Arc::default())));
        tokio::time::sleep(RETRY_FIRST / 3).await;
        c.execute_batch("ALTER TABLE events_hidden RENAME TO events")
            .unwrap();
        on(
            Some(2),
            EventBody::AgentText(AgentText {
                text: "Done.".into(),
                is_final: true,
                ..Default::default()
            }),
        );
        on(Some(2), EventBody::TurnEnded(TurnEnded::default()));
        let item = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(&item, SpeechItem::Part { text, end: true, .. } if text == "Done."),
            "{item:?}"
        );
        assert_eq!(rx.recv().await, Some(SpeechItem::FollowEnd { batch: 1 }));
        task.await.unwrap();
        hub.shutdown().await;
    }

    /// A follow whose subscription failed, woken while it waits to subscribe again (another
    /// speaker's request or stop moved the follows on), never reads the failed subscription:
    /// it subscribes again when its wait is over, reads the turn, and ends with `follow_end`.
    #[tokio::test]
    async fn a_follow_woken_while_it_waits_to_subscribe_again_still_ends() {
        use twr_core::config::Config;
        use twr_core::event::{Source, ThreadCreated, TurnEnded, TurnStarted};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("twr.db");
        let mut o = crate::HubOptions::new(&db, Config::default());
        o.wake_after = Some(Duration::ZERO);
        o.stall_after = Some(Duration::ZERO);
        let hub = Hub::open(o).await.unwrap();
        let on = |turn: Option<u64>, body: EventBody| {
            hub.append("c1", turn, Source::Hub, body, None).unwrap()
        };
        on(
            None,
            EventBody::ThreadCreated(ThreadCreated {
                name: "c1".into(),
                box_name: "local".into(),
                runtime: "claude".into(),
                ..Default::default()
            }),
        );
        let start = on(
            Some(1),
            EventBody::TurnStarted(TurnStarted {
                prompt: "one".into(),
                ..Default::default()
            }),
        );
        let (out, _tx, mut rx) = outbox();
        let gen = out.supersede(1).unwrap();
        let mut sub = hub.subscribe_thread("c1", 0).unwrap();
        let after = start.seq - 1;
        sub.start_after(after);
        let moved: Arc<tokio::sync::Notify> = Arc::default();
        let now = tokio::time::Instant::now();
        let follower = Follower {
            hub: hub.clone(),
            thread: "c1".into(),
            turn: 1,
            deadline: now + Duration::from_secs(FOLLOW_MAX_SECS),
            start_by: now + Duration::from_secs(FOLLOW_START_SECS),
            targets: vec![(out, gen)],
            moved: Arc::clone(&moved),
            batch: 1,
            next_n: 0,
            cutoff: None,
            cutoff_items: HashMap::new(),
            itemless_end: None,
            answers: HashMap::new(),
            silent_finals: HashMap::new(),
            pending_finals: HashSet::new(),
            deferred: HashSet::new(),
            finished: HashSet::new(),
            held: None,
            phased: false,
            completed: false,
            started: true,
            after,
        };
        let c = rusqlite::Connection::open(&db).unwrap();
        c.busy_timeout(Duration::from_secs(5)).unwrap();
        c.execute_batch("ALTER TABLE events RENAME TO events_hidden")
            .unwrap();
        let task = tokio::spawn(follower.run(sub, Running::new(Arc::default())));
        // Woken twice while it waits, the thread still out of reach the first time.
        tokio::time::sleep(RETRY_FIRST / 4).await;
        moved.notify_waiters();
        tokio::time::sleep(RETRY_FIRST / 4).await;
        c.execute_batch("ALTER TABLE events_hidden RENAME TO events")
            .unwrap();
        moved.notify_waiters();
        on(
            Some(1),
            EventBody::AgentText(AgentText {
                text: "Done.".into(),
                is_final: true,
                ..Default::default()
            }),
        );
        on(Some(1), EventBody::TurnEnded(TurnEnded::default()));
        let item = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(&item, SpeechItem::Part { text, end: true, .. } if text == "Done."),
            "{item:?}"
        );
        assert_eq!(rx.recv().await, Some(SpeechItem::FollowEnd { batch: 1 }));
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap();
        hub.shutdown().await;
    }

    /// A follow's end that found no room is sent once the speaker has room; not once a newer
    /// request replaced the follow, nor to a speaker gone.
    #[tokio::test(start_paused = true)]
    async fn a_follows_end_waits_for_room() {
        let (out, _tx, mut rx) = outbox();
        let gen = out.supersede(1).unwrap();
        for _ in 0..8 {
            assert!(out.send_all(&[part()]).await);
        }
        assert_eq!(out.send_following(&[part()], gen).await, Delivery::Full);
        Arc::clone(&out).end_follow_later(1, gen);
        tokio::time::sleep(Duration::from_secs(30)).await;
        for _ in 0..8 {
            assert!(matches!(rx.recv().await, Some(SpeechItem::Part { .. })));
        }
        tokio::time::sleep(FOLLOW_END_RETRY * 2).await;
        assert_eq!(rx.try_recv(), Ok(SpeechItem::FollowEnd { batch: 1 }));
        // Replaced while it waited: the speaker hears the newer request, not this end.
        let gen = out.supersede(2).unwrap();
        for _ in 0..8 {
            assert!(out.send_all(&[part()]).await);
        }
        Arc::clone(&out).end_follow_later(2, gen);
        out.supersede(3).unwrap();
        for _ in 0..8 {
            rx.recv().await.unwrap();
        }
        tokio::time::sleep(FOLLOW_END_RETRY * 2).await;
        assert!(rx.try_recv().is_err());
    }

    /// A follow the speaker was sent the start of, replaced by a request and then a stop
    /// neither of which found room: the speaker still gets its end once it has room, once
    /// (else it would report it under way for ever). One a later request reached ends there:
    /// nothing more to end.
    #[tokio::test(start_paused = true)]
    async fn a_replacement_with_no_room_still_ends_the_follow_it_replaced() {
        let (out, _tx, mut rx) = outbox();
        let begin = |batch| {
            [SpeechItem::Follow {
                thread: "c1".into(),
                turn: 1,
                batch,
            }]
        };
        let stop = [SpeechItem::Ctl {
            op: CtlOp::Stop,
            value: None,
        }];
        let gen = out.supersede(1).unwrap();
        assert_eq!(
            out.send_replacing(&begin(1), gen, 1, true).await,
            Delivery::Sent
        );
        for _ in 0..7 {
            assert!(out.send_all(&[part()]).await);
        }
        // A request (a replace and a message): no room.
        let gen = out.supersede(2).unwrap();
        let request = [
            SpeechItem::Ctl {
                op: CtlOp::Replace,
                value: Some(json!({"batch": 2, "count": 1})),
            },
            part(),
        ];
        assert_eq!(
            out.send_replacing(&request, gen, 2, false).await,
            Delivery::Full
        );
        assert!(!out.follows_at(gen - 1), "the follow is over on the hub");
        // Then a stop: no room either.
        let gen = out.supersede(3).unwrap();
        assert_eq!(
            out.send_replacing(&stop, gen, 3, false).await,
            Delivery::Full
        );
        for _ in 0..8 {
            rx.recv().await.unwrap();
        }
        tokio::time::sleep(FOLLOW_END_RETRY * 2).await;
        assert_eq!(rx.try_recv(), Ok(SpeechItem::FollowEnd { batch: 1 }));
        tokio::time::sleep(FOLLOW_END_RETRY * 4).await;
        assert!(rx.try_recv().is_err(), "its end once");

        // A follow a request then reached: ended there. A stop with no room after it ends
        // nothing more.
        let gen = out.supersede(4).unwrap();
        assert_eq!(
            out.send_replacing(&begin(4), gen, 4, true).await,
            Delivery::Sent
        );
        let gen = out.supersede(5).unwrap();
        assert_eq!(
            out.send_replacing(&request, gen, 5, false).await,
            Delivery::Sent
        );
        for _ in 0..5 {
            assert!(out.send_all(&[part()]).await);
        }
        let gen = out.supersede(6).unwrap();
        assert_eq!(
            out.send_replacing(&stop, gen, 6, false).await,
            Delivery::Full
        );
        for _ in 0..8 {
            rx.recv().await.unwrap();
        }
        tokio::time::sleep(FOLLOW_END_RETRY * 4).await;
        assert!(rx.try_recv().is_err(), "nothing left to end");
    }

    /// A replacement larger than the speaker's whole queue is never taken for a speaker gone:
    /// the follow it replaced still gets its end there. A batch is kept within the queue.
    #[tokio::test(start_paused = true)]
    async fn a_replacement_larger_than_the_queue_still_ends_the_follow_it_replaced() {
        let (out, _tx, mut rx) = outbox();
        let gen = out.supersede(1).unwrap();
        let begin = [SpeechItem::Follow {
            thread: "c1".into(),
            turn: 1,
            batch: 1,
        }];
        assert_eq!(
            out.send_replacing(&begin, gen, 1, true).await,
            Delivery::Sent
        );
        assert!(matches!(rx.recv().await, Some(SpeechItem::Follow { .. })));
        let gen = out.supersede(2).unwrap();
        let mut request = vec![SpeechItem::Ctl {
            op: CtlOp::Replace,
            value: Some(json!({"batch": 2, "count": 8})),
        }];
        request.extend(std::iter::repeat_n(part(), 8));
        assert_eq!(
            out.send_replacing(&request, gen, 2, false).await,
            Delivery::Full,
            "not gone: the speaker is there"
        );
        tokio::time::sleep(FOLLOW_END_RETRY * 2).await;
        assert_eq!(rx.try_recv(), Ok(SpeechItem::FollowEnd { batch: 1 }));
        assert!(rx.try_recv().is_err(), "nothing of the batch");

        // A batch keeps its last messages, within the room it is given.
        let ev = |seq| {
            Event::new(
                "c1",
                seq,
                Some(1),
                twr_core::event::Source::Hub,
                EventBody::TurnEnded(Default::default()),
            )
        };
        let finals: Vec<Event> = (1..=10).map(ev).collect();
        let fit: Vec<u64> = fit_batch(&finals, 7).iter().map(|e| e.seq).collect();
        assert_eq!(fit, (4..=10).collect::<Vec<_>>());
        assert_eq!(fit_batch(&finals, 20).len(), 10);
    }

    /// A follower whose subscription fails until [`FailingFollow::heal`].
    struct FailingFollow {
        _dir: tempfile::TempDir,
        hub: Hub,
        db: rusqlite::Connection,
        follower: Follower,
        sub: ThreadSubscription,
        out: Arc<Outbox>,
        _tx: mpsc::Sender<SpeechItem>,
        rx: mpsc::Receiver<SpeechItem>,
    }

    impl FailingFollow {
        /// The events back where they were, and the hub shut down.
        async fn heal(db: rusqlite::Connection, hub: Hub) {
            db.execute_batch("ALTER TABLE events_hidden RENAME TO events")
                .unwrap();
            hub.shutdown().await;
        }
    }

    /// A hub whose thread `c1` has turn 1 started (nothing else of it), and a follower of it
    /// from its start, its events out of reach (`events` renamed): its subscription fails.
    /// Its deadline `deadline` from now.
    async fn failing_follower(deadline: Duration) -> FailingFollow {
        use twr_core::config::Config;
        use twr_core::event::{Source, ThreadCreated, TurnStarted};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("twr.db");
        let mut o = crate::HubOptions::new(&db, Config::default());
        o.wake_after = Some(Duration::ZERO);
        o.stall_after = Some(Duration::ZERO);
        let hub = Hub::open(o).await.unwrap();
        hub.append(
            "c1",
            None,
            Source::Hub,
            EventBody::ThreadCreated(ThreadCreated {
                name: "c1".into(),
                box_name: "local".into(),
                runtime: "claude".into(),
                ..Default::default()
            }),
            None,
        )
        .unwrap();
        let start = hub
            .append(
                "c1",
                Some(1),
                Source::Hub,
                EventBody::TurnStarted(TurnStarted {
                    prompt: "one".into(),
                    ..Default::default()
                }),
                None,
            )
            .unwrap();
        let (out, tx, rx) = outbox();
        let gen = out.supersede(1).unwrap();
        let mut sub = hub.subscribe_thread("c1", 0).unwrap();
        let after = start.seq - 1;
        sub.start_after(after);
        let now = tokio::time::Instant::now();
        let follower = Follower {
            hub: hub.clone(),
            thread: "c1".into(),
            turn: 1,
            deadline: now + deadline,
            start_by: now + deadline,
            targets: vec![(Arc::clone(&out), gen)],
            moved: Arc::clone(&out.moved),
            batch: 1,
            next_n: 0,
            cutoff: None,
            cutoff_items: HashMap::new(),
            itemless_end: None,
            answers: HashMap::new(),
            silent_finals: HashMap::new(),
            pending_finals: HashSet::new(),
            deferred: HashSet::new(),
            finished: HashSet::new(),
            held: None,
            phased: false,
            completed: false,
            started: true,
            after,
        };
        let c = rusqlite::Connection::open(&db).unwrap();
        c.busy_timeout(Duration::from_secs(5)).unwrap();
        c.execute_batch("ALTER TABLE events RENAME TO events_hidden")
            .unwrap();
        FailingFollow {
            _dir: dir,
            hub,
            db: c,
            follower,
            sub,
            out,
            _tx: tx,
            rx,
        }
    }

    #[tokio::test]
    async fn follower_reuses_cutoff_verdict_and_bypasses_it_for_deferred_items() {
        use twr_core::event::Source;

        let FailingFollow {
            _dir,
            hub,
            db,
            mut follower,
            ..
        } = failing_follower(Duration::from_secs(FOLLOW_MAX_SECS)).await;
        db.execute_batch("ALTER TABLE events_hidden RENAME TO events")
            .unwrap();
        let delta = |id: &str| {
            Arc::new(
                hub.append(
                    "c1",
                    Some(1),
                    Source::Hub,
                    EventBody::AgentText(AgentText {
                        text: "Draft. ".into(),
                        delta: true,
                        ext: Some(serde_json::Map::from_iter([(
                            "codex".into(),
                            json!({"phase": "final_answer", "item": id}),
                        )])),
                        ..Default::default()
                    }),
                    None,
                )
                .unwrap(),
            )
        };
        let old = delta("old");
        follower.cutoff = Some(old.seq);
        follower.on_event(&delta("old")).await;
        let old_key = Some("old".to_owned());
        assert_eq!(follower.cutoff_items.get(&old_key), Some(&true));

        // With the original delta gone, a second lookup would let the suffix stream.
        db.execute("DELETE FROM events WHERE id = ?1", [&old.id])
            .unwrap();
        follower.on_event(&delta("old")).await;
        assert!(follower.answers.is_empty());

        for id in ["capacity", "pending", "finished"] {
            match id {
                "capacity" => follower.deferred.insert(id.to_owned()),
                "pending" => follower.pending_finals.insert(id.to_owned()),
                _ => follower.finished.insert(id.to_owned()),
            };
            follower.on_event(&delta(id)).await;
            assert!(!follower.cutoff_items.contains_key(&Some(id.to_owned())));
        }
        follower
            .cutoff_items
            .extend((0..FOLLOW_FINISHED_MAX - 1).map(|n| (Some(n.to_string()), true)));
        follower.on_event(&delta("overflow")).await;
        assert_eq!(follower.cutoff_items.len(), FOLLOW_FINISHED_MAX);
        assert!(follower.deferred.contains("overflow"));
        assert!(follower.answers.is_empty());
        hub.shutdown().await;
    }

    /// A follow whose subscription keeps failing still ends at its deadline (its end sent),
    /// not after a wait to subscribe again; and at once when a request or a stop replaces it.
    #[tokio::test]
    async fn a_follow_whose_subscription_fails_keeps_its_deadline_and_its_stops() {
        let mut f = failing_follower(Duration::from_millis(200)).await;
        let begun = tokio::time::Instant::now();
        let task = tokio::spawn(f.follower.run(f.sub, Running::new(Arc::default())));
        let end = tokio::time::timeout(Duration::from_secs(10), f.rx.recv())
            .await
            .unwrap();
        assert_eq!(end, Some(SpeechItem::FollowEnd { batch: 1 }));
        assert!(
            begun.elapsed() < RETRY_FIRST * 3 / 4,
            "ended at its deadline, not after the retry's wait: {:?}",
            begun.elapsed()
        );
        task.await.unwrap();
        FailingFollow::heal(f.db, f.hub).await;

        let mut f = failing_follower(Duration::from_secs(FOLLOW_MAX_SECS)).await;
        let out = f.out;
        let task = tokio::spawn(f.follower.run(f.sub, Running::new(Arc::default())));
        // Its read failed: it waits to subscribe again.
        tokio::time::sleep(RETRY_FIRST / 4).await;
        assert!(!task.is_finished());
        let begun = tokio::time::Instant::now();
        out.supersede(2).unwrap();
        tokio::time::timeout(RETRY_FIRST / 2, task)
            .await
            .expect("a stop ends it at once")
            .unwrap();
        assert!(begun.elapsed() < RETRY_FIRST / 2);
        assert!(f.rx.try_recv().is_err(), "nothing sent after the stop");
        FailingFollow::heal(f.db, f.hub).await;
    }
}

//! The player: a queue of messages and what is being said, as a pure state machine
//! ([`Machine`]), and the driver that makes an [`Engine`] say what the machine says is current
//! ([`Player`]).
//!
//! - **Order.** Messages are said in the order they came. A `/read N` batch ([`Machine::replace`])
//!   stops what is said, empties the queue and goes first; live messages that come after it
//!   queue behind it. Only the latest batch counts: request messages of any other are dropped,
//!   and a `replace` of an older batch than one already seen from that hub (a hub numbers its
//!   batches in order; two requests may reach the speaker the other way round) is ignored. A
//!   batch none of whose messages came for [`BATCH_IDLE_TICKS`] ticks ([`Machine::tick`]) ends
//!   with what came: a message the speaker couldn't read (a newer hub's) never holds the rest.
//! - **Live.** A live (or catch-up) message of a workspace whose live reading is off is not
//!   queued; it counts as handled.
//! - **Never twice.** A live or catch-up message is played at most once per process: the
//!   machine remembers the last [`SEEN_MAX`] `(thread, seq)` it got, and drops one it saw.
//!   Request messages are exempt (you asked).
//! - **Watermarks** ([`Effect::Watermark`]): a live or catch-up message's seq is handled once
//!   it starts playing, or once it is dropped (live off, stop, replace, an engine failure).
//!   So a restart mid-message never repeats it.
//! - **Announcements** ([`Machine::announce`]): a hub's fixed sentence that something needs
//!   the user (`api needs your permission`), queued like any entry, only while live reading is
//!   on for its workspace, and let go when it goes off. One waiting with the same key is
//!   replaced in place (one per thread), and a retract ([`Machine::retract`]) drops one still
//!   waiting: its items were answered meanwhile. They move no watermark, and a hub gone takes
//!   its waiting ones with it (no retract can come any more, and none is sent again).
//! - **Prefaces.** `Reading N messages` before a batch of several; the workspace's name when
//!   several workspaces read live; `long message, about N minutes` for one over two minutes;
//!   `message cut short; the rest is on screen` after a truncated one.
//! - **Follows** ([`Machine::follow`], [`Machine::part`]): a batch whose messages are still
//!   being written. Each message starts open, its chunks coming with its parts; it is said as
//!   they come (waiting for more once it said what came), and ends with its last part. It
//!   starts once its language is known (when voices per language are set: a reply never
//!   changes voice after its first words), or it has [`LANG_WAIT_CHARS`], or it ended. A
//!   message taken back drops what was not said; one that gets no part for
//!   [`FOLLOW_IDLE_TICKS`], or whose hub went away, ends cut short. The speaker keeps up to
//!   `FOLLOW_BUFFER_MESSAGES` messages and `FOLLOW_BUFFER_BYTES` bytes of follow text,
//!   including the current message. If a part would exceed either limit, it finishes the
//!   buffered text in order, says the cut-short notice and stops accepting parts.
//!   A live copy of a followed turn is not read again; other live messages wait behind the
//!   follow's queued messages. Stop, pause and skip act on a follow as on any message (stopped
//!   or skipped, the rest of it is dropped as it comes). A follow is under way
//!   ([`Machine::following`], `following` in `speech.state`) from its `follow` until its hub
//!   says it is over ([`Machine::follow_end`]) and what came of it was said, or a stop, another
//!   request, or its hub going away ends it; also between two of its messages, while nothing
//!   plays. A follow its hub never ends (a newer hub's failure) stops counting after
//!   [`FOLLOW_GONE_TICKS`] with nothing of it.

use std::collections::{BTreeMap, HashSet, VecDeque};

use twr_core::speech::{
    estimate_secs, Origin, Playing, SpeechStateParams, FOLLOW_BUFFER_BYTES, FOLLOW_BUFFER_MESSAGES,
};

use crate::engine::{Engine, Prefs, SpeakFuture};

/// How many `(thread, seq)` the machine remembers for de-duplication.
pub const SEEN_MAX: usize = 4096;

/// A message estimated longer than this many seconds gets the `long message` preface.
pub const LONG_SECS: u64 = 120;

/// How many [`Machine::tick`]s a batch still coming may go without a message of it before it
/// ends with what came (the speaker ticks every second).
pub const BATCH_IDLE_TICKS: u32 = 10;

/// How many [`Machine::tick`]s a followed message may go without a part before it ends, cut
/// short.
pub const FOLLOW_IDLE_TICKS: u32 = 120;

/// A followed message starts with this many characters even when its language is not known
/// yet.
pub const LANG_WAIT_CHARS: usize = 160;

/// Turns followed that the machine remembers (their live messages are not read again).
const FOLLOWED_MAX: usize = 64;

/// How many [`Machine::tick`]s a follow may go with nothing of it (no part, nothing of it
/// waiting or said) before it no longer counts as under way without its `follow_end`: past
/// the longest a hub follows a turn.
pub const FOLLOW_GONE_TICKS: u32 = twr_core::speech::FOLLOW_MAX_SECS as u32 + 60;

/// A message to say, as it reaches the player (its text already in utterances).
#[derive(Debug, Clone, PartialEq)]
pub struct Msg {
    /// The workspace (of the link) it came from.
    pub ws: String,
    /// Its thread.
    pub thread: String,
    /// The seq of its final text.
    pub seq: u64,
    /// Its utterances (`twr_core::speech::utterances`).
    pub chunks: Vec<String>,
    /// Why it was sent.
    pub origin: Origin,
    /// Its `/read N` batch (request messages).
    pub batch: Option<u64>,
    /// Not all of it came.
    pub truncated: bool,
    /// Its turn, if the hub said.
    pub turn: Option<u64>,
    /// More of it is coming ([`Machine::part`]).
    pub open: bool,
    /// Which message of a follow it is.
    pub part: Option<u32>,
}

impl Msg {
    /// A message with its chunks, closed.
    pub fn new(ws: &str, thread: &str, seq: u64, chunks: Vec<String>, origin: Origin) -> Msg {
        Msg {
            ws: ws.to_string(),
            thread: thread.to_string(),
            seq,
            chunks,
            origin,
            batch: None,
            truncated: false,
            turn: None,
            open: false,
            part: None,
        }
    }
}

/// What a speaker says after a message cut short.
pub const CUT_SHORT: &str = "message cut short; the rest is on screen.";

/// What the machine asks of the speaker around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Everything of `thread` up to `seq` was handled: persist it (as a maximum).
    Watermark {
        /// The thread.
        thread: String,
        /// Its seq.
        seq: u64,
    },
    /// As [`Effect::Watermark`], for a message that starts now: persisted once the engine
    /// stopped what it said before (`spd-say -C` may take a moment) and is saying it, so a
    /// speaker ended in between doesn't count it as read.
    Started {
        /// The thread.
        thread: String,
        /// Its seq.
        seq: u64,
    },
}

/// An entry of the queue.
#[derive(Debug, Clone, PartialEq)]
enum Entry {
    /// A message.
    Msg(Msg),
    /// Something to say that is no message (`N earlier messages came while I was
    /// disconnected`, an announcement).
    Notice {
        /// The workspace it is about.
        ws: String,
        /// An announcement's key ([`Machine::announce`]); none for the speaker's own notes.
        key: Option<String>,
        /// The batch this notice ends, if its playback backlog overflowed.
        follow: Option<u64>,
        /// What to say.
        text: String,
    },
}

impl Entry {
    fn ws(&self) -> &str {
        match self {
            Entry::Msg(m) => &m.ws,
            Entry::Notice { ws, .. } => ws,
        }
    }
}

/// Which chunk of which started entry is current: what [`Machine::chunk_done`] reports on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    /// The started entry (unique per start).
    pub play: u64,
    /// The utterance, from 0.
    pub chunk: usize,
}

/// The entry being said.
#[derive(Debug, Clone)]
struct Current {
    play: u64,
    entry: Entry,
    utterances: Vec<String>,
    body_start: usize,
    /// Each utterance's language: the message's for its chunks, none for twr's own words
    /// around them ("Reading 3 messages.").
    langs: Vec<Option<&'static str>>,
    chunk: usize,
    /// Its place in the batch, if it is a batch message: (n from 1, of).
    batch: Option<(u32, u32)>,
    /// The message's language, once known.
    lang: Option<&'static str>,
    /// Ticks since its last part (an open message).
    idle: u32,
}

impl Current {
    fn is_reply(&self) -> bool {
        matches!(&self.entry, Entry::Msg(m) if self.chunk >= self.body_start
            && self.chunk - self.body_start < m.chunks.len())
    }
}

/// The `/read N` batch being read.
#[derive(Debug, Clone)]
struct Batch {
    ws: String,
    id: u64,
    count: u32,
    received: u32,
    started: u32,
    /// Ticks since the last of its messages came (or its `replace`).
    idle: u32,
    /// A follow's: its thread and turn.
    follow: Option<(String, u64)>,
    /// A follow's: the `n` of its next message.
    next_n: u64,
    /// A follow's: its hub said it is over ([`Machine::follow_end`]), or it went away.
    ended: bool,
    /// A follow's: ticks with nothing of it (no part, nothing of it waiting or said).
    quiet: u32,
}

/// The player's state (see the module documentation). Pure: no engine, no time.
#[derive(Debug)]
pub struct Machine {
    queue: VecDeque<Entry>,
    /// How many entries at the queue's front are the batch's.
    batch_queued: usize,
    batch: Option<Batch>,
    current: Option<Current>,
    paused: bool,
    live: BTreeMap<String, bool>,
    /// The newest batch id each workspace's hub sent (its ids only grow while it is attached).
    latest_batch: BTreeMap<String, u64>,
    /// Per workspace, the follow last ended here before its end came, by anything but its own
    /// hub ([`Machine::displace`]: a stop on this speaker, another hub's request or stop, an
    /// engine failure): its hub is told (`stopped_follow`), and sends nothing more of it.
    stopped_follow: BTreeMap<String, u64>,
    seen: HashSet<(String, u64)>,
    /// Per thread, places handled that its watermark could not move to yet (a message waits
    /// before them): reached by the next mark that may ([`Machine::mark`]).
    deferred: BTreeMap<String, std::collections::BTreeSet<u64>>,
    seen_order: VecDeque<(String, u64)>,
    /// Turns followed, the latest last: `(ws, thread, turn)`.
    followed: VecDeque<(String, String, u64)>,
    /// Per queued open message (by its batch and `n`), ticks since its last part.
    waiting_idle: BTreeMap<(u64, u32), u32>,
    prefs: Prefs,
    next_play: u64,
    error: Option<String>,
    effects: Vec<Effect>,
}

impl Machine {
    /// An idle player speaking with `prefs`; live reading off everywhere.
    pub fn new(prefs: Prefs) -> Machine {
        Machine {
            queue: VecDeque::new(),
            batch_queued: 0,
            batch: None,
            current: None,
            paused: false,
            live: BTreeMap::new(),
            latest_batch: BTreeMap::new(),
            stopped_follow: BTreeMap::new(),
            seen: HashSet::new(),
            deferred: BTreeMap::new(),
            seen_order: VecDeque::new(),
            followed: VecDeque::new(),
            waiting_idle: BTreeMap::new(),
            prefs,
            next_play: 1,
            error: None,
            effects: Vec::new(),
        }
    }

    /// The effects produced since the last call.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// The prefs chunks are said with.
    pub fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    /// Paused.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// The last engine error, until a chunk is said again.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether live reading is on for `ws`.
    pub fn live(&self, ws: &str) -> bool {
        self.live.get(ws).copied().unwrap_or(false)
    }

    /// The prefs the current chunk is said with: the voice of its language, if `voices` has
    /// one ([`Prefs::for_language`]).
    pub fn current_prefs(&self) -> Prefs {
        let lang = self
            .current
            .as_ref()
            .and_then(|c| c.langs.get(c.chunk).copied().flatten());
        self.prefs.for_language(lang)
    }

    /// The chunk said after the current one, if it is of the same entry, with its prefs (for
    /// [`Engine::prepare`]).
    pub fn upcoming(&self) -> Option<(&str, Prefs)> {
        let c = self.current.as_ref()?;
        let next = c.chunk + 1;
        let text = c.utterances.get(next)?;
        Some((
            text,
            self.prefs
                .for_language(c.langs.get(next).copied().flatten()),
        ))
    }

    /// The chunk that should be audible now (if not paused), and its text.
    pub fn current(&self) -> Option<(Key, &str)> {
        let c = self.current.as_ref()?;
        Some((
            Key {
                play: c.play,
                chunk: c.chunk,
            },
            c.utterances.get(c.chunk)?.as_str(),
        ))
    }

    /// How many entries wait (not counting the current one).
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Whether anything is being said or waits.
    pub fn busy(&self) -> bool {
        self.current.is_some() || !self.queue.is_empty()
    }

    /// Remembers `(thread, seq)`; whether it was new.
    fn first_sight(&mut self, thread: &str, seq: u64) -> bool {
        let k = (thread.to_string(), seq);
        if self.seen.contains(&k) {
            return false;
        }
        // What waits or plays counts as seen however long ago it came: the bounded memory
        // above may have let go of it while more than [`SEEN_MAX`] waited (paused).
        let here = |e: &Entry| matches!(e, Entry::Msg(m) if m.thread == thread && m.seq == seq && m.origin != Origin::Request);
        if self.queue.iter().any(here) || self.current.as_ref().is_some_and(|c| here(&c.entry)) {
            return false;
        }
        self.remember(thread, seq);
        true
    }

    /// Notes `(thread, seq)` as seen (the memory keeps the last [`SEEN_MAX`]).
    fn remember(&mut self, thread: &str, seq: u64) {
        let k = (thread.to_string(), seq);
        if !self.seen.insert(k.clone()) {
            return;
        }
        if self.seen_order.len() >= SEEN_MAX {
            if let Some(old) = self.seen_order.pop_front() {
                self.seen.remove(&old);
            }
        }
        self.seen_order.push_back(k);
    }

    /// `msg` was handled without playing (dropped): its watermark moves, for a live one.
    fn handled(&mut self, entry: &Entry) {
        if let Entry::Msg(m) = entry {
            if m.origin != Origin::Request {
                self.mark(&m.thread, m.seq);
            }
        }
    }

    /// `thread` was handled up to `seq`: its watermark moves there, but never past a live or
    /// catch-up message of that thread still waiting in the queue (only to just before the
    /// first of them), so a restart never skips one. A place it can't move to yet is kept
    /// ([`Machine::deferred`]) and reached once what waits before it is handled, so a restart
    /// doesn't say again what was said (a message asked for, then come live).
    fn mark(&mut self, thread: &str, seq: u64) {
        self.mark_as(thread, seq, false);
    }

    /// [`Machine::mark`], as a start ([`Effect::Started`]) when `started`.
    fn mark_as(&mut self, thread: &str, seq: u64, started: bool) {
        let waiting = self
            .queue
            .iter()
            .filter_map(|e| match e {
                Entry::Msg(m) if m.thread == thread && m.origin != Origin::Request => Some(m.seq),
                _ => None,
            })
            .min();
        let deferred = self.deferred.entry(thread.to_string()).or_default();
        deferred.insert(seq);
        let top = deferred.iter().next_back().copied().unwrap_or(seq);
        let to = match waiting {
            Some(w) => top.min(w.saturating_sub(1)),
            None => top,
        };
        deferred.retain(|&d| d > to);
        if deferred.is_empty() {
            self.deferred.remove(thread);
        }
        let thread = thread.to_string();
        self.effects.push(if started {
            Effect::Started { thread, seq: to }
        } else {
            Effect::Watermark { thread, seq: to }
        });
    }

    /// A message came.
    pub fn push(&mut self, msg: Msg) {
        if msg.origin == Origin::Request {
            let ours = self
                .batch
                .as_mut()
                .filter(|b| Some(b.id) == msg.batch && b.ws == msg.ws && b.received < b.count);
            let Some(b) = ours else {
                tracing::debug!(seq = msg.seq, "dropping a message of another batch");
                return;
            };
            b.idle = 0;
            if msg.chunks.is_empty() && !msg.truncated {
                // Nothing to say: the batch is one shorter (and may be all here now, which
                // lets what waits behind it go on).
                b.count -= 1;
                self.advance();
                return;
            }
            b.received += 1;
            // Asked for, so read whatever was read before; but known from now on, so the same
            // message coming live after it (the feed behind the request) isn't read again.
            self.remember(&msg.thread, msg.seq);
            self.queue.insert(self.batch_queued, Entry::Msg(msg));
            self.batch_queued += 1;
            self.advance();
            return;
        }
        // A turn followed: its answer was read as it was written.
        let followed = msg.turn.is_some_and(|t| {
            self.followed
                .iter()
                .any(|(w, th, tu)| *w == msg.ws && *th == msg.thread && *tu == t)
        });
        if followed {
            self.mark(&msg.thread, msg.seq);
            return;
        }
        if !self.first_sight(&msg.thread, msg.seq) {
            // Seen: said or let go before (or asked for), or waiting. Handled either way: its
            // watermark moves (never past one still waiting), so a restart doesn't say it.
            self.mark(&msg.thread, msg.seq);
            return;
        }
        let entry = Entry::Msg(msg);
        let Entry::Msg(m) = &entry else {
            unreachable!()
        };
        if !self.live(&m.ws) || m.chunks.is_empty() {
            self.handled(&entry);
            return;
        }
        self.queue.push_back(entry);
        self.advance();
    }

    /// `ws`'s hub asked for batch `id` of `count` messages (`/read N`): stop, empty the queue,
    /// and read those next. Ignored when that hub already sent a batch numbered `id` or
    /// higher: the older request reached this speaker last, and its messages are dropped.
    pub fn replace(&mut self, ws: &str, id: u64, count: u32) {
        if self
            .latest_batch
            .get(ws)
            .is_some_and(|&latest| id <= latest)
        {
            tracing::debug!(id, "ignoring the replace of an older batch");
            return;
        }
        self.latest_batch.insert(ws.to_string(), id);
        // A follow of another hub's, displaced: its hub stops following.
        self.displace(Some(ws));
        self.clear();
        // Asked for: read now, paused or not.
        self.paused = false;
        self.batch = Some(Batch {
            ws: ws.to_string(),
            id,
            count,
            received: 0,
            started: 0,
            idle: 0,
            follow: None,
            next_n: 0,
            ended: false,
            quiet: 0,
        });
    }

    /// `ws`'s hub follows turn `turn` of `thread` as batch `id` (its first part comes next):
    /// as a `replace` of `id` with no message yet, its messages coming with their parts.
    pub fn follow(&mut self, ws: &str, thread: &str, turn: u64, id: u64) {
        self.replace(ws, id, 0);
        let Some(b) = self.batch.as_mut().filter(|b| b.id == id && b.ws == ws) else {
            return;
        };
        b.follow = Some((thread.to_string(), turn));
        self.followed
            .push_back((ws.to_string(), thread.to_string(), turn));
        while self.followed.len() > FOLLOWED_MAX {
            self.followed.pop_front();
        }
    }

    /// `ws`'s hub says follow `batch` is over: nothing more of it comes. A message of it still
    /// open (a hub never leaves one) ends cut short.
    pub fn follow_end(&mut self, ws: &str, batch: u64) {
        let Some(b) = self
            .batch
            .as_mut()
            .filter(|b| b.id == batch && b.ws == ws && b.follow.is_some() && !b.ended)
        else {
            return;
        };
        b.ended = true;
        self.close_open(|m, _| m.ws == ws && m.batch == Some(batch), true);
    }

    /// Whether a follow of `ws`'s hub is under way (see the module documentation): begun, not
    /// over, or over with some of it still waiting or being said.
    pub fn following(&self, ws: &str) -> bool {
        let Some(b) = self
            .batch
            .as_ref()
            .filter(|b| b.ws == ws && b.follow.is_some())
        else {
            return false;
        };
        !b.ended || self.has_follow_messages(b.id)
    }

    /// Whether text or the cut-short notice of follow `batch` waits or is being said.
    fn has_follow_messages(&self, batch: u64) -> bool {
        let of = |e: &Entry| match e {
            Entry::Msg(m) => m.batch == Some(batch) && m.part.is_some(),
            Entry::Notice { follow, .. } => *follow == Some(batch),
        };
        self.current.as_ref().is_some_and(|c| of(&c.entry)) || self.queue.iter().any(of)
    }

    /// Whether a part of message `n` of follow `batch` would be its first words: the follow's
    /// first message, none of it come yet (its first chunk is cut short: `twr_core::speech::chunk`).
    pub fn part_is_first(&self, ws: &str, batch: u64, n: u32) -> bool {
        if n != 0 {
            return false;
        }
        let here = |m: &Msg| m.ws == ws && m.batch == Some(batch) && m.part == Some(n);
        let queued = self
            .queue
            .iter()
            .any(|e| matches!(e, Entry::Msg(m) if here(m) && !m.chunks.is_empty()));
        let current = self
            .current
            .as_ref()
            .is_some_and(|c| matches!(&c.entry, Entry::Msg(m) if here(m) && !m.chunks.is_empty()));
        !queued && !current
    }

    /// A part of message `n` of follow `batch` of `ws`'s hub: its `chunks` added (the message
    /// begun with its first part, after the follow's others), `end` closes it (`truncated`: cut
    /// short, said so), `drop` ends it now. A part of a follow stopped, replaced or skipped
    /// past is dropped.
    #[allow(clippy::too_many_arguments)]
    pub fn part(
        &mut self,
        ws: &str,
        batch: u64,
        n: u32,
        seq: u64,
        chunks: Vec<String>,
        end: bool,
        truncated: bool,
        drop: bool,
    ) {
        let Some(b) = self
            .batch
            .as_mut()
            .filter(|b| b.id == batch && b.ws == ws && b.follow.is_some() && !b.ended)
        else {
            tracing::debug!(batch, n, "dropping a part of an inactive follow");
            return;
        };
        b.idle = 0;
        b.quiet = 0;
        let here = |m: &Msg| m.ws == ws && m.batch == Some(batch) && m.part == Some(n);
        let current = self.current.as_ref().and_then(|c| match &c.entry {
            Entry::Msg(m) if here(m) => Some(m),
            _ => None,
        });
        let waiting = self
            .queue
            .iter()
            .take(self.batch_queued)
            .enumerate()
            .find_map(|(i, entry)| match entry {
                Entry::Msg(m) if here(m) => Some((i, m)),
                _ => None,
            });
        let existing = current.or(waiting.map(|(_, m)| m));
        if existing.map_or(u64::from(n) < b.next_n, |m| !m.open && !drop) {
            // Already ended, skipped or dropped.
            return;
        }
        let new = existing.is_none();
        let current = current.is_some();
        let waiting = waiting.map(|(i, _)| i);
        let empty_final = end && chunks.is_empty() && !truncated;
        if !(drop || new && empty_final) && self.follow_buffer_full(new, &chunks) {
            self.cut_follow(ws, batch);
            return;
        }
        if current {
            if drop {
                self.current = None;
                self.advance();
                return;
            }
            let c = self.current.as_mut().expect("current");
            let Entry::Msg(m) = &mut c.entry else {
                unreachable!()
            };
            m.seq = seq;
            m.chunks.extend(chunks.iter().cloned());
            if c.lang.is_none() {
                c.lang = twr_core::speech::language(&m.chunks.join(" "));
            }
            c.idle = 0;
            let lang = c.lang;
            c.utterances.extend(chunks);
            c.langs.resize(c.utterances.len(), lang);
            if end {
                m.open = false;
                if truncated {
                    m.truncated = true;
                    c.utterances.push(CUT_SHORT.into());
                    c.langs.push(None);
                }
            }
            if !m.open && c.chunk >= c.utterances.len() {
                self.current = None;
                self.advance();
            }
            return;
        }
        if let Some(i) = waiting {
            let Some(Entry::Msg(m)) = self.queue.get_mut(i) else {
                unreachable!()
            };
            if !drop {
                m.seq = seq;
                m.chunks.extend(chunks);
                if end {
                    m.open = false;
                    m.truncated |= truncated;
                }
            }
            if drop || !m.open {
                self.waiting_idle.remove(&(batch, n));
            } else {
                self.waiting_idle.insert((batch, n), 0);
            }
            if drop || (!m.open && m.chunks.is_empty() && !m.truncated) {
                self.queue.remove(i);
                self.batch_queued -= 1;
            }
            self.advance();
            return;
        }
        // A new message of the follow.
        let b = self.batch.as_mut().expect("active follow");
        b.next_n = u64::from(n) + 1;
        if drop || empty_final {
            self.advance();
            return;
        }
        b.count += 1;
        b.received += 1;
        let thread_turn = b.follow.clone();
        let (thread, turn) = thread_turn.expect("a follow");
        let msg = Msg {
            batch: Some(batch),
            truncated: end && truncated,
            turn: Some(turn),
            open: !end,
            part: Some(n),
            ..Msg::new(ws, &thread, seq, chunks, Origin::Request)
        };
        if msg.open {
            self.waiting_idle.insert((batch, n), 0);
        }
        self.queue.insert(self.batch_queued, Entry::Msg(msg));
        self.batch_queued += 1;
        self.advance();
    }

    /// Whether another part would exceed the limits for the current follow.
    fn follow_buffer_full(&self, new: bool, chunks: &[String]) -> bool {
        let retained = self
            .queue
            .iter()
            .take(self.batch_queued)
            .chain(self.current.iter().map(|c| &c.entry))
            .filter_map(|e| match e {
                Entry::Msg(m) if m.part.is_some() => Some(m),
                _ => None,
            });
        if new && retained.clone().count() >= FOLLOW_BUFFER_MESSAGES {
            return true;
        }
        let bytes: usize = retained
            .flat_map(|m| &m.chunks)
            .chain(chunks)
            .map(String::len)
            .sum();
        bytes > FOLLOW_BUFFER_BYTES
    }

    /// Keeps accepted text in order and puts one notice after it. The hub stops sending
    /// this follow once it receives the state update.
    fn cut_follow(&mut self, ws: &str, batch: u64) {
        self.displace(None);
        self.batch.as_mut().expect("active follow").ended = true;
        self.queue.insert(
            self.batch_queued,
            Entry::Notice {
                ws: ws.to_string(),
                key: None,
                follow: Some(batch),
                text: CUT_SHORT.to_string(),
            },
        );
        self.batch_queued += 1;
        self.close_open(|m, _| m.ws == ws && m.batch == Some(batch), false);
    }

    /// Ends the open messages `which` picks. The backlog limit supplies a single notice
    /// of its own; other callers mark each unfinished message cut short.
    fn close_open(&mut self, which: impl Fn(&Msg, u32) -> bool, truncated: bool) {
        let mut ended_current = false;
        if let Some(c) = self.current.as_mut() {
            if let Entry::Msg(m) = &mut c.entry {
                if m.open && which(m, c.idle) {
                    m.open = false;
                    if truncated {
                        m.truncated = true;
                        c.utterances.push(CUT_SHORT.into());
                        c.langs.resize(c.utterances.len(), None);
                    }
                    ended_current = c.chunk >= c.utterances.len();
                }
            }
        }
        if ended_current {
            self.current = None;
        }
        let mut remaining_batch = self.batch_queued;
        let mut i = 0;
        self.queue.retain_mut(|e| {
            let mut keep = true;
            if let Entry::Msg(m) = e {
                if let (Some(b), Some(n)) = (m.batch, m.part) {
                    let ticks = self.waiting_idle.get(&(b, n)).copied().unwrap_or(0);
                    if m.open && which(m, ticks) {
                        m.open = false;
                        // A never-spoken placeholder can disappear at detach or follow end.
                        // An item timeout still explains a stall during the follow.
                        m.truncated |=
                            truncated && (!m.chunks.is_empty() || ticks >= FOLLOW_IDLE_TICKS);
                        self.waiting_idle.remove(&(b, n));
                    }
                    keep = m.open || !m.chunks.is_empty() || m.truncated;
                }
            }
            if !keep && i < self.batch_queued {
                remaining_batch -= 1;
            }
            i += 1;
            keep
        });
        self.batch_queued = remaining_batch;
        self.advance();
    }

    /// A second went by (the speaker ticks every second; the machine keeps no clock): a batch
    /// still coming whose last message (or `replace`) came [`BATCH_IDLE_TICKS`] ticks ago ends
    /// with what came, so what waits behind it goes on. A hub sends a batch's messages
    /// together; the ones missing are ones this speaker could not read (a newer hub's), which
    /// would otherwise hold live reading forever.
    pub fn tick(&mut self) {
        // Followed messages that stopped getting parts.
        if let Some(c) = self.current.as_mut() {
            if matches!(&c.entry, Entry::Msg(m) if m.open) {
                c.idle += 1;
            }
        }
        for t in self.waiting_idle.values_mut() {
            *t += 1;
        }
        let stale = self.current.as_ref().is_some_and(|c| {
            c.idle >= FOLLOW_IDLE_TICKS && matches!(&c.entry, Entry::Msg(m) if m.open)
        }) || self.waiting_idle.values().any(|t| *t >= FOLLOW_IDLE_TICKS);
        if stale {
            self.close_open(|_, idle| idle >= FOLLOW_IDLE_TICKS, true);
        }
        // A follow whose end never comes stops counting as under way.
        let quiet = self
            .batch
            .as_ref()
            .filter(|b| b.follow.is_some() && !b.ended)
            .is_some_and(|b| !self.has_follow_messages(b.id));
        if let Some(b) = self.batch.as_mut().filter(|b| b.follow.is_some()) {
            if quiet {
                b.quiet += 1;
                if b.quiet >= FOLLOW_GONE_TICKS {
                    tracing::debug!(id = b.id, "a follow's end never came");
                    b.ended = true;
                }
            } else {
                b.quiet = 0;
            }
        }
        let Some(b) = self.batch.as_mut().filter(|b| b.received < b.count) else {
            return;
        };
        b.idle += 1;
        if b.idle >= BATCH_IDLE_TICKS {
            tracing::debug!(
                id = b.id,
                received = b.received,
                count = b.count,
                "a batch's other messages never came"
            );
            b.count = b.received;
            self.advance();
        }
    }

    /// `ws`'s hub went away: a batch of it still coming never will. What came of it is read;
    /// what waited behind it goes on.
    ///
    /// Its live and catch-up messages that haven't started are let go too, without moving
    /// their watermark, and forgotten: they are sent again to whichever speaker of this device
    /// attaches next (this one, or the one that stood by), and said once, by that one. Kept,
    /// both could say them.
    ///
    /// Its announcements waiting go too: no retract of theirs can come now, and none is sent
    /// again.
    ///
    /// Its live switch goes too (an attach sets it again), so a hub gone no longer counts
    /// among the workspaces reading live; and the batch ids it sent, which a restarted hub
    /// numbers from 1 again.
    pub fn detached(&mut self, ws: &str) {
        if let Some(b) = self.batch.as_mut().filter(|b| b.ws == ws) {
            b.count = b.received;
            // A follow of it: nothing more of it comes.
            b.ended = true;
        }
        self.live.remove(ws);
        self.latest_batch.remove(ws);
        self.stopped_follow.remove(ws);
        let mut kept = VecDeque::new();
        let mut kept_batch = 0;
        let mut forget = Vec::new();
        for (i, e) in std::mem::take(&mut self.queue).into_iter().enumerate() {
            match &e {
                Entry::Msg(m) if m.ws == ws && m.origin != Origin::Request => {
                    forget.push((m.thread.clone(), m.seq));
                }
                // Its announcements: no retract can come for them now, and none is sent again.
                Entry::Notice {
                    ws: w,
                    key: Some(_),
                    ..
                } if w == ws => {}
                _ => {
                    if i < self.batch_queued {
                        kept_batch += 1;
                    }
                    kept.push_back(e);
                }
            }
        }
        self.queue = kept;
        self.batch_queued = kept_batch;
        // A follow of it: no more parts can come.
        self.close_open(|m, _| m.ws == ws, true);
        for (thread, seq) in forget {
            // A place held back behind a message let go would let the watermark pass it when
            // the next one is handled: the hub sends them again from the watermark, and they
            // are handled again then.
            if let Some(d) = self.deferred.get_mut(&thread) {
                d.retain(|&p| p < seq);
                if d.is_empty() {
                    self.deferred.remove(&thread);
                }
            }
            let k = (thread, seq);
            self.seen.remove(&k);
            self.seen_order.retain(|o| *o != k);
        }
        self.advance();
    }

    /// Stop now and empty the queue (a batch still coming is dropped too).
    pub fn stop(&mut self) {
        self.clear();
        // Nothing left to resume: what comes next plays.
        self.paused = false;
        self.batch = None;
    }

    /// [`Machine::stop`] the user asked of this speaker itself (`s`, `stop` on its control
    /// input), not its hub: a follow under way whose end has not come is told to its hub
    /// ([`SpeechStateParams::stopped_follow`]), which sends nothing more of it.
    pub fn stop_here(&mut self) {
        self.displace(None);
        self.stop();
    }

    /// [`Machine::stop`] `ws`'s hub asked for: a follow of another hub's under way is told to
    /// that hub, as a stop here is; `ws`'s own knows it stopped its follow.
    pub fn stop_from(&mut self, ws: &str) {
        self.displace(Some(ws));
        self.stop();
    }

    /// The batch is about to be dropped by `by`'s hub (none: by this speaker): a follow whose
    /// end has not come, of another hub than `by`, is recorded for its hub
    /// ([`SpeechStateParams::stopped_follow`]), which then sends nothing more of it. Its own
    /// hub knows it replaced or stopped it.
    fn displace(&mut self, by: Option<&str>) {
        if let Some(b) = self
            .batch
            .as_ref()
            .filter(|b| b.follow.is_some() && !b.ended && by != Some(b.ws.as_str()))
        {
            self.stopped_follow.insert(b.ws.clone(), b.id);
        }
    }

    /// Ends the current entry and drops the queue.
    fn clear(&mut self) {
        self.current = None;
        self.waiting_idle.clear();
        let dropped: Vec<Entry> = self.queue.drain(..).collect();
        for e in &dropped {
            self.handled(e);
        }
        self.batch_queued = 0;
    }

    /// Pause.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Resume.
    pub fn resume(&mut self) {
        self.paused = false;
        self.advance();
    }

    /// Pause, or resume when paused (the `p` key).
    pub fn toggle_pause(&mut self) {
        if self.paused {
            self.resume()
        } else {
            self.pause()
        }
    }

    /// End the current entry and go on with the next.
    pub fn skip(&mut self) {
        if self.current.take().is_some() {
            self.advance();
        }
    }

    /// Live reading on or off for `ws`. Off drops `ws`'s live messages, the current one too.
    pub fn set_live(&mut self, ws: &str, on: bool) {
        self.live.insert(ws.to_string(), on);
        if on {
            return;
        }
        let is_live = |e: &Entry| match e {
            Entry::Msg(m) => m.ws == ws && m.origin != Origin::Request,
            Entry::Notice { ws: w, follow, .. } => w == ws && follow.is_none(),
        };
        if self.current.as_ref().is_some_and(|c| is_live(&c.entry)) {
            self.current = None;
        }
        let mut kept = VecDeque::new();
        let mut kept_batch = 0;
        for (i, e) in std::mem::take(&mut self.queue).into_iter().enumerate() {
            if is_live(&e) {
                self.handled(&e);
            } else {
                if i < self.batch_queued {
                    kept_batch += 1;
                }
                kept.push_back(e);
            }
        }
        self.queue = kept;
        self.batch_queued = kept_batch;
        self.advance();
    }

    /// `count` messages of `thread` (up to `upto`) were said while the speaker was away, too
    /// long ago to send: handled; said so when `ws` reads live.
    pub fn missed(&mut self, ws: &str, thread: &str, count: u64, upto: u64) {
        self.mark(thread, upto);
        if count == 0 || !self.live(ws) {
            return;
        }
        // No `/read N` to offer: that reads the last N, which the catch-up messages after
        // these are among.
        let text = if count == 1 {
            "1 earlier message came while I was disconnected; it's on screen".to_string()
        } else {
            format!("{count} earlier messages came while I was disconnected; they're on screen")
        };
        self.queue.push_back(Entry::Notice {
            ws: ws.to_string(),
            key: None,
            follow: None,
            text,
        });
        self.advance();
    }

    /// `ws`'s hub announces `text` (something needs the user), under `key`: queued when `ws`
    /// reads live, in place of one of the same key still waiting (said where that one would
    /// have been); dropped otherwise, or when it is empty.
    pub fn announce(&mut self, ws: &str, key: &str, text: String) {
        if !self.live(ws) || text.trim().is_empty() {
            return;
        }
        let waiting = self.queue.iter_mut().find_map(|e| match e {
            Entry::Notice {
                ws: w,
                key: Some(k),
                text,
                ..
            } if w == ws && k == key => Some(text),
            _ => None,
        });
        if let Some(t) = waiting {
            *t = text;
            return;
        }
        self.queue.push_back(Entry::Notice {
            ws: ws.to_string(),
            key: Some(key.to_string()),
            follow: None,
            text,
        });
        self.advance();
    }

    /// `ws`'s hub retracts announcement `key`: dropped if it waits; one being said ends as
    /// it would.
    pub fn retract(&mut self, ws: &str, key: &str) {
        self.drop_waiting(
            |e| matches!(e, Entry::Notice { ws: w, key: Some(k), .. } if w == ws && k == key),
        );
    }

    /// Drops the waiting entries `gone` picks (never one of a batch), as handled.
    fn drop_waiting(&mut self, gone: impl Fn(&Entry) -> bool) {
        let mut kept = VecDeque::new();
        let mut kept_batch = 0;
        for (i, e) in std::mem::take(&mut self.queue).into_iter().enumerate() {
            if i >= self.batch_queued && gone(&e) {
                self.handled(&e);
            } else {
                if i < self.batch_queued {
                    kept_batch += 1;
                }
                kept.push_back(e);
            }
        }
        self.queue = kept;
        self.batch_queued = kept_batch;
    }

    /// Use the voice `voice` from the next chunk on.
    pub fn set_voice(&mut self, voice: Option<String>) {
        self.prefs.voice = voice;
    }

    /// Use `voices` (a voice per language) from the next chunk on.
    pub fn set_voices(&mut self, voices: BTreeMap<String, String>) {
        self.prefs.voices = voices;
    }

    /// Speak at `rate` words per minute from the next chunk on.
    pub fn set_rate(&mut self, rate: u32) {
        self.prefs.rate = rate;
    }

    /// The chunk `key` ended: said (`Ok`), or the engine failed (`Err`: an error state, the
    /// queue dropped). A key that is no longer current is ignored.
    pub fn chunk_done(&mut self, key: Key, result: Result<(), String>) {
        if self.current().map(|(k, _)| k) != Some(key) {
            return;
        }
        match result {
            Ok(()) => {
                self.error = None;
                let c = self.current.as_mut().expect("current");
                c.chunk += 1;
                // An open message waits for more of it.
                let open = matches!(&c.entry, Entry::Msg(m) if m.open);
                if c.chunk >= c.utterances.len() && !open {
                    self.current = None;
                    self.advance();
                }
            }
            Err(e) => {
                self.error = Some(e);
                // Nothing more of a follow is said: its hub stops following.
                self.displace(None);
                self.stop();
            }
        }
    }

    /// Starts the next entry when nothing is current and the player isn't paused.
    fn advance(&mut self) {
        if self.current.is_some() || self.paused {
            return;
        }
        // A batch still coming goes first: nothing else starts until its next message is here
        // (or the batch ended: all came, stopped, replaced, or its hub went away).
        if self.batch_queued == 0 && self.batch.as_ref().is_some_and(|b| b.received < b.count) {
            return;
        }
        // A followed message waits for its first words (and its language, see the module
        // documentation).
        if matches!(self.queue.front(), Some(Entry::Msg(m)) if m.open && !self.ready(m)) {
            return;
        }
        let Some(entry) = self.queue.pop_front() else {
            return;
        };
        if let Entry::Msg(Msg {
            batch: Some(b),
            part: Some(n),
            ..
        }) = &entry
        {
            self.waiting_idle.remove(&(*b, *n));
        }
        let in_batch = self.batch_queued > 0;
        if in_batch {
            self.batch_queued -= 1;
        }
        let several_live = self.live.values().filter(|on| **on).count() > 1;
        let mut utterances = Vec::new();
        let mut langs = Vec::new();
        let mut batch = None;
        if in_batch {
            if let Some(b) = &mut self.batch {
                if b.started == 0 && b.count > 1 && b.follow.is_none() {
                    utterances.push(format!("Reading {} messages.", b.count));
                }
                if matches!(entry, Entry::Msg(_)) {
                    b.started += 1;
                    batch = Some((b.started, b.count));
                }
            }
        }
        if several_live {
            utterances.push(format!("{}:", entry.ws()));
        }
        let mut body_start = 0;
        let mut lang = None;
        match &entry {
            Entry::Msg(m) => {
                let secs = estimate_secs(&m.chunks, self.prefs.rate);
                // An open message's length is not known yet.
                if secs > LONG_SECS && !m.open {
                    utterances.push(format!(
                        "long message, about {} minutes.",
                        secs.div_ceil(60)
                    ));
                }
                lang = twr_core::speech::language(&m.chunks.join(" "));
                langs.resize(utterances.len(), None);
                body_start = utterances.len();
                utterances.extend(m.chunks.iter().cloned());
                langs.resize(utterances.len(), lang);
                if m.truncated && !m.open {
                    utterances.push(CUT_SHORT.into());
                }
                if m.origin != Origin::Request {
                    // Handled from its start: a restart mid-message never repeats it.
                    let (thread, seq) = (m.thread.clone(), m.seq);
                    self.mark_as(&thread, seq, true);
                }
            }
            Entry::Notice { text, .. } => utterances.push(text.clone()),
        }
        let play = self.next_play;
        self.next_play += 1;
        langs.resize(utterances.len(), None);
        self.current = Some(Current {
            play,
            entry,
            utterances,
            body_start,
            langs,
            chunk: 0,
            batch,
            lang,
            idle: 0,
        });
    }

    /// Whether an open message may start: it has words, and its language is known, or need
    /// not be (no voice per language), or it has [`LANG_WAIT_CHARS`].
    fn ready(&self, m: &Msg) -> bool {
        if m.chunks.is_empty() {
            return false;
        }
        if self.prefs.voices.is_empty() {
            return true;
        }
        let text = m.chunks.join(" ");
        text.chars().count() >= LANG_WAIT_CHARS || twr_core::speech::language(&text).is_some()
    }

    /// What the speaker reports to `ws`'s hub (`speech.state`): what it plays only when that is
    /// `ws`'s, and `ws`'s queue.
    pub fn state_for(&self, ws: &str) -> SpeechStateParams {
        let current = self.current.as_ref().filter(|c| c.entry.ws() == ws);
        SpeechStateParams {
            playing: current.and_then(|c| match &c.entry {
                Entry::Msg(m) => Some(Playing {
                    thread: m.thread.clone(),
                    seq: m.seq,
                    // An open message waiting for more: at its last chunk.
                    chunk: (c.chunk as u32 + 1).min(c.utterances.len().max(1) as u32),
                    of: c.utterances.len() as u32,
                    // None while an open message waits for more (all of it was said).
                    text: c.utterances.get(c.chunk).cloned(),
                }),
                Entry::Notice { .. } => None,
            }),
            // An announcement being said (`N messages came while…`) is no message to mark, but
            // something is being said: it counts as waiting, so `Ctrl-R` stops it.
            queued: self.queue.iter().filter(|e| e.ws() == ws).count() as u32
                + u32::from(current.is_some_and(|c| matches!(c.entry, Entry::Notice { .. }))),
            batch: current.and_then(|c| c.batch),
            paused: self.paused,
            live: self.live(ws),
            voice: self.prefs.voice.clone(),
            rate: self.prefs.rate,
            error: self.error.clone(),
            following: self.following(ws),
            stopped_follow: self.stopped_follow.get(ws).copied(),
        }
    }
}

/// The chunk being said.
struct Active {
    key: Key,
    future: SpeakFuture,
    /// Paused in place by the engine.
    native_paused: bool,
}

/// A [`Machine`] and an [`Engine`]: the engine says what the machine says is current.
/// After each change to the machine, call [`Player::sync`]; [`Player::next_done`] waits for
/// the chunk being said to end.
pub struct Player {
    /// The state.
    pub machine: Machine,
    engine: Box<dyn Engine>,
    active: Option<Active>,
    /// The chunk the engine was told of last ([`Engine::prepare`]): `(play, chunk)`.
    prepared: Option<(u64, usize)>,
    /// The engine is known to be silent: nothing was said yet, or the last chunk was said to
    /// its end, or the last stop ([`Engine::after_stop`]) confirmed it. False while a chunk is
    /// said, after one failed, and after a stop that could not confirm it. An engine made of
    /// others (`auto`) also says when one it said with before was not confirmed
    /// ([`Engine::unconfirmed`]): a chunk of the other said to its end is no sign of that one.
    quiet: bool,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player")
            .field("machine", &self.machine)
            .field("engine", &self.engine.name())
            .finish_non_exhaustive()
    }
}

impl Player {
    /// Ends what is being said, as quitting does: the chunk's future dropped, then whatever
    /// the engine still has silenced ([`Engine::after_stop`]: `spd-say -C`), also what an
    /// earlier stop could not confirm, or a chunk that failed may have left, on every engine
    /// that may still speak (`auto`: the system's too after a chunk of twr's voices); and in
    /// every case, what the programs of the chunks said or stopped left is waited for until
    /// it is gone ([`Engine::settled`]: a chunk said to its end had its group killed, which
    /// may not be empty yet). `Ok` once the engine is known to be silent (with nothing said
    /// since it last was, no stop is run); an error when that could not be confirmed.
    pub async fn silence(&mut self) -> anyhow::Result<()> {
        self.active = None;
        let stopped = if self.quiet && !self.engine.unconfirmed() {
            Ok(())
        } else {
            self.engine.after_stop().await
        };
        let settled = self.engine.settled().await;
        let r = stopped.and(settled);
        self.quiet = r.is_ok();
        r
    }

    /// A player of `engine` speaking with `prefs`.
    pub fn new(engine: Box<dyn Engine>, prefs: Prefs) -> Player {
        Player {
            machine: Machine::new(prefs),
            engine,
            active: None,
            prepared: None,
            quiet: true,
        }
    }

    /// The engine's name.
    pub fn engine_name(&self) -> &str {
        self.engine.name()
    }

    /// Makes the engine match the machine: stops a chunk that is no longer current (then
    /// silences the engine), pauses or resumes in place where the engine can (else stops the
    /// chunk, to say it again on resume), and starts the current chunk when none is being said.
    pub async fn sync(&mut self) {
        let want = self.machine.current().map(|(k, _)| k);
        let paused = self.machine.paused();
        if let Some(a) = &mut self.active {
            let keep = if Some(a.key) != want {
                false
            } else if paused && !a.native_paused {
                a.native_paused = self.engine.pause();
                a.native_paused
            } else if !paused && a.native_paused {
                a.native_paused = !self.engine.resume();
                !a.native_paused
            } else {
                true
            };
            if !keep {
                self.active = None;
                let r = self.engine.after_stop().await;
                if let Err(e) = &r {
                    tracing::debug!("{e:#}");
                }
                self.quiet = r.is_ok();
            }
        }
        if self.active.is_none() && !paused {
            if let Some((key, text)) = self.machine.current() {
                let prefs = self.machine.current_prefs();
                let future = if self.machine.current.as_ref().is_some_and(Current::is_reply) {
                    self.engine.speak_reply(text, &prefs)
                } else {
                    self.engine.speak(text, &prefs)
                };
                self.quiet = false;
                self.active = Some(Active {
                    key,
                    future,
                    native_paused: false,
                });
            }
        }
        // The next chunk, made while this one plays: also one that came after it started (a
        // followed message's next part).
        if let Some(key) = self.active.as_ref().map(|a| a.key) {
            let next = (key.play, key.chunk + 1);
            if self.prepared != Some(next) {
                if let Some((text, prefs)) = self.machine.upcoming() {
                    self.engine.prepare(text, &prefs);
                    self.prepared = Some(next);
                }
            }
        }
    }

    /// Waits for the chunk being said to end, and tells the machine (then [`Player::sync`]
    /// starts the next). Pending while nothing is said. Cancel-safe: the chunk goes on.
    pub async fn next_done(&mut self) {
        let Some(a) = &mut self.active else {
            return futures::future::pending().await;
        };
        let result = (&mut a.future).await;
        let key = a.key;
        self.active = None;
        // Said to its end: nothing of it is left. One that failed (`spd-say` killed by someone
        // else) may have left speech-dispatcher speaking: a quit silences it.
        self.quiet = result.is_ok();
        self.machine
            .chunk_done(key, result.map_err(|e| format!("{e:#}")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{FakeEngine, FakeEvent};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    fn msg(ws: &str, seq: u64, chunks: &[&str], origin: Origin) -> Msg {
        Msg::new(
            ws,
            "T",
            seq,
            chunks.iter().map(|c| c.to_string()).collect(),
            origin,
        )
    }

    fn live(ws: &str, seq: u64, chunks: &[&str]) -> Msg {
        msg(ws, seq, chunks, Origin::Live)
    }

    fn req(ws: &str, seq: u64, batch: u64, chunks: &[&str]) -> Msg {
        Msg {
            batch: Some(batch),
            ..msg(ws, seq, chunks, Origin::Request)
        }
    }

    /// The machine's effects, a start's and a drop's alike (where it matters, tests check
    /// [`Effect::Started`] themselves).
    fn marks(m: &mut Machine) -> Vec<Effect> {
        m.take_effects()
            .into_iter()
            .map(|e| match e {
                Effect::Started { thread, seq } => Effect::Watermark { thread, seq },
                e => e,
            })
            .collect()
    }

    fn wm(seq: u64) -> Effect {
        Effect::Watermark {
            thread: "T".into(),
            seq,
        }
    }

    /// Says everything the machine has, chunk by chunk; the utterances in order.
    fn drain(m: &mut Machine) -> Vec<String> {
        let mut out = Vec::new();
        while let Some((k, t)) = m.current() {
            out.push(t.to_string());
            m.chunk_done(k, Ok(()));
        }
        out
    }

    #[test]
    fn only_message_bodies_can_request_desktop_audio() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("private", true);
        m.set_live("other", true);
        let mut message = live("private", 3, &["first", "second"]);
        message.truncated = true;
        m.push(message);
        m.announce("other", "review", "needs approval".into());
        let mut body = Vec::new();
        while let Some((k, text)) = m.current() {
            if m.current.as_ref().unwrap().is_reply() {
                body.push(text.to_owned());
            }
            m.chunk_done(k, Ok(()));
        }
        assert_eq!(body, ["first", "second"]);
    }

    #[test]
    fn messages_are_said_in_order_and_move_the_watermark_as_they_start() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.push(live("w", 3, &["a1", "a2"]));
        assert_eq!(marks(&mut m), vec![wm(3)]);
        m.push(live("w", 5, &["b"]));
        assert_eq!(marks(&mut m), vec![], "queued, not started");
        assert_eq!(m.queued(), 1);
        assert_eq!(drain(&mut m), vec!["a1", "a2", "b"]);
        assert_eq!(marks(&mut m), vec![wm(5)]);
        assert!(!m.busy());
    }

    /// A place handled that the watermark could not reach yet (a message waited before it) is
    /// reached once that message starts: a restart then doesn't say it again.
    #[test]
    fn a_place_held_back_is_reached_later() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.pause();
        m.replace("w", 1, 1);
        let mut req = live("w", 7, &["seven"]);
        req.origin = Origin::Request;
        req.batch = Some(1);
        m.push(req);
        m.push(live("w", 5, &["five"]));
        marks(&mut m);
        // The live copy of 7 comes after 5, which waits: held back at 4.
        m.push(live("w", 7, &["seven"]));
        assert_eq!(marks(&mut m), vec![wm(4)]);
        m.resume();
        assert_eq!(drain(&mut m), vec!["seven", "five"]);
        // 5 started: the watermark reaches 7.
        assert!(marks(&mut m).contains(&wm(7)));
    }

    /// A hub gone lets go of its waiting messages and of the places held back behind them:
    /// when they come again, the watermark doesn't pass one not yet read.
    #[test]
    fn a_hub_gone_drops_the_places_held_back() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.push(live("w", 3, &["three"]));
        m.push(live("w", 5, &["five"]));
        m.push(live("w", 6, &["six"]));
        m.push(live("w", 7, &[]));
        marks(&mut m);
        m.detached("w");
        m.set_live("w", true);
        assert_eq!(drain(&mut m), vec!["three"]);
        // 5 comes again (6 not yet): the watermark goes no further than 5.
        m.push(live("w", 5, &["five"]));
        let marks = marks(&mut m);
        assert!(!marks.contains(&wm(7)), "{marks:?}");
        assert!(marks.contains(&wm(5)), "{marks:?}");
    }

    /// A message asked for, then coming live (the feed behind the request): read once.
    #[test]
    fn a_message_asked_for_is_not_read_again_live() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.replace("w", 1, 1);
        let mut req = live("w", 7, &["it"]);
        req.origin = Origin::Request;
        req.batch = Some(1);
        m.push(req);
        marks(&mut m);
        m.push(live("w", 7, &["it"]));
        assert_eq!(drain(&mut m), vec!["it"]);
        // The live copy, dropped, still moves the watermark (a restart doesn't say it).
        assert_eq!(marks(&mut m), vec![wm(7)]);
        // Asked for again: read again.
        m.replace("w", 2, 1);
        let mut req = live("w", 7, &["it"]);
        req.origin = Origin::Request;
        req.batch = Some(2);
        m.push(req);
        assert_eq!(drain(&mut m), vec!["it"]);
    }

    /// Stopping, or asking for messages, ends a pause: what comes next plays.
    #[test]
    fn stop_and_a_request_end_a_pause() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.pause();
        m.stop();
        m.push(live("w", 3, &["a"]));
        assert_eq!(drain(&mut m), vec!["a"]);
        m.pause();
        m.replace("w", 1, 1);
        let mut req = live("w", 2, &["asked"]);
        req.origin = Origin::Request;
        req.batch = Some(1);
        m.push(req);
        assert_eq!(drain(&mut m), vec!["asked"]);
    }

    /// A hub gone: its messages not yet started go, their watermark unmoved, and are taken
    /// again when it sends them again; the one being said goes on.
    #[test]
    fn a_hub_gone_lets_its_waiting_messages_go() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.push(live("w", 3, &["a"]));
        m.push(live("w", 4, &["b"]));
        m.push(live("w", 5, &["c"]));
        assert_eq!(marks(&mut m), vec![wm(3)]);
        m.detached("w");
        assert_eq!(marks(&mut m), vec![], "no watermark for what was let go");
        assert_eq!(m.queued(), 0);
        // Attached again: its live switch comes with the attach.
        m.set_live("w", true);
        m.push(live("w", 4, &["b"]));
        assert_eq!(drain(&mut m), vec!["a", "b"]);
    }

    /// More than the de-duplication memory holds can wait (paused); a message sent again then
    /// is still known while it waits, and an announcement being said counts as waiting.
    #[test]
    fn what_waits_is_never_queued_twice() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.pause();
        for seq in 1..=(SEEN_MAX as u64 + 10) {
            m.push(live("w", seq, &["x"]));
        }
        let queued = m.queued();
        m.push(live("w", 1, &["x"]));
        assert_eq!(
            m.queued(),
            queued,
            "the first one, forgotten by the memory, still waits"
        );
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.missed("w", "T", 3, 9);
        assert_eq!(m.state_for("w").queued, 1, "the announcement is being said");
    }

    /// While a batch is still coming, a live message (of another workspace, or after the
    /// batch's first message was read) waits behind it; the batch's hub going away lets it go.
    #[test]
    fn a_batch_still_coming_goes_before_live_messages() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("b", true);
        m.replace("a", 1, 2);
        m.push(live("b", 9, &["live"]));
        assert_eq!(m.current(), None, "nothing starts before the batch");
        let mut req = live("a", 3, &["first"]);
        req.origin = Origin::Request;
        req.batch = Some(1);
        m.push(req);
        let step = |m: &mut Machine| {
            let (k, t) = m.current()?;
            let t = t.to_string();
            m.chunk_done(k, Ok(()));
            Some(t)
        };
        assert_eq!(step(&mut m).as_deref(), Some("Reading 2 messages."));
        assert_eq!(step(&mut m).as_deref(), Some("first"));
        // The batch's second message hasn't come: the live one still waits.
        assert_eq!(m.current(), None);
        m.detached("a");
        assert_eq!(drain(&mut m), vec!["live"]);

        // The batch's last message has nothing to say: what waits goes on at once.
        let mut m = Machine::new(Prefs::default());
        m.set_live("b", true);
        m.replace("a", 2, 1);
        m.push(live("b", 9, &["live"]));
        assert_eq!(m.current(), None);
        let mut empty = live("a", 3, &[]);
        empty.origin = Origin::Request;
        empty.batch = Some(2);
        m.push(empty);
        assert_eq!(drain(&mut m), vec!["live"]);
    }

    /// A message with nothing to say, behind one still waiting, moves the watermark only to
    /// just before the waiting one: a restart then reads the waiting one, never skips it.
    #[test]
    fn the_watermark_never_passes_a_waiting_message() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.push(live("w", 3, &["a"]));
        assert_eq!(marks(&mut m), vec![wm(3)]);
        m.push(live("w", 5, &["b"]));
        m.push(live("w", 7, &[]));
        assert_eq!(marks(&mut m), vec![wm(4)], "capped below the waiting 5");
        assert_eq!(drain(&mut m), vec!["a", "b"]);
        // 5 started: the watermark reaches the 7 held back (handled: nothing to say).
        assert_eq!(marks(&mut m), vec![wm(7)]);
    }

    #[test]
    fn live_off_drops_without_speaking_and_moves_the_watermark() {
        let mut m = Machine::new(Prefs::default());
        m.push(live("w", 3, &["a"]));
        assert!(m.current().is_none());
        assert_eq!(marks(&mut m), vec![wm(3)]);
        m.set_live("w", true);
        m.push(live("w", 4, &["b"]));
        m.push(live("w", 5, &["c"]));
        marks(&mut m);
        m.set_live("w", false);
        assert!(!m.busy());
        assert_eq!(marks(&mut m), vec![wm(5)]);
    }

    #[test]
    fn a_message_seen_before_is_dropped_but_a_request_is_not() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.push(live("w", 3, &["a"]));
        m.push(live("w", 3, &["a"]));
        assert_eq!(m.queued(), 0);
        assert_eq!(drain(&mut m), vec!["a"]);
        m.push(Msg {
            origin: Origin::Catchup,
            ..live("w", 3, &["a"])
        });
        assert!(!m.busy());
        m.replace("w", 1, 1);
        m.push(req("w", 3, 1, &["a"]));
        assert_eq!(drain(&mut m), vec!["a"]);
    }

    #[test]
    fn replace_stops_empties_and_reads_the_batch_before_later_live_messages() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.push(live("w", 1, &["old1", "old1b"]));
        m.push(live("w", 2, &["old2"]));
        let (k, _) = m.current().unwrap();
        m.chunk_done(k, Ok(()));
        marks(&mut m);
        m.replace("w", 7, 2);
        assert!(m.current().is_none());
        // The dropped queued message counts as handled.
        assert_eq!(marks(&mut m), vec![wm(2)]);
        m.push(req("w", 10, 7, &["r1"]));
        m.push(live("w", 12, &["new"]));
        m.push(req("w", 11, 7, &["r2"]));
        assert_eq!(m.state_for("w").batch, Some((1, 2)));
        assert_eq!(
            drain(&mut m),
            vec!["Reading 2 messages.", "r1", "r2", "new"]
        );
    }

    #[test]
    fn only_the_latest_batch_counts() {
        let mut m = Machine::new(Prefs::default());
        m.replace("w", 1, 2);
        m.push(req("w", 10, 1, &["one-a"]));
        m.replace("w", 2, 1);
        m.push(req("w", 11, 1, &["one-b"]));
        m.push(req("w", 20, 2, &["two"]));
        m.push(req("w", 21, 2, &["two-extra"]));
        m.push(req("x", 30, 2, &["other ws"]));
        m.push(Msg {
            batch: None,
            ..req("w", 40, 0, &["no batch"])
        });
        assert_eq!(drain(&mut m), vec!["two"]);
    }

    #[test]
    fn stop_skip_and_an_engine_error() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.push(live("w", 1, &["a1", "a2"]));
        m.push(live("w", 2, &["b"]));
        m.push(live("w", 3, &["c"]));
        m.skip();
        assert_eq!(m.current().unwrap().1, "b");
        marks(&mut m);
        m.stop();
        assert!(!m.busy());
        assert_eq!(marks(&mut m), vec![wm(3)]);
        m.push(live("w", 4, &["d"]));
        m.push(live("w", 5, &["e"]));
        let (k, _) = m.current().unwrap();
        m.chunk_done(k, Err("spd-say not found".into()));
        assert!(!m.busy());
        assert_eq!(m.error(), Some("spd-say not found"));
        assert_eq!(m.state_for("w").error.as_deref(), Some("spd-say not found"));
        m.push(live("w", 6, &["f"]));
        drain(&mut m);
        assert_eq!(m.error(), None);
    }

    #[test]
    fn prefaces() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("a", true);
        let long: Vec<String> = (0..10).map(|_| "word ".repeat(40)).collect();
        let long: Vec<&str> = long.iter().map(String::as_str).collect();
        m.push(Msg {
            truncated: true,
            ..live("a", 1, &long)
        });
        let said = drain(&mut m);
        assert_eq!(said[0], "long message, about 3 minutes.");
        assert_eq!(
            said.last().unwrap(),
            "message cut short; the rest is on screen."
        );
        // Two workspaces live: each message names its own.
        m.set_live("b", true);
        m.push(live("b", 2, &["hi"]));
        assert_eq!(drain(&mut m), vec!["b:", "hi"]);
        // A batch of one: no count.
        m.set_live("b", false);
        m.replace("a", 1, 1);
        m.push(req("a", 1, 1, &["again"]));
        assert_eq!(drain(&mut m), vec!["again"]);
    }

    #[test]
    fn missed_is_said_only_with_live_on_and_moves_the_watermark() {
        let mut m = Machine::new(Prefs::default());
        m.missed("w", "T", 4, 40);
        assert!(!m.busy());
        assert_eq!(marks(&mut m), vec![wm(40)]);
        m.set_live("w", true);
        m.missed("w", "T", 4, 44);
        assert_eq!(
            drain(&mut m),
            vec!["4 earlier messages came while I was disconnected; they're on screen"]
        );
        assert_eq!(marks(&mut m), vec![wm(44)]);
    }

    /// An announcement is said only while its workspace reads live, after what waits, with
    /// the workspace's name when several read live; it moves no watermark, and live going off
    /// lets it go.
    #[test]
    fn announcements_are_said_when_live() {
        let mut m = Machine::new(Prefs::default());
        m.announce("w", "api", "api needs your permission".into());
        assert!(!m.busy(), "live off: not queued");
        m.set_live("w", true);
        m.push(live("w", 3, &["a message"]));
        m.announce("w", "api", "api needs your permission".into());
        assert_eq!(m.queued(), 1);
        assert_eq!(m.state_for("w").queued, 1);
        assert_eq!(
            drain(&mut m),
            vec!["a message", "api needs your permission"]
        );
        assert_eq!(marks(&mut m), vec![wm(3)], "the message's only");
        // Two workspaces live: named, as messages are.
        m.set_live("x", true);
        m.announce("x", "docs", "docs has a question".into());
        assert_eq!(drain(&mut m), vec!["x:", "docs has a question"]);
        // Live off drops one waiting, and the one being said.
        m.push(live("w", 4, &["first"]));
        m.announce("x", "docs", "docs has a question".into());
        m.set_live("x", false);
        assert_eq!(drain(&mut m), vec!["w:", "first"], "named as it started");
        m.announce("w", "api", "api is stalled".into());
        assert!(m.current().is_some());
        m.set_live("w", false);
        assert!(!m.busy());
        // Nothing to say is nothing queued.
        m.set_live("w", true);
        m.announce("w", "api", "  ".into());
        assert!(!m.busy());
    }

    /// One waiting is replaced by the next of its key (in its place), and a retract drops it;
    /// one being said is left to end. Stop, skip and pause act on announcements as on any
    /// entry; a hub gone takes its waiting ones.
    #[test]
    fn announcements_are_replaced_retracted_stopped_and_skipped() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.push(live("w", 1, &["one", "two"]));
        m.announce("w", "api", "api needs your permission".into());
        m.announce("w", "web", "web failed".into());
        m.announce("w", "api", "api has a question".into());
        assert_eq!(m.queued(), 2, "api's replaced");
        m.retract("w", "web");
        // Another workspace's key is another announcement.
        m.retract("x", "api");
        assert_eq!(drain(&mut m), vec!["one", "two", "api has a question"]);
        // Being said: a retract leaves it.
        m.announce("w", "api", "api is stalled".into());
        m.retract("w", "api");
        assert_eq!(drain(&mut m), vec!["api is stalled"]);
        // Skip ends it and goes on; stop empties the queue of them.
        m.announce("w", "a", "a failed".into());
        m.announce("w", "b", "b failed".into());
        m.skip();
        assert_eq!(drain(&mut m), vec!["b failed"]);
        m.announce("w", "a", "a failed".into());
        m.announce("w", "b", "b failed".into());
        m.stop();
        assert!(!m.busy());
        // Paused: it waits, and is said on resume.
        m.pause();
        m.announce("w", "a", "a failed".into());
        assert_eq!(m.current(), None);
        m.resume();
        assert_eq!(drain(&mut m), vec!["a failed"]);
        // A hub gone: its waiting ones go, another's stay.
        m.set_live("x", true);
        marks(&mut m);
        m.push(live("w", 2, &["long"]));
        m.announce("w", "a", "a failed".into());
        m.announce("x", "b", "b failed".into());
        m.detached("w");
        assert_eq!(drain(&mut m), vec!["w:", "long", "b failed"]);
        assert_eq!(marks(&mut m), vec![wm(2)], "the message's only");
    }

    #[test]
    fn state_names_only_the_workspace_it_plays_for() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("a", true);
        m.set_live("b", true);
        m.push(live("a", 1, &["x", "y"]));
        m.push(Msg {
            thread: "U".into(),
            ..live("b", 2, &["z"])
        });
        let a = m.state_for("a");
        assert_eq!(
            a.playing,
            Some(Playing {
                thread: "T".into(),
                seq: 1,
                chunk: 1,
                of: 3,
                // Its first utterance: the workspace's name, as several are read.
                text: Some("a:".into()),
            })
        );
        assert_eq!(a.queued, 0);
        let b = m.state_for("b");
        assert_eq!((b.playing, b.queued, b.live), (None, 1, true));
    }

    /// A batch some of whose messages never come (a newer hub's, which this speaker can't
    /// read) holds what waits behind it for [`BATCH_IDLE_TICKS`] ticks without a message of
    /// it, then ends with what came.
    #[test]
    fn a_batch_whose_messages_stop_coming_ends_after_idle_ticks() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.replace("w", 1, 3);
        m.push(live("w", 9, &["live"]));
        for _ in 0..BATCH_IDLE_TICKS - 1 {
            m.tick();
        }
        assert_eq!(m.current(), None, "still waiting for the batch");
        // A message of it starts the count again.
        m.push(req("w", 10, 1, &["first"]));
        assert_eq!(m.state_for("w").batch, Some((1, 3)));
        assert_eq!(drain(&mut m), vec!["Reading 3 messages.", "first"]);
        for _ in 0..BATCH_IDLE_TICKS - 1 {
            m.tick();
        }
        assert_eq!(
            m.current(),
            None,
            "the second hasn't come, nor a tick too many"
        );
        m.tick();
        assert_eq!(drain(&mut m), vec!["live"]);
        // Ended: a late message of it is dropped, and ticks do nothing more.
        m.push(req("w", 11, 1, &["late"]));
        m.tick();
        assert!(!m.busy());
    }

    /// Two requests reaching the speaker the other way round: the newer batch (the higher id)
    /// is read, the older one's replace and messages are dropped; a hub attached again (a
    /// restarted one numbers from 1) is heard again.
    #[test]
    fn an_older_batch_coming_last_is_ignored() {
        let mut m = Machine::new(Prefs::default());
        m.replace("w", 2, 1);
        m.replace("w", 1, 1);
        m.push(req("w", 10, 1, &["older"]));
        m.push(req("w", 20, 2, &["newer"]));
        assert_eq!(drain(&mut m), vec!["newer"]);
        // Another workspace's hub numbers its own.
        m.replace("x", 1, 1);
        m.push(req("x", 30, 1, &["other hub"]));
        assert_eq!(drain(&mut m), vec!["other hub"]);
        m.detached("w");
        m.replace("w", 1, 1);
        m.push(req("w", 40, 1, &["after a restart"]));
        assert_eq!(drain(&mut m), vec!["after a restart"]);
    }

    /// A hub gone no longer counts among the workspaces reading live: messages of the one left
    /// aren't prefaced with its name.
    #[test]
    fn a_hub_gone_no_longer_counts_as_reading_live() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("a", true);
        m.set_live("b", true);
        m.push(live("a", 1, &["hi"]));
        assert_eq!(drain(&mut m), vec!["a:", "hi"]);
        m.detached("b");
        assert!(!m.live("b"));
        m.push(live("a", 2, &["again"]));
        assert_eq!(drain(&mut m), vec!["again"]);
    }

    fn chunks(c: &[&str]) -> Vec<String> {
        c.iter().map(|c| c.to_string()).collect()
    }

    /// A part of message `n` of follow 5 of `w`.
    fn part(m: &mut Machine, n: u32, c: &[&str], end: bool) {
        m.part("w", 5, n, 10 + n as u64, chunks(c), end, false, false);
    }

    /// Says what the machine has now, chunk by chunk (an open message waits after it).
    fn say_now(m: &mut Machine) -> Vec<String> {
        drain(m)
    }

    /// A followed message is said as its parts come, waits once it said what came, and ends
    /// with its last; the follow's next message follows; the live copy of the turn's text is
    /// not read again, and no watermark moves.
    #[test]
    fn a_follow_is_said_as_it_comes() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.push(live("w", 3, &["before"]));
        marks(&mut m);
        m.follow("w", "T", 2, 5);
        assert!(m.current().is_none(), "stopped: nothing to say yet");
        assert_eq!(marks(&mut m), vec![]);
        part(&mut m, 0, &["One."], false);
        assert_eq!(say_now(&mut m), vec!["One."]);
        assert!(m.busy(), "waits for more");
        assert!(m.state_for("w").playing.is_some(), "still reading it");
        part(&mut m, 0, &["Two.", "Three."], false);
        // A live message meanwhile waits behind the follow.
        m.push(live("w", 4, &["live after"]));
        assert_eq!(say_now(&mut m), vec!["Two.", "Three."]);
        part(&mut m, 0, &[], true);
        // Its turn's text, live: read already.
        m.push(Msg {
            turn: Some(2),
            ..live("w", 12, &["One. Two. Three."])
        });
        // The follow's next message is not here yet: what waited behind it goes on, and it
        // comes after.
        part(&mut m, 1, &["Second message."], true);
        assert_eq!(say_now(&mut m), vec!["live after", "Second message."]);
        assert!(!m.busy());
        assert!(
            marks(&mut m).iter().all(|e| *e != wm(10) && *e != wm(11)),
            "a follow moves no watermark"
        );
    }

    /// A follow displaced by another hub (its request, its follow, its stop) or by an engine
    /// failure is told to its own hub (`stopped_follow`), as a stop on the speaker is; its own
    /// hub's request or stop, which it knows of, is not.
    #[test]
    fn a_follow_displaced_by_another_hub_is_told_to_its_hub() {
        let stopped = |m: &Machine, ws: &str| m.state_for(ws).stopped_follow;
        // Another hub's request.
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["a1", "a2"], false);
        m.replace("b", 1, 1);
        assert_eq!((stopped(&m, "w"), stopped(&m, "b")), (Some(5), None));
        assert!(!m.following("w"));
        // Another hub's follow, then its stop.
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        m.follow("b", "U", 1, 1);
        assert_eq!(stopped(&m, "w"), Some(5));
        m.stop_from("w");
        assert_eq!(stopped(&m, "b"), Some(1), "a's stop ended b's follow");
        // Its own hub's request or stop: not told.
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        m.replace("w", 6, 1);
        m.follow("w", "T", 3, 7);
        m.stop_from("w");
        assert_eq!(stopped(&m, "w"), None);
        // One whose end came: nothing to tell.
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["a1"], true);
        m.follow_end("w", 5);
        m.replace("b", 1, 1);
        assert_eq!(stopped(&m, "w"), None);
        // An engine failure.
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["a1"], false);
        let (key, _) = m.current().unwrap();
        m.chunk_done(key, Err("broken".into()));
        assert_eq!(stopped(&m, "w"), Some(5));
    }

    /// Stop drops the follow's later parts; skip ends its message (later parts of it are
    /// dropped) and goes on with the next; a message taken back ends at once.
    #[test]
    fn stop_skip_and_drop_act_on_a_follow() {
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["a1", "a2"], false);
        m.stop();
        part(&mut m, 0, &["a3"], true);
        part(&mut m, 1, &["b"], true);
        assert!(!m.busy(), "stopped: nothing more of it");

        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["a1", "a2"], false);
        assert_eq!(m.current().unwrap().1, "a1");
        m.skip();
        part(&mut m, 0, &["a3"], true);
        part(&mut m, 1, &["b"], true);
        assert_eq!(say_now(&mut m), vec!["b"]);

        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["a1", "a2"], false);
        m.part("w", 5, 0, 10, vec![], true, false, true);
        assert!(!m.busy(), "taken back: what was not said is dropped");

        // A part of an older follow, after a newer one: dropped.
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        m.follow("w", "T", 3, 6);
        part(&mut m, 0, &["old"], true);
        m.part("w", 6, 0, 20, chunks(&["new"]), true, false, false);
        assert_eq!(say_now(&mut m), vec!["new"]);
    }

    /// With a voice per language, a followed message starts once its language is known (or it
    /// is long enough, or ended): it is said in one voice from its first words.
    #[test]
    fn a_follow_starts_in_its_language() {
        let mut prefs = Prefs::default();
        prefs.voices.insert("es".into(), "kokoro/em_santa".into());
        let mut m = Machine::new(prefs);
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["Listo."], false);
        assert!(m.current().is_none(), "too short to tell");
        part(
            &mut m,
            0,
            &["Ya revisé el módulo y pasan las pruebas."],
            false,
        );
        assert_eq!(m.current().unwrap().1, "Listo.");
        assert_eq!(m.current_prefs().voice.as_deref(), Some("kokoro/em_santa"));
        let (k, _) = m.current().unwrap();
        m.chunk_done(k, Ok(()));
        assert_eq!(m.current_prefs().voice.as_deref(), Some("kokoro/em_santa"));
        // Ended before its language was known: said anyway.
        let mut prefs = Prefs::default();
        prefs.voices.insert("es".into(), "kokoro/em_santa".into());
        let mut m = Machine::new(prefs);
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["Ok."], false);
        assert!(m.current().is_none());
        part(&mut m, 0, &[], true);
        assert_eq!(say_now(&mut m), vec!["Ok."]);
    }

    #[test]
    fn a_current_follow_ends_in_its_language_then_uses_the_default_for_the_notice() {
        let mut prefs = Prefs {
            voice: Some("default-voice".into()),
            ..Default::default()
        };
        prefs.voices.insert("es".into(), "spanish-voice".into());
        let mut m = Machine::new(prefs);
        m.follow("w", "T", 2, 5);
        part(
            &mut m,
            0,
            &["Ya revisé el módulo y pasan las pruebas."],
            false,
        );
        assert_eq!(
            say_now(&mut m),
            ["Ya revisé el módulo y pasan las pruebas."]
        );

        m.part(
            "w",
            5,
            0,
            20,
            chunks(&["Y eso es todo."]),
            true,
            true,
            false,
        );
        let (key, text) = m.current().unwrap();
        assert_eq!(text, "Y eso es todo.");
        assert_eq!(m.current_prefs().voice.as_deref(), Some("spanish-voice"));
        m.chunk_done(key, Ok(()));
        assert_eq!(m.current().unwrap().1, CUT_SHORT);
        assert_eq!(m.current_prefs().voice.as_deref(), Some("default-voice"));
    }

    #[test]
    fn a_truncated_batch_message_still_announces_the_cut_if_it_has_no_words() {
        let mut m = Machine::new(Prefs::default());
        m.replace("w", 5, 1);
        m.push(Msg {
            batch: Some(5),
            truncated: true,
            ..Msg::new("w", "T", 20, Vec::new(), Origin::Request)
        });
        assert_eq!(say_now(&mut m), [CUT_SHORT]);
    }

    #[test]
    fn an_empty_follow_placeholder_is_dropped_when_the_follow_ends() {
        for detach in [false, true] {
            let mut m = Machine::new(Prefs::default());
            m.follow("w", "T", 2, 5);
            part(&mut m, 0, &[], false);
            part(&mut m, 1, &["Other answer."], false);
            assert!(m.current().is_none());
            if detach {
                m.detached("w");
            } else {
                m.follow_end("w", 5);
            }
            assert_eq!(say_now(&mut m), ["Other answer.", CUT_SHORT]);
            assert!(m.waiting_idle.is_empty());
        }
    }

    #[test]
    fn waiting_for_the_first_part_does_not_start_an_item_timeout() {
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        for _ in 0..=FOLLOW_IDLE_TICKS {
            m.tick();
        }
        assert!(m.following("w"));
        assert!(say_now(&mut m).is_empty());
        part(&mut m, 0, &["The whole answer."], true);
        m.follow_end("w", 5);
        assert_eq!(say_now(&mut m), ["The whole answer."]);
    }

    #[test]
    fn a_paused_follow_stops_at_its_message_limit() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["Prefix."], false);
        assert_eq!(say_now(&mut m), ["Prefix."]);
        m.pause();
        m.push(live("w", 9, &["Live after."]));
        let accepted: Vec<_> = (1..FOLLOW_BUFFER_MESSAGES)
            .map(|n| format!("Message {n}."))
            .collect();
        for (i, text) in accepted.iter().enumerate() {
            part(&mut m, (i + 1) as u32, &[text], true);
        }
        assert_eq!(m.state_for("w").stopped_follow, None);
        // A burst of finals can arrive before the hub hears we stopped.
        for n in FOLLOW_BUFFER_MESSAGES..8192 {
            part(&mut m, n as u32, &["Rejected."], true);
        }
        part(&mut m, 0, &["Late suffix."], true);
        m.follow_end("w", 5);
        assert_eq!(m.queued(), FOLLOW_BUFFER_MESSAGES + 1);
        assert_eq!(m.state_for("w").stopped_follow, Some(5));
        assert!(m.following("w"), "the accepted text is still waiting");
        assert!(m.waiting_idle.is_empty());
        m.resume();
        let mut expected = accepted;
        expected.extend([CUT_SHORT.to_string(), "Live after.".to_string()]);
        assert_eq!(say_now(&mut m), expected);
        assert!(!m.following("w"));
    }

    #[test]
    fn follow_byte_limit_counts_current_and_queued_parts() {
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        let quarter = "é".repeat(FOLLOW_BUFFER_BYTES / 8);
        part(&mut m, 0, &[&quarter], false);
        assert_eq!(say_now(&mut m), [quarter.as_str()]);
        for n in 1..=3 {
            part(&mut m, n, &[&quarter], false);
        }
        assert_eq!(m.state_for("w").stopped_follow, None);
        // The current message retains its prefix, even after that prefix was spoken.
        part(&mut m, 2, &["x"], false);
        part(&mut m, 0, &["Late suffix."], true);
        assert_eq!(m.state_for("w").stopped_follow, Some(5));
        assert!(m.waiting_idle.is_empty());
        let accepted = vec![quarter.as_str(); 3];
        for text in accepted {
            let (key, current) = m.current().unwrap();
            assert_eq!(current, text);
            m.chunk_done(key, Ok(()));
        }
        assert!(m.following("w"), "the notice still belongs to the follow");
        assert_eq!(say_now(&mut m), [CUT_SHORT]);
        assert!(!m.following("w"));

        m.follow("w", "T", 3, 6);
        let oversized = "x".repeat(FOLLOW_BUFFER_BYTES + 1);
        m.part("w", 6, 0, 20, vec![oversized], true, false, false);
        assert_eq!(m.state_for("w").stopped_follow, Some(6));
        assert_eq!(say_now(&mut m), [CUT_SHORT]);
        assert!(!m.following("w"));
    }

    #[test]
    fn an_idle_item_ends_with_a_notice_before_an_interleaved_item() {
        for prefix in [&["A prefix."][..], &[]] {
            let mut m = Machine::new(Prefs::default());
            m.follow("w", "T", 2, 5);
            part(&mut m, 0, prefix, false);
            assert_eq!(say_now(&mut m), prefix);
            part(&mut m, 1, &["B prefix."], false);
            for _ in 0..FOLLOW_IDLE_TICKS {
                // B keeps receiving parts while A is idle.
                part(&mut m, 1, &[], false);
                m.tick();
            }
            assert!(m.following("w"));
            part(&mut m, 0, &["Late A suffix."], true);
            assert_eq!(say_now(&mut m), [CUT_SHORT, "B prefix."]);
            part(&mut m, 1, &["B suffix."], true);
            m.follow_end("w", 5);
            assert_eq!(say_now(&mut m), ["B suffix."]);
            assert!(!m.following("w"));
            assert!(m.waiting_idle.is_empty());
        }
    }

    /// A followed message whose parts stop coming, or whose hub went away, ends cut short.
    #[test]
    fn a_follow_that_stops_coming_ends_cut_short() {
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["a"], false);
        assert_eq!(say_now(&mut m), vec!["a"]);
        for _ in 0..FOLLOW_IDLE_TICKS - 1 {
            m.tick();
        }
        assert!(m.busy());
        m.tick();
        assert_eq!(say_now(&mut m), vec![CUT_SHORT]);
        assert!(!m.busy());

        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        part(&mut m, 0, &["a"], false);
        assert_eq!(say_now(&mut m), vec!["a"]);
        m.detached("w");
        assert_eq!(say_now(&mut m), vec![CUT_SHORT]);
        assert!(!m.busy());
    }

    /// A follow is under way from its `follow` to its end and the last of it said: also
    /// between two of its messages, while nothing plays (a Codex answer split by a tool call).
    /// A stop, another request, its hub going away, or nothing of it for long ends it.
    #[test]
    fn a_follow_is_under_way_until_it_ends_and_was_said() {
        let mut m = Machine::new(Prefs::default());
        assert!(!m.following("w"));
        m.follow("w", "T", 2, 5);
        assert!(m.following("w"), "from its start, before its first words");
        assert!(m.state_for("w").following);
        assert!(!m.state_for("other").following, "only to its own hub");
        part(&mut m, 0, &["One."], true);
        assert_eq!(say_now(&mut m), vec!["One."]);
        // Message 0 said, message 1 not here yet: nothing plays, the follow goes on.
        assert!(m.state_for("w").playing.is_none());
        assert!(m.following("w"));
        part(&mut m, 1, &["Two."], true);
        m.follow_end("w", 5);
        assert!(m.following("w"), "ended, its last message still to say");
        assert_eq!(say_now(&mut m), vec!["Two."]);
        assert!(!m.following("w"), "ended and said");
        assert!(!m.state_for("w").following);
        // Another follow's end changes nothing.
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        m.follow_end("w", 4);
        m.follow_end("x", 5);
        assert!(m.following("w"));
        // A message still open at the end is cut short (a hub never leaves one).
        part(&mut m, 0, &["a"], false);
        assert_eq!(say_now(&mut m), vec!["a"]);
        m.follow_end("w", 5);
        assert_eq!(say_now(&mut m), vec![CUT_SHORT]);
        assert!(!m.following("w"));
        // Stopped, replaced, its hub gone.
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        m.stop();
        assert!(!m.following("w"));
        m.follow("w", "T", 3, 6);
        m.replace("w", 7, 1);
        assert!(!m.following("w"));
        m.follow("w", "T", 4, 8);
        m.detached("w");
        assert!(!m.following("w"));
        // A follow whose end never comes, nothing of it for long.
        let mut m = Machine::new(Prefs::default());
        m.follow("w", "T", 2, 5);
        for _ in 0..FOLLOW_GONE_TICKS - 1 {
            m.tick();
        }
        assert!(m.following("w"));
        part(&mut m, 0, &["late"], true);
        assert_eq!(say_now(&mut m), vec!["late"]);
        for _ in 0..FOLLOW_GONE_TICKS - 1 {
            m.tick();
        }
        assert!(m.following("w"), "a part starts the count again");
        m.tick();
        assert!(!m.following("w"));
    }

    /// A live message of the turn followed that comes after the follow began is not read: the
    /// follow reads it. One being said when the follow comes is stopped there.
    #[test]
    fn a_live_copy_of_a_followed_turn_is_not_read_again() {
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.follow("w", "T", 2, 5);
        m.push(Msg {
            turn: Some(2),
            ..live("w", 12, &["It works."])
        });
        assert!(!m.busy(), "the follow's to read");
        assert_eq!(
            marks(&mut m),
            vec![wm(12)],
            "handled: a restart doesn't say it"
        );
        part(&mut m, 0, &["It works."], true);
        assert_eq!(say_now(&mut m), vec!["It works."]);
        // Being said live as the follow comes: stopped, the follow's copy said instead.
        let mut m = Machine::new(Prefs::default());
        m.set_live("w", true);
        m.push(Msg {
            turn: Some(3),
            ..live("w", 20, &["Done one.", "Done two."])
        });
        assert_eq!(m.current().unwrap().1, "Done one.");
        m.follow("w", "T", 3, 6);
        assert!(m.current().is_none());
        m.part(
            "w",
            6,
            0,
            20,
            chunks(&["Done one.", "Done two."]),
            true,
            false,
            false,
        );
        assert_eq!(say_now(&mut m), vec!["Done one.", "Done two."]);
        assert!(!m.busy());
    }

    /// The engine hears of a followed message's next chunk as soon as it comes, also while
    /// the one before it is already playing.
    #[tokio::test(start_paused = true)]
    async fn a_part_that_comes_while_one_plays_is_made_ahead() {
        let (e, _h) = FakeEngine::timed(Duration::from_secs(5));
        let prepared = Arc::new(Mutex::new(Vec::new()));
        struct Spy(FakeEngine, Arc<Mutex<Vec<String>>>);
        impl Engine for Spy {
            fn name(&self) -> &str {
                "spy"
            }
            fn speak(&mut self, chunk: &str, prefs: &Prefs) -> crate::engine::SpeakFuture {
                self.0.speak(chunk, prefs)
            }
            fn prepare(&mut self, next: &str, _prefs: &Prefs) {
                self.1.lock().unwrap().push(next.to_string());
            }
        }
        let mut p = Player::new(Box::new(Spy(e, prepared.clone())), Prefs::default());
        p.machine.follow("w", "T", 2, 5);
        p.machine
            .part("w", 5, 0, 10, chunks(&["first"]), false, false, false);
        run_for(&mut p, Duration::from_secs(1)).await;
        assert!(prepared.lock().unwrap().is_empty());
        p.machine
            .part("w", 5, 0, 10, chunks(&["second"]), true, false, false);
        p.sync().await;
        assert_eq!(*prepared.lock().unwrap(), vec!["second"]);
        run_for(&mut p, Duration::from_secs(60)).await;
        assert_eq!(*prepared.lock().unwrap(), vec!["second"], "told once");
    }

    /// Runs the player until it has nothing more to say, or `limit` virtual time passed.
    async fn run_for(p: &mut Player, limit: Duration) {
        let end = tokio::time::Instant::now() + limit;
        loop {
            p.sync().await;
            tokio::select! {
                _ = p.next_done() => {}
                _ = tokio::time::sleep_until(end) => return,
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn stop_silences_within_the_chunk() {
        let (e, h) = FakeEngine::timed(Duration::from_secs(5));
        let mut p = Player::new(Box::new(e), Prefs::default());
        p.machine.set_live("w", true);
        p.machine.push(live("w", 1, &["a", "b"]));
        run_for(&mut p, Duration::from_secs(1)).await;
        assert!(h.speaking());
        p.machine.stop();
        p.sync().await;
        // At once: no time passed.
        assert_eq!(h.events().last(), Some(&FakeEvent::Stopped("a".into())));
        assert!(!h.speaking());
        run_for(&mut p, Duration::from_secs(20)).await;
        assert_eq!(h.spoken(), vec!["a"]);
    }

    #[tokio::test(start_paused = true)]
    async fn pause_then_resume_says_the_chunk_again_or_goes_on_in_place() {
        // An engine that can't pause: the chunk is stopped, then said again.
        let (e, h) = FakeEngine::timed(Duration::from_secs(2));
        let mut p = Player::new(Box::new(e), Prefs::default());
        p.machine.set_live("w", true);
        p.machine.push(live("w", 1, &["a", "b"]));
        run_for(&mut p, Duration::from_secs(3)).await;
        assert_eq!(h.spoken(), vec!["a", "b"]);
        p.machine.pause();
        p.sync().await;
        assert_eq!(h.events().last(), Some(&FakeEvent::Stopped("b".into())));
        run_for(&mut p, Duration::from_secs(60)).await;
        assert_eq!(h.spoken(), vec!["a", "b"], "nothing while paused");
        p.machine.resume();
        run_for(&mut p, Duration::from_secs(60)).await;
        assert_eq!(h.spoken(), vec!["a", "b", "b"]);
        assert_eq!(h.finished(), vec!["a", "b"]);

        // One that can: paused in place, no restart.
        let (e, h) = FakeEngine::timed(Duration::from_secs(2));
        let mut p = Player::new(Box::new(e.with_native_pause()), Prefs::default());
        p.machine.set_live("w", true);
        p.machine.push(live("w", 1, &["a"]));
        run_for(&mut p, Duration::from_secs(1)).await;
        p.machine.pause();
        run_for(&mut p, Duration::from_secs(60)).await;
        assert!(h.finished().is_empty());
        p.machine.resume();
        run_for(&mut p, Duration::from_secs(60)).await;
        assert_eq!(h.spoken(), vec!["a"]);
        assert_eq!(h.finished(), vec!["a"]);
        assert!(h.events().contains(&FakeEvent::Paused));
        assert!(h.events().contains(&FakeEvent::Resumed));
    }

    #[tokio::test(start_paused = true)]
    async fn skip_ends_the_message_and_goes_on() {
        let (e, h) = FakeEngine::timed(Duration::from_secs(2));
        let mut p = Player::new(Box::new(e), Prefs::default());
        p.machine.set_live("w", true);
        p.machine.push(live("w", 1, &["a1", "a2"]));
        p.machine.push(live("w", 2, &["b"]));
        run_for(&mut p, Duration::from_secs(1)).await;
        p.machine.skip();
        run_for(&mut p, Duration::from_secs(60)).await;
        assert_eq!(h.spoken(), vec!["a1", "b"]);
        assert_eq!(h.finished(), vec!["b"]);
    }

    #[tokio::test(start_paused = true)]
    async fn voice_and_rate_apply_from_the_next_chunk() {
        let (e, h) = FakeEngine::timed(Duration::from_secs(2));
        let mut p = Player::new(Box::new(e), Prefs::default());
        p.machine.set_live("w", true);
        p.machine.push(live("w", 1, &["a", "b"]));
        run_for(&mut p, Duration::from_secs(1)).await;
        p.machine.set_voice(Some("Ava".into()));
        p.machine.set_rate(220);
        run_for(&mut p, Duration::from_secs(60)).await;
        let prefs: Vec<Prefs> = h
            .events()
            .into_iter()
            .filter_map(|e| match e {
                FakeEvent::Speak { prefs, .. } => Some(prefs),
                _ => None,
            })
            .collect();
        assert_eq!(prefs[0], Prefs::default());
        assert_eq!(prefs[1].voice.as_deref(), Some("Ava"));
        assert_eq!(prefs[1].rate, 220);
    }

    #[tokio::test(start_paused = true)]
    async fn each_message_is_read_with_the_voice_of_its_language() {
        let (e, h) = FakeEngine::timed(Duration::from_secs(1));
        let mut p = Player::new(Box::new(e), Prefs::default());
        p.machine.set_voice(Some("Ava".into()));
        p.machine.set_voices(BTreeMap::from([(
            "es".to_string(),
            "kokoro/ef_dora".to_string(),
        )]));
        p.machine.set_live("w", true);
        p.machine.push(live(
            "w",
            1,
            &[
                "Revisé el cambio y pasan las pruebas.",
                "¿Quieres que lo publique ahora?",
            ],
        ));
        p.machine
            .push(live("w", 2, &["The build is green and the tests pass."]));
        p.machine.push(live("w", 3, &["ok"]));
        run_for(&mut p, Duration::from_secs(60)).await;
        let said: Vec<(String, Option<String>, Option<String>)> = h
            .events()
            .into_iter()
            .filter_map(|e| match e {
                FakeEvent::Speak { chunk, prefs } => Some((chunk, prefs.voice, prefs.lang)),
                _ => None,
            })
            .collect();
        let es = (Some("kokoro/ef_dora".to_string()), Some("es".to_string()));
        assert_eq!((said[0].1.clone(), said[0].2.clone()), es);
        assert_eq!((said[1].1.clone(), said[1].2.clone()), es);
        assert_eq!(said[2].1.as_deref(), Some("Ava"));
        assert_eq!(said[2].2.as_deref(), Some("en"));
        // Too short to tell: the default voice, no language.
        assert_eq!(
            (said[3].1.as_deref(), said[3].2.as_deref()),
            (Some("Ava"), None)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_engine_hears_of_the_next_chunk_while_one_plays() {
        let (e, _h) = FakeEngine::timed(Duration::from_secs(1));
        let prepared = Arc::new(Mutex::new(Vec::new()));
        struct Spy(FakeEngine, Arc<Mutex<Vec<String>>>);
        impl Engine for Spy {
            fn name(&self) -> &str {
                "spy"
            }
            fn speak(&mut self, chunk: &str, prefs: &Prefs) -> crate::engine::SpeakFuture {
                self.0.speak(chunk, prefs)
            }
            fn prepare(&mut self, next: &str, _prefs: &Prefs) {
                self.1.lock().unwrap().push(next.to_string());
            }
        }
        let mut p = Player::new(Box::new(Spy(e, prepared.clone())), Prefs::default());
        p.machine.set_live("w", true);
        p.machine.push(live("w", 1, &["a", "b", "c"]));
        run_for(&mut p, Duration::from_secs(60)).await;
        // While "a" plays, "b"; while "b", "c"; nothing after the last.
        assert_eq!(*prepared.lock().unwrap(), vec!["b", "c"]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_engine_failure_drops_the_queue() {
        let (e, h) = FakeEngine::timed(Duration::from_secs(2));
        let mut p = Player::new(Box::new(e), Prefs::default());
        p.machine.set_live("w", true);
        h.fail_next("say: not found");
        p.machine.push(live("w", 1, &["a"]));
        p.machine.push(live("w", 2, &["b"]));
        run_for(&mut p, Duration::from_secs(60)).await;
        assert_eq!(h.spoken(), vec!["a"]);
        assert_eq!(p.machine.error(), Some("say: not found"));
        assert!(!p.machine.busy());
    }
}

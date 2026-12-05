// Spoken approvals on this device (docs/voice.md, "Confirming a spoken answer"): the setting,
// and the client's half of the exchange. With the setting on, hands-free asks the hub for a
// session (`voice.session`) and names it in each spoken message (`say {voice: true,
// voice_confirm: {session}}`). A message that is, as a whole, one answer to one request comes
// back with a proposal: this device says the hub's read-back (its words only), and once it
// finished saying it and its 0.8 s echo gap passed, tells the hub it listens (`voice.listen`,
// which starts the hub's window), then listens for the two-word confirmation for 10 s. The
// confirmation goes to the hub as heard (`voice.confirm`); "never mind", the Never mind
// button and the window running out cancel it (`voice.cancel`). The hub's speaker on this
// device is held for the whole approval (VoiceDock); a speaker that starts during the
// read-back anyway cuts it short.
// The Confirm button is a tap on the request's own answer, under the card's arming, pinned to
// the revision that was read back; the token is burned first, so voice can't answer it too.
//
// It fails closed: only an utterance the capture vouches began inside the window, after a
// read-back that was said to its end with nothing else playing, reaches `voice.confirm`. A
// read-back cut short or talked over, Quiet, a voice that can't play, a capture that can't
// say when an utterance began, a screen reader: nothing is answered by voice. Nor does a
// single word heard while a speaker played (or one this device can't see ran) start one: it
// can't be told from the speaker's own voice.
import {
  ECHO_TAIL_MS,
  isLikelyEcho,
  localCommand,
  monotonicNow,
  wordCount,
} from "./voice";
import type { ConfirmUtterance } from "./voice";
import { errorMessage } from "./errors";
import type { OwnVoiceOutcome } from "./ownVoice";
import type {
  Attention,
  Json,
  SayVoiceHandBack,
  VoiceConfirmResult,
  VoiceListenResult,
  VoiceProposal,
} from "./types";

/** Where this device keeps the setting (off unless turned on here). */
export const SPOKEN_APPROVALS_KEY = "twr.voice.spokenApprovals";
const CHANGED = "twr:spoken-approvals";
const PROBLEM = "twr:spoken-approvals-problem";

export function readSpokenApprovals(): boolean {
  try {
    return localStorage.getItem(SPOKEN_APPROVALS_KEY) === "1";
  } catch {
    return false;
  }
}

export function saveSpokenApprovals(on: boolean) {
  try {
    if (on) localStorage.setItem(SPOKEN_APPROVALS_KEY, "1");
    else localStorage.removeItem(SPOKEN_APPROVALS_KEY);
  } catch {
    // Not kept: it is off again next time, which is the safe way round.
  }
  globalThis.dispatchEvent?.(new CustomEvent(CHANGED, { detail: on }));
}

/** Calls `listener` when the setting changes here (Settings, the dock's menu). */
export function onSpokenApprovals(listener: (on: boolean) => void) {
  const handler = (event: Event) =>
    listener(!!(event as CustomEvent<boolean>).detail);
  globalThis.addEventListener?.(CHANGED, handler);
  return () => globalThis.removeEventListener?.(CHANGED, handler);
}

let lastProblem: string | undefined;
/** Why spoken approvals can't be used now, if they can't (Settings › Voice says it). */
export function spokenApprovalsProblem() {
  return lastProblem;
}
/** Calls `listener` when that changes. */
export function onSpokenApprovalsProblem(
  listener: (problem: string | undefined) => void,
) {
  const handler = (event: Event) =>
    listener((event as CustomEvent<string | undefined>).detail);
  globalThis.addEventListener?.(PROBLEM, handler);
  return () => globalThis.removeEventListener?.(PROBLEM, handler);
}

/** The setting's one sentence, in Settings › Voice and the dock's menu. */
export const SPOKEN_APPROVALS_DETAIL =
  "Answer a request by voice: twr reads it back, and only the two words “confirm allow” (or “confirm deny”) answer it. Deletions and mode changes stay on screen.";

/** Why a screen reader turns spoken approvals off for the session (desktop). */
export const SCREEN_READER_PROBLEM =
  "A screen reader is on: its voice could say the confirmation, so spoken approvals are off and requests are answered with their buttons.";

/** Why a capture that can't vouch for when an utterance began turns them off. */
export const UNATTESTED_PROBLEM =
  "This device's recognizer can't tell when each thing you said began, so spoken approvals are off here; answer on screen.";

/** How long this device listens for the confirmation once it finished the read-back. */
export const CONFIRM_WINDOW_MS = 10_000;

/** Kept from the end of the hub's window (`voice.listen`'s `window_ms`), for the round trip of
 * `voice.confirm`: a confirmation sent in time here is in time at the hub. */
export const CONFIRM_LATENCY_MS = 1_000;

/** How long the hub waits for `voice.listen` when the proposal doesn't say (`window_ms`). */
const HUB_WAIT_MS = 60_000;
/** How long the hub takes the confirmation after `voice.listen` when it doesn't say. */
const HUB_LISTEN_MS = 15_000;

export type ApprovalPhase = "reading" | "open" | "answering";

/** A proposal waiting for its confirmation. */
export interface ApprovalState {
  proposal: VoiceProposal;
  /** What was heard that made it. */
  heard: string;
  /** `reading`: the read-back is being said (and its echo gap); `open`: listening for the
   * confirmation; `answering`: it was given, by voice or by the button. */
  phase: ApprovalPhase;
  /** When listening for it ends (ms since the epoch, for the countdown), once `open`. */
  closesAt?: number;
  /** The client's window: 10 s. */
  windowMs: number;
}

export interface SpokenApprovalsDeps {
  rpc(method: string, params?: Json): Promise<Json>;
  /** Says twr's own words on this device (OwnVoice); `readback` keeps hands-free deaf
   * through it. Resolves with how it ended (a rejection counts as `failed`): only
   * `completed` opens the window. */
  say(text: string, kind: "readback" | "notice"): Promise<OwnVoiceOutcome>;
  /** Stops the read-back being said (a proposal that ended while it was). */
  stopReadback?(): void;
  /** The Confirming chime, as the read-back ends (in its echo gap). */
  chime?(): void;
  /** Shows a sentence for a screen reader and on screen (the dock's live region). */
  notice(text: string): void;
  onChange(): void;
  /** A monotonic clock in ms, the one utterances' `startedAt` are on
   * (`performance.now()`). */
  now?(): number;
}

/** What a hand-back of a spoken message became. */
export type HandBackOutcome = "confirming" | "screen" | "lost";

/** Why a proposal was dropped (`cancel`). */
export type CancelReason =
  /** "never mind", said or the button. */
  | "never mind"
  /** The window ran out. */
  | "timeout"
  /** Hands-free stopped or failed, the page, workspace or hub changed, a briefing began. */
  | "left"
  /** The request was answered or changed elsewhere. */
  | "resolved"
  /** The setting was turned off, or spoken approvals were turned off here. */
  | "off"
  /** The read-back wasn't said to its end (Quiet, no voice, something else said). */
  | "unread"
  /** Something else played while the read-back was said (a reply, an announcement), or the
   * speaker couldn't be held for it. */
  | "talked over"
  /** The hub refused `voice.listen`: its sentence is shown. */
  | "refused";

/** The sentence a refusal of `voice.confirm` says: the hub's own message, as it is. */
export function spokenRefusal(error: unknown): string {
  const text = errorMessage(error)
    .replace(/^(voice_[a-z_]+|conflict|forbidden|box_offline)\s*:\s*/i, "")
    .trim();
  return text || "Nothing was answered; look at the screen.";
}

/** "Confirm allow": the confirming button's words, from the proposal's own phrase. */
export function confirmLabel(proposal: VoiceProposal) {
  const phrase = proposal.confirm_phrase.trim();
  return phrase.charAt(0).toUpperCase() + phrase.slice(1);
}

/** The read-back as a screen reader is given it: the confirmation phrase never in it (a
 * screen reader's voice saying it could answer the request). */
export function neutralReadback(proposal: VoiceProposal) {
  const phrase = proposal.confirm_phrase.trim();
  if (!phrase) return proposal.readback;
  const escaped = phrase.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return proposal.readback.replace(
    new RegExp(escaped.replace(/\s+/g, "\\s+"), "gi"),
    "the confirmation phrase on screen",
  );
}

/** What is said once the Confirm button answered: "Allowed web." */
export function answeredWords(proposal: VoiceProposal) {
  const name = proposal.thread_name || "the worker";
  if (proposal.verb === "allow") return `Allowed ${name}.`;
  if (proposal.verb === "deny") return `Denied ${name}.`;
  return `Answered ${proposal.verb} for ${name}.`;
}

export class SpokenApprovals {
  private enabled = false;
  private session?: string;
  private asking?: Promise<string | undefined>;
  /** Bumped by anything that ends what is under way: late answers are dropped. */
  private generation = 0;
  private timer?: ReturnType<typeof setTimeout>;
  private hubTimer?: ReturnType<typeof setTimeout>;
  /** When the window opened, and when it closes (the monotonic clock). */
  private openedAt = Infinity;
  private deadline = -Infinity;
  private s?: ApprovalState;
  /** Whether the device's speaker (the hub's, not this device's own words) plays, as last
   * reported (`speaker`). */
  private speakerOn = false;
  /** The capture vouches for when each utterance began (`VoiceCaptureStatus.utterances`). */
  private attests = false;
  /** Why spoken approvals are off here whatever the setting (a screen reader). */
  private suppressed?: string;
  private sessionProblem?: string;
  /** Requests the hub said are answered on screen only, by attn_id: their reason. */
  readonly screenOnly = new Map<string, string>();
  /** Called as a proposal ends (answered, cancelled, replaced): the hub's speaker paused
   * for it goes on (VoiceDock). */
  onEnd?: () => void;
  /** How a spoken answer went: the hub took it (`confirmed`), refused it, or keeps the
   * request for the screen. A phone plays a haptic for it (phoneControls.ts). */
  onOutcome?: (outcome: "confirmed" | "refused" | "screen") => void;
  constructor(private deps: SpokenApprovalsDeps) {}
  private now() {
    return this.deps.now?.() ?? monotonicNow();
  }
  get state(): ApprovalState | undefined {
    return this.s;
  }
  get on() {
    return this.enabled;
  }
  /** Why spoken approvals can't be used now (a screen reader, a recognizer that can't vouch
   * for its utterances, `voice.session` refused): shown in the dock's menu and Settings. */
  get problem(): string | undefined {
    if (!this.enabled) return undefined;
    return this.suppressed ?? this.sessionProblem;
  }
  private publishProblem() {
    const problem = this.problem;
    if (problem === lastProblem) return;
    lastProblem = problem;
    globalThis.dispatchEvent?.(new CustomEvent(PROBLEM, { detail: problem }));
  }
  private set(state: ApprovalState | undefined) {
    this.s = state;
    this.deps.onChange();
  }
  private changed() {
    this.publishProblem();
    this.deps.onChange();
  }
  /** The device's setting. Off: no session, nothing waits, `voice_confirm` is never sent. */
  setEnabled(on: boolean) {
    if (on === this.enabled) return;
    this.enabled = on;
    if (!on) {
      void this.cancel("off");
      this.forget();
    }
    this.changed();
  }
  /**
   * What the capture says of itself (`VoiceCaptureStatus.utterances`): without it, nothing
   * it hears can confirm, so no message asks for a read-back at all.
   */
  setCapture(capture: { utterances: boolean }) {
    if (capture.utterances === this.attests) return;
    this.attests = capture.utterances;
    if (!this.attests) void this.cancel("off");
    this.changed();
  }
  /** Turns spoken approvals off here for now, whatever the setting, saying why (a screen
   * reader); undefined: on again as the setting says. */
  suppress(reason: string | undefined) {
    if (reason === this.suppressed) return;
    this.suppressed = reason;
    if (reason) void this.cancel("off");
    this.changed();
  }
  /** Asks the hub for a session now (hands-free started), so the first message has one. */
  prepare() {
    if (this.enabled && !this.suppressed) void this.ensure();
  }
  private ensure(): Promise<string | undefined> {
    if (!this.enabled || this.suppressed) return Promise.resolve(undefined);
    if (this.session) return Promise.resolve(this.session);
    if (this.asking) return this.asking;
    const generation = this.generation;
    const asking = this.deps
      .rpc("voice.session", {})
      .then((result) => {
        const session =
          typeof result?.session === "string" ? result.session : "";
        if (this.asking === asking) this.asking = undefined;
        if (generation !== this.generation || !this.enabled || !session)
          return undefined;
        this.session = session;
        if (this.sessionProblem) {
          this.sessionProblem = undefined;
          this.changed();
        }
        return session;
      })
      .catch((error) => {
        if (this.asking === asking) this.asking = undefined;
        if (generation !== this.generation) return undefined;
        this.sessionProblem = `Spoken approvals are off for this hub: ${errorMessage(error)}`;
        this.changed();
        return undefined;
      });
    this.asking = asking;
    return asking;
  }
  /** `say`'s `voice_confirm` for a hands-free message: only with the setting on, a capture
   * that vouches for its utterances, no screen reader, and a session of this client's. */
  async param(): Promise<{ session: string } | undefined> {
    if (!this.attests) {
      if (this.enabled && this.sessionProblem !== UNATTESTED_PROBLEM) {
        this.sessionProblem = UNATTESTED_PROBLEM;
        this.changed();
      }
      return undefined;
    }
    if (this.sessionProblem === UNATTESTED_PROBLEM) {
      this.sessionProblem = undefined;
      this.changed();
    }
    const session = await this.ensure();
    return session && this.attests && !this.suppressed
      ? { session }
      : undefined;
  }
  /** The session is gone (hands-free stopped, a reconnect, another hub or workspace): what
   * waits is cancelled, and the next message asks for a new one. */
  forget() {
    this.generation++;
    // Ended at the hub too, with anything waiting in it (an older hub without
    // `voice.session_end` ends it with the app's last connection).
    const session = this.session;
    if (session)
      void this.deps
        .rpc("voice.session_end", { session })
        .catch(() => undefined);
    this.session = undefined;
    this.asking = undefined;
    this.screenOnly.clear();
    if (this.sessionProblem) {
      this.sessionProblem = undefined;
      this.publishProblem();
    }
  }
  /**
   * A spoken message the hub handed back (`say`'s `{action: "confirm"}`). A proposal: its
   * read-back is said, then the window opens. Screen only: says so. A lost session: a new one
   * is asked for, and the message is a plain hand-back.
   */
  handBack(
    result: Json,
    heard: string,
    how: { overSpeaker?: boolean } = {},
  ): HandBackOutcome | undefined {
    const back = result as Partial<SayVoiceHandBack>;
    if (back.voice_session_lost) {
      this.session = undefined;
      this.asking = undefined;
      this.prepare();
      return "lost";
    }
    if (!this.enabled || this.suppressed || !this.attests) return undefined;
    if (back.proposal && typeof back.proposal.token === "string") {
      // One word heard while a speaker played (or one this device can't see ran) can't be
      // told from that speaker's own voice (the echo check needs two): it starts nothing,
      // and the proposal is burned at the hub.
      if (how.overSpeaker && wordCount(heard) < 2) {
        const session = this.session;
        if (session)
          void this.deps
            .rpc("voice.cancel", { token: back.proposal.token, session })
            .catch(() => {});
        this.deps.notice(
          "Heard while a speaker played, one word can't start a spoken approval: say who it is for too, or answer on screen.",
        );
        return undefined;
      }
      this.start(back.proposal, heard);
      return "confirming";
    }
    if (back.screen_only) {
      const reason = back.screen_only_reason || "it is answered on screen only";
      if (back.attn_id) this.screenOnly.set(back.attn_id, reason);
      this.deps.onChange();
      this.onOutcome?.("screen");
      void this.deps.say(`That one needs the screen: ${reason}.`, "notice");
      return "screen";
    }
    return undefined;
  }
  private clearTimers() {
    clearTimeout(this.timer);
    clearTimeout(this.hubTimer);
    this.timer = undefined;
    this.hubTimer = undefined;
  }
  private start(proposal: VoiceProposal, heard: string) {
    // A new proposal replaces the one before (the hub has dropped it already).
    this.clearTimers();
    if (this.s) this.onEnd?.();
    const generation = ++this.generation;
    this.openedAt = Infinity;
    this.deadline = -Infinity;
    const hubWait =
      Number.isFinite(proposal.window_ms) && proposal.window_ms > 0
        ? proposal.window_ms
        : HUB_WAIT_MS;
    // The hub waits this long for `voice.listen` (the read-back is said meanwhile); its clock
    // may differ from this one, so it is counted from when the proposal arrived.
    this.hubTimer = setTimeout(
      () => generation === this.generation && void this.cancel("timeout"),
      hubWait,
    );
    this.set({
      proposal,
      heard,
      phase: "reading",
      windowMs: CONFIRM_WINDOW_MS,
    });
    // The read-back was said and its echo gap passed: the hub's window starts now
    // (`voice.listen`), and this device's once the hub said it listens. Its 10 s end before
    // the hub's, counted from before the call, less a confirmation's round trip.
    const open = async () => {
      if (generation !== this.generation || this.s?.phase !== "reading") return;
      const session = this.session;
      if (!session) {
        void this.cancel("left");
        return;
      }
      const asked = this.now();
      let hubListen = HUB_LISTEN_MS;
      try {
        const result = (await this.deps.rpc("voice.listen", {
          token: proposal.token,
          session,
        })) as unknown as Partial<VoiceListenResult>;
        if (
          typeof result?.window_ms === "number" &&
          Number.isFinite(result.window_ms) &&
          result.window_ms > 0
        )
          hubListen = result.window_ms;
      } catch (error) {
        if (generation === this.generation)
          void this.cancel("refused", spokenRefusal(error));
        return;
      }
      if (generation !== this.generation || this.s?.phase !== "reading") return;
      clearTimeout(this.hubTimer);
      this.hubTimer = undefined;
      const now = this.now();
      const closes = Math.min(
        now + CONFIRM_WINDOW_MS,
        asked + hubListen - CONFIRM_LATENCY_MS,
      );
      if (closes <= now) {
        void this.cancel("timeout");
        return;
      }
      this.openedAt = now;
      this.deadline = closes;
      this.set({
        ...this.s,
        phase: "open",
        closesAt: Date.now() + (closes - now),
      });
      this.timer = setTimeout(
        () => generation === this.generation && void this.cancel("timeout"),
        closes - now,
      );
    };
    // Said at once: hands-free goes deaf before its first word.
    let saying: Promise<OwnVoiceOutcome>;
    try {
      saying = Promise.resolve(this.deps.say(proposal.readback, "readback"));
    } catch {
      saying = Promise.resolve("failed");
    }
    void saying
      .catch((): OwnVoiceOutcome => "failed")
      .then((outcome) => {
        if (generation !== this.generation) return;
        // Cut short, quieted, never played, or something else said over it: the request was
        // not heard in full, so nothing may answer it by voice.
        if (outcome !== "completed") {
          void this.cancel("unread");
          return;
        }
        this.deps.chime?.();
        // Its echo is still in the room: the window opens after the same gap hands-free
        // keeps after any of this device's speech.
        this.timer = setTimeout(() => void open(), ECHO_TAIL_MS);
      });
  }
  /**
   * What the device's speaker (the hub's, not this device's own words) does now. One that
   * starts playing while the read-back is said talks over it, however VoiceDock held it (a
   * reply asked for elsewhere, a hold that came late): the request was not heard alone, so
   * the proposal ends. Once the window is open, hands-free is deaf while it plays instead.
   */
  speaker(playing: boolean) {
    const started = playing && !this.speakerOn;
    this.speakerOn = playing;
    if (started && this.s?.phase === "reading") void this.cancel("talked over");
  }
  /** The speaker couldn't be held for the approval (VoiceDock): nothing would keep it from
   * talking over the read-back or the confirmation, so the proposal ends. */
  unheld() {
    if (this.s && this.s.phase !== "answering") void this.cancel("talked over");
  }
  /**
   * A transcript heard while a proposal waits. Returns false when no proposal waits (it is
   * an ordinary message). Otherwise it is this proposal's: dropped while the read-back
   * plays and in its echo gap, when the capture can't say it began inside the window (or it
   * began before), or when it was said over this device's own voice and reads as the
   * read-back heard back; "never mind" cancels; past the window, it ran out; anything else
   * goes to the hub as heard, which answers only the exact phrase (and uses the proposal up
   * either way).
   */
  async heard(
    text: string,
    utterance: Partial<ConfirmUtterance> = {},
  ): Promise<"dropped" | "cancelled" | "sent" | false> {
    const s = this.s;
    if (!s) return false;
    if (s.phase !== "open") return "dropped";
    if (this.now() >= this.deadline) {
      await this.cancel("timeout");
      return "cancelled";
    }
    // Only positive evidence that it began inside the window counts.
    if (
      typeof utterance.startedAt !== "number" ||
      !Number.isFinite(utterance.startedAt) ||
      utterance.startedAt < this.openedAt
    )
      return "dropped";
    if (utterance.overOwnVoice && isLikelyEcho(text, [s.proposal.readback]))
      return "dropped";
    if (localCommand(text) === "cancel") {
      await this.cancel("never mind");
      return "cancelled";
    }
    await this.confirm(text);
    return "sent";
  }
  /** Sends what was heard as the confirmation. The hub's sentence is said either way. */
  private async confirm(phrase: string) {
    const s = this.s;
    if (!s || s.phase !== "open") return;
    if (!this.session) {
      await this.cancel("left");
      return;
    }
    // Checked as it goes, not by the timer: a timer late to fire never stretches it.
    if (this.now() >= this.deadline) {
      await this.cancel("timeout");
      return;
    }
    const generation = ++this.generation;
    this.clearTimers();
    this.set({ ...s, phase: "answering" });
    let said: string;
    let taken = false;
    try {
      const result = (await this.deps.rpc("voice.confirm", {
        token: s.proposal.token,
        session: this.session,
        phrase,
      })) as unknown as VoiceConfirmResult;
      said =
        typeof result?.said === "string" && result.said
          ? result.said
          : "Answered.";
      taken = true;
    } catch (error) {
      // The hub's sentence, verbatim; the proposal is used up, and is not tried again.
      said = spokenRefusal(error);
    }
    if (generation !== this.generation) return;
    this.end();
    this.onOutcome?.(taken ? "confirmed" : "refused");
    this.deps.notice(said);
    void this.deps.say(said, "notice");
  }
  /**
   * The Confirm button: the request is answered as a tap on its own button would, at the
   * revision that was read back (`answer`, under the card's arming), once the proposal is
   * burned at the hub so no transcript can answer it too. Nothing is answered unless the hub
   * says it cancelled it, nor once anything else ended it meanwhile (the user left, the
   * request changed). `answer`'s failure is thrown, for the caller to show.
   */
  async confirmByButton(
    answer: (item: Attention) => Promise<void>,
    item: Attention,
  ) {
    const s = this.s;
    if (!s || s.phase === "answering") return;
    if (
      item.attn_id !== s.proposal.attn_id ||
      item.revision !== s.proposal.revision
    )
      throw new Error("That request changed; look at the screen.");
    const generation = ++this.generation;
    this.clearTimers();
    this.set({ ...s, phase: "answering" });
    const session = this.session;
    let cancelled = false;
    if (session)
      try {
        const result = await this.deps.rpc("voice.cancel", {
          token: s.proposal.token,
          session,
        });
        cancelled = result?.cancelled === true;
      } catch {
        cancelled = false;
      }
    // Ended meanwhile (left, turned off, the request changed): answers nothing.
    if (generation !== this.generation) return;
    if (!cancelled) {
      this.end();
      const words =
        "That confirmation couldn't be withdrawn at the hub, so nothing was answered; answer on the request's card.";
      this.deps.notice(words);
      throw new Error(words);
    }
    try {
      await answer({ ...item, revision: s.proposal.revision });
    } finally {
      if (generation === this.generation) this.end();
    }
    if (generation !== this.generation) return;
    const said = answeredWords(s.proposal);
    this.deps.notice(said);
    void this.deps.say(said, "notice");
  }
  private end() {
    this.clearTimers();
    this.openedAt = Infinity;
    this.deadline = -Infinity;
    const had = !!this.s;
    this.s = undefined;
    this.deps.onChange();
    if (had) this.onEnd?.();
  }
  /**
   * Drops what waits and burns it at the hub (`CancelReason`), stopping the read-back if it
   * is still being said. Says why where it helps.
   */
  async cancel(reason: CancelReason, sentence?: string) {
    const s = this.s;
    if (!s) return;
    ++this.generation;
    const session = this.session;
    const reading = s.phase === "reading";
    this.end();
    if (reading) this.deps.stopReadback?.();
    if (session)
      void this.deps
        .rpc("voice.cancel", { token: s.proposal.token, session })
        .catch(() => {});
    const words =
      sentence ??
      (reason === "never mind"
        ? "Nothing was answered."
        : reason === "timeout"
          ? "That took too long, so nothing was answered; look at the screen."
          : reason === "resolved"
            ? "That request was answered or changed elsewhere; nothing was answered by voice."
            : reason === "unread"
              ? "The request wasn't read back in full, so nothing was answered; look at the screen."
              : reason === "talked over"
                ? "Something else was read aloud over the request, so nothing was answered; look at the screen."
                : reason === "refused"
                  ? "Nothing was answered; look at the screen."
                  : "Spoken confirmation cancelled; nothing was answered.");
    this.deps.notice(words);
    // Said only where it helps and nothing stopped this device's voice on purpose.
    if (
      reason === "never mind" ||
      reason === "timeout" ||
      reason === "resolved"
    )
      void this.deps.say(words, "notice");
  }
  /** The open requests changed: a proposal whose request went or was raised again ends. */
  itemsChanged(items: readonly Attention[]) {
    const s = this.s;
    if (!s || s.phase === "answering") return;
    const item = items.find((i) => i.attn_id === s.proposal.attn_id);
    if (!item || item.revision !== s.proposal.revision)
      void this.cancel("resolved");
  }
}

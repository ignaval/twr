import type { CloudAPI, CloudNotice, CloudReply } from "./cloudSpeech";
// Voice mode (docs/voice.md): the user talks to the orchestrator and hears its replies.
//
// The device with the microphone owns the audio. It records, recognizes speech (the desktop
// through local speech or opt-in cloud dictation, mobile through the platform recognizer) and sends
// hands-free text through `say`, marked `voice: true`; push-to-talk fills a draft. The hub never
// receives audio. Replies come back through the existing read-aloud speaker.
//
// This module holds what is shared by every client:
// - `VoiceCapture`: what a platform provides (a microphone and a recognizer);
// - `createWebCapture`: the browser implementation (the desktop renderer), with a
//   voice-activity detector for hands-free sessions;
// - `localCommand`, `isLikelyEcho`: deterministic readings of a transcript;
// - `VoiceSession`: the state machine the composer drives.

import { manualWords } from "./voiceWords";

export type VoiceMode = "push" | "hands-free" | "one-shot";
export type VoicePhase =
  | "off"
  | "ready"
  | "listening"
  | "hearing"
  | "transcribing"
  | "sending"
  | "error";

export interface VoiceCaptureEvents {
  /**
   * Speech began: the device's own voice is paused at once (barge-in). `utterance`: its id,
   * which its `final` names too (a capture with `VoiceCaptureStatus.utterances`).
   */
  speechStart(utterance?: number): void;
  /** Display-only text for the recording under way. Never a command. */
  partial?(text: string): void;
  /** One utterance, recognized. Empty: nothing was said. `utterance`: the id its
   * `speechStart` gave. */
  final(text: string, utterance?: number): void;
  /** The input level, 0 to 1, a few times per second. */
  level?(level: number): void;
  /**
   * A one-shot utterance ended (its pause ran out, or `stop`) and the microphone closed:
   * what was heard is being recognized now (an early recognition may already serve it).
   * Once, before its `final`; not when nothing was heard.
   */
  ended?(): void;
  /** Recognition failed. `terminal`: listening has ended for good (the app left the screen,
   * an interruption took the microphone); the session ends with it. */
  error(message: string, info?: { terminal?: boolean }): void;
}

export interface VoiceCaptureStatus {
  available: boolean;
  /** Whether the base recognizer is local. Manual cloud finals use a separate opt-in. */
  local: boolean;
  engine?: string;
  problem?: string;
  /** Only the speech model is missing, and the host can download it (`voiceSetup`). */
  setup?: boolean;
  /** `[voice] pause_ms`: the silence that ends a hands-free utterance (desktop). */
  pauseMs?: number;
  /** `[voice] listen_while_speaking`: hands-free keeps listening while replies are read. */
  listenWhileSpeaking?: boolean;
  /**
   * The capture vouches for when each utterance began: every `final` that names an
   * utterance follows the `speechStart` that began it, and `setDeaf(true)` drops every
   * recognition under way (no `final` ever comes for an utterance begun before it). A
   * `final` that names none (words a phone's recognizer gave with no start) is heard as a
   * message, never as a confirmation. Spoken approvals take a spoken confirmation only from
   * such a capture (docs/voice.md, "In the apps").
   */
  utterances?: boolean;
}

/** What one capture does differently from the configuration (`VoiceCapture.start`). */
export interface VoiceStartOptions {
  /**
   * The silence that ends an utterance in this capture, in ms, instead of the configured
   * pause (`[voice] pause_ms`), kept within `PAUSE_MS_MIN`..`PAUSE_MS_MAX`. Hands-free and
   * one-shot only (push ends when `stop` is called). Recognizers that end utterances
   * themselves (the native ones) ignore it.
   */
  endSilenceMs?: number;
  /**
   * Browser capture recognizes an utterance during its closing pause, before it ends
   * (`SPECULATE_MS`), and delivers that result if no speech followed. Default: only when
   * the last `status()` said the recognizer is local (`local: true`); with another one (a
   * `command` engine, maybe hosted) an utterance the user cancels or talks on through would
   * already have been sent to it. True asks for it anyway; false never.
   */
  speculate?: boolean;
  /** Adapt the pause to complete questions and unfinished phrases on a local recognizer. */
  quickTurns?: boolean | (() => boolean);
  /** Additional vocabulary only for manual capture on this machine. */
  manualHints?: string[];
  /** Override the manual device preference, e.g. during offline replay. */
  adaptive?: boolean;
}

/** The third argument of `createWebCapture`'s `transcribe`. */
export interface TranscribeOptions {
  /**
   * The utterance has not ended yet: this is recognition during its closing pause, whose
   * result is dropped if the user goes on talking. A host keeps showing "listening" or
   * "hearing" for it, not "transcribing". To decline one (the recognizer is busy), reject:
   * the utterance is then recognized again, non-speculatively, when it ends. A resolved
   * value is taken as its transcript, an empty one included.
   *
   * Speculation is on by default only while the last `status()` said the recognizer is
   * local, but `[voice]` may change during a capture. A host that must never send unfinished
   * speech to a recognizer elsewhere maps `speculative: true` to `localOnly` of
   * `DesktopVoice.transcribe` (desktop/voice.ts: `twr` checks the recognizer as it takes the
   * recording, and refuses one that is not local); the refusal is a rejection, and the
   * utterance is recognized again when it ends. TWR's desktop app does (desktop/main.ts).
   */
  speculative: boolean;
  /** Only issued for manual, local recordings. A preview never runs a second pass. */
  manual?: "local" | "adaptive" | "preview";
  /** Pin a local session even if the engine changes while recording. */
  localOnly?: boolean;
}

export interface VoiceCapture {
  status(): Promise<VoiceCaptureStatus>;
  /**
   * Push records until `stop`; hands-free emits per utterance. Browser one-shot releases
   * audio after the first VAD-ended utterance, then delivers at most one final. Native
   * implementations reject one-shot. Call `status` first to load the configured pause;
   * `options.endSilenceMs` overrides it for this capture.
   */
  start(
    mode: VoiceMode,
    events: VoiceCaptureEvents,
    hint: string[],
    options?: VoiceStartOptions,
  ): Promise<void>;
  /** Ends the current utterance (push-to-talk released); its `final` follows. */
  stop(): Promise<void>;
  /** Stops listening and drops what was not recognized yet. */
  cancel(): Promise<void>;
  /** While the device's own voice plays, louder speech is needed to count (its echo). */
  setEchoGuard?(playing: boolean): void;
  /**
   * Hands-free stops hearing (what reaches the microphone is dropped, and an utterance under
   * way with it) until called with false: the device's own voice is being read aloud.
   */
  setDeaf?(deaf: boolean): void;
}

/** What the device's own speaker does now (`twr speak --control stdio`'s lines, or the mobile one's). */
export interface SpeakerState {
  playing: boolean;
  paused: boolean;
  queued: number;
  /** This device can't see what it plays (another speaker of this computer speaks for it). */
  unknown?: boolean;
}

/** The device's own speaker: what voice mode pauses when the user talks. */
export interface VoiceSpeaker {
  control(op: "pause" | "resume" | "skip" | "stop"): Promise<void>;
  /** Live reading of this workspace on this device's speaker. */
  live(on: boolean): Promise<void>;
}

/** An event of the platform's own recognizer and voice (mobile/src/voice.ts). */
export interface NativeVoiceEvent {
  type: "speechStart" | "partial" | "final" | "level" | "error" | "speaker";
  text?: string;
  level?: number;
  message?: string;
  speaker?: SpeakerState & { running: boolean };
  /** `speechStart`, `partial`, `final`, `error`: the utterance's id
   * (`VoiceCaptureStatus.utterances`). */
  utterance?: number;
  /** `error`: it came from the app leaving the foreground; listening has ended. */
  background?: boolean;
  /** `error`: a call, Siri or another app's audio took the microphone; listening has ended. */
  interrupted?: boolean;
}

/**
 * Voice mode with the platform's own recognizer (iOS Speech, Android SpeechRecognizer) and a
 * speaker that plays on the device (the gateway's feed, said with the platform's voice).
 */
export interface NativeVoice {
  status(): Promise<VoiceCaptureStatus>;
  start(options: { mode: VoiceMode; hint: string[] }): Promise<void>;
  stop(): Promise<void>;
  cancel(): Promise<void>;
  onEvent(callback: (event: NativeVoiceEvent) => void): () => void;
  /** The device's own speaker for this workspace: started, controlled, stopped. */
  speaker?(
    op: "start" | "stop" | "pause" | "resume" | "skip" | "silence",
  ): Promise<SpeakerState & { running: boolean }>;
  /**
   * Says `text` once with the platform's voice, from the phone's own words (a spoken
   * approval's read-back, a briefing): resolves `completed` once said to its end, `stopped`
   * when cut short (`stopSaying`, the gateway's voice, the speaker stopping); rejects when
   * voice ended natively under it (a call, Stop on the lock screen) or it couldn't be said.
   */
  say?(text: string): Promise<"completed" | "stopped">;
  stopSaying?(): Promise<void>;
  /** Hands-free stops hearing until called with false, dropping recognition under way
   * (`VoiceCapture.setDeaf`); with `status().utterances`, no `final` comes for an utterance
   * begun before. */
  setDeaf?(deaf: boolean): Promise<void>;
  /** While held, the speaker's utterances (the gateway's `voice-speak`, `voice-audio`) wait
   * instead of playing, and play once let go: a spoken approval holds them from its read-back
   * to its end, so nothing talks over it or cuts it short. Its own words are always held
   * the same way while they are said. */
  holdSpeech?(held: boolean): void;
  /** What only a phone has (mobile/src/voice.ts `phone`, docs/mobile.md "Voice in the
   * background"); the shared UI drives it from one place (phoneControls.ts). */
  phone?: NativePhone;
}

/** What voice does, as the dock shows it: the phone's notification, Now Playing and Live
 * Activity say it in a word. */
export type PhoneVoiceState =
  "idle" | "listening" | "thinking" | "speaking" | "confirming";
/** A haptic: a state changed (Quiet, skip), listening began, an answer was taken, a warning. */
export type PhoneHaptic = "tick" | "listening" | "confirm" | "warning";
/** A media control: the headset's button, the lock screen's, a watch's, or (Android) the
 * background notification's Stop; `talkStart`/`talkEnd`, the button held (Android). */
export type PhoneRemoteCommand =
  "togglePlayPause" | "play" | "pause" | "stop" | "talkStart" | "talkEnd";
/** What a media control does (`remoteAction`). */
export type PhoneRemoteAction =
  | "quiet"
  | "startHandsFree"
  | "endHandsFree"
  | "talkStart"
  | "talkEnd"
  | "stop";
/** What voice does now, as `remoteAction` is told it. */
export interface PhoneRemoteContext {
  speaking: boolean;
  handsFree: boolean;
  talking?: boolean;
  /** twr is off the screen: nothing starts listening there. */
  background?: boolean;
  /** This phone's speaker is reading a reply (playing or paused in it). */
  reading?: boolean;
  /** twr fell silent a moment ago: a press then is taken as Quiet, never as a start. */
  recentlySpoke?: boolean;
}
/** What the phone offers (`capabilities`). */
export interface PhoneCapabilities {
  /** Voice can go on in the background. */
  background: boolean;
  /** Settings › Voice › Keep voice on in the background (off by default). */
  backgroundEnabled: boolean;
  /** twr is in the background now and voice goes on. */
  backgroundActive: boolean;
  /** The headset's play/pause comes as `remote` events while a session is on. */
  headsetControls: boolean;
  /** Holding the headset's button comes as `talkStart`/`talkEnd` (Android only). */
  headsetLongPress: boolean;
  haptics: boolean;
  /** iOS with Live Activities allowed. */
  liveActivity: boolean;
  /** Android: whether notifications may show (the background notification). */
  notifications?: "granted" | "denied";
}
/** The dock's state and the requests waiting, for the notification and the Live Activity. */
export interface PhoneStatus {
  state: PhoneVoiceState;
  waiting: number;
}
/** A phone's background voice, headset controls, haptics and Live Activity. */
export interface NativePhone {
  capabilities(): Promise<PhoneCapabilities>;
  setBackground(enabled: boolean): Promise<PhoneCapabilities>;
  show(status: Partial<PhoneStatus>): void;
  haptic(kind: PhoneHaptic): void;
  liveActivity: {
    start(status?: Partial<PhoneStatus>): Promise<boolean>;
    update(status?: Partial<PhoneStatus>): void;
    end(): void;
  };
  onRemote(
    callback: (
      command: PhoneRemoteCommand,
      source: "media" | "notification",
    ) => void,
  ): () => void;
  onBackground(
    callback: (state: { background: boolean; kept: boolean }) => void,
  ): () => void;
  keepsInBackground(): boolean;
  /** What voice does now as the adapter sees it, for `remoteAction` (a newer adapter). */
  remoteState?(): Partial<PhoneRemoteContext>;
  /** The adapter's own mapping of a control (mobile/src/voice.ts `remoteAction`), when it
   * hands it over; phoneControls.ts has the same rules otherwise. */
  remoteAction?(
    command: PhoneRemoteCommand,
    now: PhoneRemoteContext,
  ): PhoneRemoteAction | undefined;
}

/** A `VoiceCapture` over the platform's own recognizer. */
export function createNativeCapture(native: NativeVoice): VoiceCapture {
  let unsubscribe: (() => void) | undefined;
  const id = (value: unknown) =>
    Number.isSafeInteger(value) ? (value as number) : undefined;
  return {
    status: () => native.status(),
    async start(mode, events, hint) {
      if (mode === "one-shot")
        throw new Error(
          "One-shot voice capture is not supported by the native recognizer",
        );
      unsubscribe?.();
      unsubscribe = native.onEvent((e) => {
        if (e.type === "speechStart") events.speechStart(id(e.utterance));
        else if (e.type === "partial") events.partial?.(e.text || "");
        else if (e.type === "final")
          events.final(e.text || "", id(e.utterance));
        else if (e.type === "level") events.level?.(e.level || 0);
        else if (e.type === "error")
          events.error(e.message || "Voice failed", {
            terminal: e.background === true || e.interrupted === true,
          });
      });
      await native.start({ mode, hint });
    },
    stop: () => native.stop(),
    async cancel() {
      unsubscribe?.();
      unsubscribe = undefined;
      await native.cancel();
    },
    // Only where the platform can: without it, the session drops what was begun while deaf
    // by itself, and nothing it hears can confirm a spoken approval (no `utterances`).
    ...(native.setDeaf
      ? {
          setDeaf(deaf: boolean) {
            void native.setDeaf!(deaf).catch(() => {});
          },
        }
      : {}),
  };
}

// ---------------------------------------------------------------------------
// Transcript readings

const words = (text: string) =>
  text
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/[^a-z0-9' ]+/g, " ")
    .split(/\s+/)
    .filter(Boolean);

/** How many words a transcript has, as voice mode reads them. */
export const wordCount = (text: string) => words(text).length;

export type LocalCommand =
  | "quiet"
  | "pause"
  | "resume"
  | "skip"
  | "repeat"
  | "end"
  | "cancel"
  | "catchUp"
  | "needsMe";

const LOCAL: Record<string, LocalCommand> = {
  stop: "quiet",
  quiet: "quiet",
  "be quiet": "quiet",
  "stop talking": "quiet",
  "stop reading": "quiet",
  silence: "quiet",
  "shut up": "quiet",
  "pause reading": "pause",
  pause: "pause",
  "keep reading": "resume",
  "go on": "resume",
  continue: "resume",
  resume: "resume",
  skip: "skip",
  next: "skip",
  "next message": "skip",
  repeat: "repeat",
  "say that again": "repeat",
  "read that again": "repeat",
  "stop listening": "end",
  "end voice": "end",
  "voice off": "end",
  "never mind": "cancel",
  nevermind: "cancel",
  cancel: "cancel",
  // Briefings (docs/voice.md#briefings): answered by the hub, never sent as a message.
  "catch me up": "catchUp",
  "brief me": "catchUp",
  "what needs me": "needsMe",
};

/**
 * A transcript that is one of voice mode's own controls, said alone: it controls the audio and
 * is never sent. Anything longer ("stop the api worker") is a message for the orchestrator.
 */
export function localCommand(text: string): LocalCommand | undefined {
  const w = words(text).filter((x) => x !== "please" && x !== "twr");
  return LOCAL[w.join(" ")];
}

/**
 * Whether a transcript is the device's own voice heard back: most of its words, in order, are
 * a stretch of what was read aloud lately. Only for transcripts heard while it played.
 */
export function isLikelyEcho(text: string, spoken: string[]): boolean {
  const heard = words(text);
  if (heard.length < 2) return false;
  for (const said of spoken) {
    const source = words(said);
    let at = 0;
    let matched = 0;
    for (const word of heard) {
      const found = source.indexOf(word, at);
      // The echo may start anywhere in what was said; after that, words follow closely.
      if (found >= 0 && (matched === 0 || found - at <= 3)) {
        matched++;
        at = found + 1;
      }
    }
    if (matched / heard.length >= 0.75) return true;
  }
  return false;
}

/** What a speaker announces ([speech] read "attention", twr_core::speech::announcement). */
const ANNOUNCED = [
  "needs your permission",
  "has a question",
  "failed",
  "needs your review",
  "seems hung",
  "has no internet connection",
  "is stalled",
  "finished",
  "replied",
];

/** The sentences a speaker may announce for these threads: echoes to drop, never messages. */
export function announcements(threads: { name: string }[]): string[] {
  return [
    "twr has a question for you",
    "twr has no internet connection",
    ...threads.flatMap((t) => ANNOUNCED.map((says) => `${t.name} ${says}`)),
  ];
}

/** The words a recognizer should expect: the names of the threads ("api" is heard as "appy"). */
export function voiceHint(
  threads: { name: string; aliases?: string[] }[],
): string[] {
  const out: string[] = [];
  for (const t of threads)
    for (const n of [t.name, ...(t.aliases || [])])
      if (/^[A-Za-z0-9._][A-Za-z0-9._-]{0,63}$/.test(n) && !out.includes(n))
        out.push(n);
  return out.slice(0, 64);
}

// ---------------------------------------------------------------------------
// Voice activity

/** User-entered local spellings. Reading preferences must never prevent capture. */
export function dictationPreferences() {
  try {
    return {
      adaptive: window.localStorage.getItem("speech.adaptive") === "1",
      vocabulary: window.localStorage.getItem("speech.vocabulary") ?? "",
      quick: window.localStorage.getItem("speech.quick") === "1",
    };
  } catch {
    return { vocabulary: "", quick: false, adaptive: false };
  }
}

export function vocabularyWords(raw: string) {
  return manualWords(raw.split(/[,\s]+/), 10);
}

/** Expose the exact accepted spelling list without echoing rejected text. */
export function vocabularySummary(raw: string) {
  const words = vocabularyWords(raw);
  const skipped = raw.split(/[,\s]+/).filter(Boolean).length - words.length;
  const accepted = words.length ? words.join(", ") : "No words added";
  return skipped
    ? `${accepted} · ${skipped} skipped (invalid, repeated or over the limit)`
    : accepted;
}

/** Local spelling preferences come first, then the selected thread, matching
 * project/repository and finally other threads. Only include a repo basename. */
export function commandHints(
  threads: {
    name: string;
    aliases?: string[];
    project?: string;
    repo?: string;
  }[],
  vocabulary: string[] = [],
) {
  const active = threads[0];
  const labels = (thread: typeof active) => [
    thread.name,
    thread.project,
    thread.repo
      ?.replace(/[\\/]+$/, "")
      .split(/[\\/]/)
      .pop(),
    ...(thread.aliases ?? []).slice(0, 4),
  ];
  const nearby: string[] = [];
  const remaining: string[] = [];
  for (const thread of threads) {
    if (thread === active) continue;
    const related =
      (active.project && thread.project === active.project) ||
      (active.repo && thread.repo === active.repo);
    const bucket = related ? nearby : remaining;
    if (bucket.length < 96)
      bucket.push(...labels(thread).filter((s): s is string => !!s));
    if (nearby.length >= 96 && remaining.length >= 96) break;
  }
  return manualWords(
    [
      ...manualWords(vocabulary, 16),
      ...(active ? labels(active) : []),
      ...nearby.slice(0, 3),
      "API",
      "GitHub",
      "TypeScript",
      "Omarchy",
      "diff",
      "merge",
      "Build",
      ...nearby.slice(3),
      ...remaining,
    ],
    24,
  );
}

/** Only pause timing uses these comparisons. Never change what the recognizer said. */
export function pauseTiming(text: string): "quick" | "normal" | "unfinished" {
  const clean = text
    .trim()
    .toLowerCase()
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/’/g, "'")
    .replace(/\s+/g, " ");
  if (!clean) return "normal";
  // Keep the accented question distinct from a trailing conjunction ("hasta que").
  if (/(?:^|[\s¿])por\s+qué[?!.]?$/iu.test(text.trim().normalize("NFC")))
    return "normal";
  // Whisper often adds a full stop after a preposition, even mid-sentence.
  if (/(?:\.{2,}|…|[,;:—-])$/.test(clean)) return "unfinished";
  const words = clean.replace(/^[¿¡]|[?!.]+$/gu, "").trim();
  // Repairs and incomplete constraints are particularly easy to mistake for a
  // complete instruction on a breath. Match the end only.
  if (
    /(?:^| )(?:except|except for|as long as|without|only if|wait|actually|i mean|let me think|make sure|going to|hold on|less than|more than|salvo|excepto|a menos que|siempre que|solo si|espera|mejor dicho|o sea|quiero decir|dejame pensar|menos de|mas de|antes|despues)$/.test(
      words,
    )
  )
    return "unfinished";
  if (
    /(?:^| )(?:and|or|but|until|unless|because|if|when|before|after|then|the|of|for|to|with|from|in|not|don't|never|uh|um|y|o|pero|hasta|que|porque|cuando|antes de|despues de|de|del|en|para|con|sin|no|nunca|eh|em)$/.test(
      words,
    )
  )
    return "unfinished";

  // Only full, read-only questions get an earlier endpoint. No prefix match.
  if (
    /^(?:show (?:me )?the (?:diff|status|changes)|what time is it|what (?:changed|happened|failed)|what(?:'s| is) the (?:current )?status)$/.test(
      words,
    ) ||
    /^(?:mostra(?:me)? (?:el (?:diff|estado)|los cambios)|que (?:hora es|cambio|paso|fallo)|cual es el estado(?: actual)?)$/.test(
      words,
    )
  )
    return "quick";
  return "normal";
}

export interface VadOptions {
  /** Frame length in samples at 16 kHz (20 ms). */
  frame: number;
  /** Speech frames in a row that start an utterance. */
  startFrames: number;
  /** Silence after speech that ends it, in ms. */
  endSilenceMs: number;
  /** Longest utterance, in ms. */
  maxMs: number;
  /** Audio kept from before speech began, in ms. */
  preRollMs: number;
  /**
   * Silence kept after the last speech frame, in ms: the rest of the pause that ended an
   * utterance is cut, so the recognizer gets less audio (and a smaller window) to work on.
   */
  trailMs: number;
  /**
   * Silence after speech at which a `pause` (the utterance so far) is reported, once per
   * pause, in ms; 0: never. Less than `endSilenceMs` to be of use.
   */
  speculateMs?: number;
}

/** What `VoiceActivity.push` reports. */
export interface VoiceActivityEvent {
  /** Speech began. */
  start?: true;
  /**
   * The pause after speech reached `speculateMs`: the utterance so far, as `utterance` would
   * be if it ended now. Once per pause.
   */
  pause?: Float32Array;
  /** Speech again after a `pause` was reported: that snapshot is not the utterance. */
  resume?: true;
  /** No silence boundary before the maximum. Do not send a fragment. */
  limit?: true;
  /** The utterance ended (its trailing silence cut to `trailMs`). */
  utterance?: Float32Array;
}

/**
 * The silence that ends a hands-free utterance, in ms (`[voice] pause_ms`). Long enough for
 * a pause to think mid-sentence; 900 ms cut messages off at a comma.
 */
export const PAUSE_MS = 2000;
// Even a complete phrase can be followed by a condition. At 900 ms synthetic
// English and Spanish commands lost that clause after a one-second breath.
const QUICK_PAUSE_MS = 1500;
const UNFINISHED_PAUSE_MS = 3200;
/** `[voice] pause_ms`'s bounds. */
export const PAUSE_MS_MIN = 500;
export const PAUSE_MS_MAX = 10_000;

/**
 * How long hands-free stays deaf after the device's own voice stops: the end of a sentence
 * still in the speakers, the room's echo, a speaker's state reported a moment late.
 */
export const ECHO_TAIL_MS = 800;

export const VAD_DEFAULTS: VadOptions = {
  frame: 320,
  startFrames: 4,
  endSilenceMs: PAUSE_MS,
  maxMs: 30_000,
  preRollMs: 300,
  trailMs: 300,
};

/**
 * The pause after speech at which browser capture starts recognizing the utterance so far
 * (speculation): most pauses this long end the utterance, and its recognition is then done,
 * or under way, by the time the end-of-speech silence has passed.
 */
export const SPECULATE_MS = 600;
/** Speculation is left out when the pause that ends an utterance is not this much longer. */
export const SPECULATE_LEAD_MS = 200;
/** Recordings shorter than this (in samples, 0.25 s) are never sent to a recognizer. */
export const MIN_RECOGNIZED = 16000 * 0.25;

/**
 * An energy detector with an adaptive noise floor: speech is a frame louder than the floor by
 * a margin (raised while the device's own voice plays, so its echo rarely counts). Pure:
 * `push` takes 16 kHz samples and returns what happened.
 */
export class VoiceActivity {
  private floor = 0.004;
  private run = 0;
  private silent = 0;
  private active = false;
  private pre: Float32Array[] = [];
  private utterance: Float32Array[] = [];
  private length = 0;
  /** Samples of the utterance up to the end of its last speech frame. */
  private spoken = 0;
  /** A `pause` was reported in this pause. */
  private paused = false;
  private timing: ReturnType<typeof pauseTiming> = "normal";
  // A quiet consonant can fall below the usual energy threshold. Count only
  // sustained quiet toward an early endpoint. Noise gets the normal pause.
  private quietMs = 0;
  /** Called only for a still-current pause. Resuming cancels the early endpoint. */
  awaitPauseDraft() {
    // Until we know that a pause is safe, use the bounded continuation wait.
    // A delayed decoder should not cut off the rest of an instruction.
    if (this.paused) this.timing = "unfinished";
  }
  adaptPause(text: string, previous = "") {
    if (!this.paused) return;
    this.timing = pauseTiming(text);
    // If the pause changed the decoder's reading of earlier words, wait for
    // the configured silence. Even matching drafts can precede a qualification.
    const key = (s: string) =>
      s
        .trim()
        .toLowerCase()
        .replace(/[¿?!.]/gu, "");
    if (
      this.timing === "quick" &&
      previous &&
      !key(text).startsWith(key(previous))
    )
      this.timing = "normal";
  }
  snapshot() {
    return this.active && !this.paused ? this.joined() : undefined;
  }
  private pending = new Float32Array(0);
  guard = false;
  constructor(private options: VadOptions = VAD_DEFAULTS) {}
  /**
   * Feeds samples; returns `start` when speech began, the utterance when it ended, and with
   * `speculateMs`, `pause` and `resume` in between.
   */
  push(samples: Float32Array): VoiceActivityEvent[] {
    const out: VoiceActivityEvent[] = [];
    const joined = new Float32Array(this.pending.length + samples.length);
    joined.set(this.pending);
    joined.set(samples, this.pending.length);
    const { frame } = this.options;
    let at = 0;
    for (; at + frame <= joined.length; at += frame) {
      const f = joined.slice(at, at + frame);
      let sum = 0;
      for (const s of f) sum += s * s;
      const rms = Math.sqrt(sum / f.length);
      const margin = this.guard ? 6 : 3;
      const threshold = Math.max(
        this.floor * margin,
        this.guard ? 0.03 : 0.012,
      );
      const speech = rms > threshold;
      // The floor follows quiet frames fast and loud ones slowly.
      if (!speech)
        this.floor = this.floor * 0.95 + Math.min(rms, this.floor * 4) * 0.05;
      else this.floor = this.floor * 0.999 + rms * 0.001;
      this.floor = Math.min(Math.max(this.floor, 0.0005), 0.05);
      const frameMs = (frame / 16000) * 1000;
      if (!this.active) {
        this.pre.push(f);
        while (this.pre.length * frameMs > this.options.preRollMs)
          this.pre.shift();
        this.run = speech ? this.run + 1 : 0;
        if (this.run >= this.options.startFrames) {
          this.active = true;
          this.quietMs = 0;
          this.silent = 0;
          this.paused = false;
          this.utterance = [...this.pre];
          this.length = this.pre.length * frame;
          this.spoken = this.length;
          this.pre = [];
          out.push({ start: true });
        }
        continue;
      }
      this.quietMs = rms < 0.006 ? this.quietMs + frameMs : 0;
      this.utterance.push(f);
      this.length += frame;
      if (speech) {
        this.silent = 0;
        this.spoken = this.length;
        if (this.paused) {
          this.paused = false;
          this.timing = "normal";
          out.push({ resume: true });
        }
      } else this.silent += frameMs;
      const endMs =
        this.timing === "unfinished"
          ? Math.max(this.options.endSilenceMs, UNFINISHED_PAUSE_MS)
          : this.options.endSilenceMs;
      if (
        this.silent >= endMs ||
        (this.timing === "quick" && this.quietMs >= QUICK_PAUSE_MS)
      )
        out.push({ utterance: this.finish() });
      else if ((this.length / 16000) * 1000 >= this.options.maxMs) {
        this.finish();
        out.push({ limit: true });
      } else if (
        !speech &&
        !this.paused &&
        this.options.speculateMs &&
        this.silent >= this.options.speculateMs
      ) {
        this.paused = true;
        out.push({ pause: this.joined() });
      }
    }
    this.pending = joined.slice(at);
    return out;
  }
  /** What was heard so far, as an utterance (hands-free stopped mid-sentence). */
  flush(): Float32Array | undefined {
    return this.active ? this.finish() : undefined;
  }
  /** Drops what was heard: the pre-roll, and an utterance under way. The floor stays. */
  reset() {
    this.finish();
    this.pre = [];
    this.pending = new Float32Array(0);
  }
  get sampleCount() {
    return this.length;
  }
  /** The utterance so far, its silence after the last speech frame cut to `trailMs`. */
  private joined() {
    const keep = Math.min(
      this.length,
      this.spoken + Math.round((this.options.trailMs / 1000) * 16000),
    );
    const all = new Float32Array(keep);
    let at = 0;
    for (const f of this.utterance) {
      if (at >= keep) break;
      const part = f.length <= keep - at ? f : f.subarray(0, keep - at);
      all.set(part, at);
      at += part.length;
    }
    return all;
  }
  private finish() {
    const all = this.joined();
    this.active = false;
    this.timing = "normal";
    this.run = 0;
    this.paused = false;
    this.utterance = [];
    this.length = 0;
    this.spoken = 0;
    return all;
  }
}

// ---------------------------------------------------------------------------
// Audio helpers

/** `input` at `rate` Hz, as 16 kHz samples (averaging, enough for speech). */
export function downsample(input: Float32Array, rate: number): Float32Array {
  if (rate === 16000) return input;
  const ratio = rate / 16000;
  const out = new Float32Array(Math.floor(input.length / ratio));
  for (let i = 0; i < out.length; i++) {
    const start = Math.floor(i * ratio);
    const end = Math.min(input.length, Math.floor((i + 1) * ratio));
    let sum = 0;
    for (let j = start; j < end; j++) sum += input[j];
    out[i] = end > start ? sum / (end - start) : 0;
  }
  return out;
}

/** 16 kHz mono 16-bit PCM WAV of `samples` (what `twr voice transcribe` takes). */
export function encodeWav(samples: Float32Array): Uint8Array {
  const bytes = new Uint8Array(44 + samples.length * 2);
  const view = new DataView(bytes.buffer);
  const text = (at: number, s: string) =>
    [...s].forEach((c, i) => view.setUint8(at + i, c.charCodeAt(0)));
  text(0, "RIFF");
  view.setUint32(4, 36 + samples.length * 2, true);
  text(8, "WAVEfmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, 16000, true);
  view.setUint32(28, 32000, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  text(36, "data");
  view.setUint32(40, samples.length * 2, true);
  for (let i = 0; i < samples.length; i++) {
    const s = Math.max(-1, Math.min(1, samples[i]));
    view.setInt16(44 + i * 2, s < 0 ? s * 0x8000 : s * 0x7fff, true);
  }
  return bytes;
}

/** The longest push-to-talk recording, in seconds (`twr voice transcribe`'s limit). */
export const PUSH_MAX_SECONDS = 120;

/**
 * The browser's microphone and an external recognizer (`transcribe`): the desktop renderer.
 * Echo cancellation, noise suppression and gain control are the browser's.
 *
 * Each utterance is recognized once, in order, through one queue per capture. In hands-free
 * and one-shot captures it may be recognized earlier: once `SPECULATE_MS` of silence follows
 * speech, the utterance so far is queued for recognition (`{ speculative: true }`). If the
 * utterance ends with no speech since, that result is its `final` (the audio is the same: the
 * silence after speech is cut to `trailMs` either way); if the user talked again, it is
 * dropped and the whole utterance recognized when it ends. At most one per pause. Only with
 * a local recognizer (the last `status()`'s `local`), unless a capture asks for it
 * (`VoiceStartOptions.speculate`).
 */
export function createWebCapture(
  transcribe: (
    wav: Uint8Array,
    hint: string[],
    options: TranscribeOptions,
  ) => Promise<string>,
  status: () => Promise<VoiceCaptureStatus>,
  cloud?: CloudAPI,
  notice?: (value: CloudNotice) => void,
): VoiceCapture {
  /** A recognition of an utterance so far, for when it ends without more speech. */
  interface Speculation {
    /** The samples it recognizes. */
    length: number;
    /** The user talked again (or the utterance was dropped): never delivered. */
    stale: boolean;
    /** Its transcript; undefined: not run (stale by its turn) or it failed. */
    text: Promise<string | undefined>;
    failed?: { error: unknown };
  }
  interface Run {
    mode: VoiceMode;
    events: VoiceCaptureEvents;
    hints: string[];
    vad: VoiceActivity;
    recorded: Float32Array[];
    recordedLength: number;
    cloudId?: string;
    listening: boolean;
    lastLevel: number;
    stream?: MediaStream;
    context?: AudioContext;
    source?: MediaStreamAudioSourceNode;
    node?: ScriptProcessorNode;
    released?: Promise<void>;
    chain: Promise<void>;
    finished?: Promise<void>;
    speculation?: Speculation;
    localOnly: boolean;
    manual?: "local" | "adaptive";
    quickTurns: () => boolean;
    draftAt: number;
    draftVersion: number;
    drafting?: boolean;
    recentDraft?: string;
    /** The utterance under way (its `speechStart`'s id). */
    utterance?: number;
  }
  const offline = (): CloudReply => ({
    problem: "Cloud speech unavailable. Using local recognition.",
  });
  function cancelCloud(run: Run) {
    if (!run.cloudId) return;
    void cloud?.({ action: "cancel", id: run.cloudId }).catch(() => {});
    run.cloudId = undefined;
  }
  let current: Run | undefined;
  let pauseMs = PAUSE_MS;
  /** A local base recognizer permits local speculation. */
  let local = false;
  let deaf = false;
  let guard = false;
  /** Utterance ids, for every capture of this one. */
  let utterances = 0;
  /** Bumped as it goes deaf: a recognition queued before never gives its `final`. */
  let deafEpoch = 0;
  // Detach resources synchronously before awaiting close: an old close must never touch
  // the next run's microphone. Repeated stop/cancel calls share the same cleanup.
  const release = (run: Run): Promise<void> => {
    if (run.released) return run.released;
    run.listening = false;
    if (run.node) run.node.onaudioprocess = null;
    run.node?.disconnect();
    run.source?.disconnect();
    run.stream?.getTracks().forEach((track) => track.stop());
    run.recorded = [];
    run.recordedLength = 0;
    run.vad.reset();
    run.released = run.context?.close().catch(() => {}) || Promise.resolve();
    return run.released;
  };
  const message = (error: unknown) =>
    error instanceof Error ? error.message : String(error);
  /** Drops the speculation under way: the user talked again, or the utterance is gone. */
  const discard = (run: Run) => {
    run.draftVersion++;
    run.recentDraft = undefined;
    if (run.speculation) run.speculation.stale = true;
    run.speculation = undefined;
  };
  // One preview at a time, never a backlog. A preview is never reused as a final.
  // Bound the cost on long recordings and leave the lane for pause recognition.
  const draft = (run: Run, count: number) => {
    if (
      !run.localOnly ||
      !run.events.partial ||
      run.mode === "hands-free" ||
      run.drafting ||
      run.speculation ||
      count < run.draftAt
    )
      return;
    // Sliding window for ongoing speech. Bound both copying and decoder cost
    // on a two-minute hold. The final always gets the original full recording.
    const windowSamples = 16_000 * 12;
    const samples =
      run.mode === "push"
        ? new Float32Array(Math.min(windowSamples, run.recordedLength))
        : run.vad.snapshot()?.subarray(-windowSamples);
    if (!samples) return;
    if (run.mode === "push") {
      let end = samples.length;
      for (let i = run.recorded.length - 1; end > 0; i--) {
        const chunk = run.recorded[i];
        const n = Math.min(end, chunk.length);
        end -= n;
        samples.set(chunk.subarray(chunk.length - n), end);
      }
    }
    run.drafting = true;
    run.draftAt = count + 16_000 * 0.9;
    const version = run.draftVersion;
    const live = () =>
      current === run && run.listening && version === run.draftVersion;
    run.chain = run.chain.then(async () => {
      try {
        if (!live()) return;
        const started = performance.now();
        const text = await transcribe(encodeWav(samples), run.hints, {
          speculative: true,
          ...(run.manual
            ? {
                manual:
                  run.manual === "adaptive" ? ("preview" as const) : run.manual,
              }
            : {}),
        });
        const elapsed = performance.now() - started;
        // Back off on slower machines. Never queue a second preview behind one.
        if (elapsed > 1000) run.draftAt = Infinity;
        else
          run.draftAt = Math.max(run.draftAt, count + Math.ceil(elapsed * 32));
        if (live()) {
          const draft = count > windowSamples && text ? "… " + text : text;
          if (draft !== run.recentDraft) run.events.partial?.(draft);
          run.recentDraft = draft;
        }
      } catch {
        /* A preview is optional. */
      } finally {
        run.drafting = false;
      }
    });
  };
  /** Queues recognition of the utterance so far (`VoiceActivity`'s `pause`). */
  const speculate = (run: Run, samples: Float32Array) => {
    const previous = run.recentDraft;
    discard(run);
    if (samples.length < MIN_RECOGNIZED) return;
    if (run.quickTurns()) run.vad.awaitPauseDraft();
    const speculation: Speculation = {
      length: samples.length,
      stale: false,
      text: Promise.resolve(undefined),
    };
    const epoch = deafEpoch;
    speculation.text = run.chain.then(async () => {
      if (current !== run || speculation.stale || epoch !== deafEpoch)
        return undefined;
      try {
        const text = await transcribe(encodeWav(samples), run.hints, {
          speculative: true,
          ...(run.manual ? { manual: run.manual } : {}),
        });
        if (
          current === run &&
          run.listening &&
          run.speculation === speculation &&
          !speculation.stale &&
          epoch === deafEpoch
        ) {
          run.vad.adaptPause(run.quickTurns() ? text : "", previous);
          if (run.mode === "one-shot") run.events.partial?.(text);
        }
        return text;
      } catch (error) {
        if (run.speculation === speculation && !speculation.stale)
          run.vad.adaptPause("");
        // A rejected second pass must not get another attempt on identical audio.
        if (run.manual === "adaptive") speculation.failed = { error };
        // The ordinary recognizer may retry once at the end of the pause.
        return undefined;
      }
    });
    run.chain = speculation.text.then(() => {});
    run.speculation = speculation;
  };
  const recognize = (run: Run, samples: Float32Array) => {
    const speculation = run.speculation;
    run.speculation = undefined;
    const reuse =
      speculation && !speculation.stale && speculation.length === samples.length
        ? speculation
        : undefined;
    if (speculation && !reuse) speculation.stale = true;
    const utterance = run.utterance;
    run.utterance = undefined;
    // Going deaf drops it, even once queued: what was heard before the device's own voice
    // never comes after it (docs/voice.md, "In the apps").
    const epoch = deafEpoch;
    const live = () => current === run && epoch === deafEpoch;
    // Each run has its own queue so a cancelled inference cannot block its replacement.
    run.chain = run.chain.then(async () => {
      if (!live()) return;
      try {
        let text = reuse ? await reuse.text : undefined;
        if (reuse?.failed) throw reuse.failed.error;
        if (!live()) return;
        // A speculative local result can serve as fallback, never as a second final.
        if (
          cloud &&
          run.cloudId &&
          run.manual &&
          samples.length >= MIN_RECOGNIZED
        ) {
          const result = await cloud({
            action: "finish",
            id: run.cloudId,
            wav: encodeWav(samples),
          }).catch(offline);
          if (!live()) return;
          if (result.text) text = result.text;
          else if (result.problem) notice?.({ problem: result.problem });
        }
        text ??=
          samples.length < MIN_RECOGNIZED
            ? ""
            : await transcribe(encodeWav(samples), run.hints, {
                speculative: false,
                ...(run.manual ? { manual: run.manual } : {}),
                ...(run.localOnly ? { localOnly: true } : {}),
              });
        if (live()) run.events.final(text, utterance);
      } catch (error) {
        if (live()) run.events.error(message(error));
      }
    });
    return run.chain;
  };
  const finish = (run: Run, samples?: Float32Array) => {
    if (run.finished) return run.finished;
    // Release before inference and before final, including the automatically ended path.
    run.finished = release(run)
      .then(async () => {
        if (samples && current === run && run.mode === "one-shot")
          run.events.ended?.();
        if (samples) recognize(run, samples);
        else discard(run);
        await run.chain;
      })
      .finally(() => cancelCloud(run));
    return run.finished;
  };
  return {
    async status() {
      const s = await status();
      if (s.pauseMs) pauseMs = clampPause(s.pauseMs);
      local = s.local === true;
      // Each final names its utterance, and going deaf drops what is queued.
      return { ...s, utterances: true };
    },
    async start(mode, events, hint, options = {}) {
      const previous = current;
      // Not a number (undefined included): the configured pause.
      const endSilenceMs = Number.isFinite(options.endSilenceMs)
        ? clampPause(options.endSilenceMs!)
        : pauseMs;
      const speculating =
        mode !== "push" &&
        (options.speculate ?? local) &&
        endSilenceMs >= SPECULATE_MS + SPECULATE_LEAD_MS;
      const vad = new VoiceActivity({
        ...VAD_DEFAULTS,
        endSilenceMs,
        speculateMs: speculating ? SPECULATE_MS : 0,
      });
      vad.guard = guard;
      const run: Run = {
        mode,
        events,
        hints:
          local && mode !== "hands-free" && options.manualHints
            ? manualWords(options.manualHints, 24)
            : [...hint],
        localOnly: local,
        manual:
          local && mode !== "hands-free" && options.manualHints
            ? (options.adaptive ?? dictationPreferences().adaptive)
              ? "adaptive"
              : "local"
            : undefined,
        quickTurns: () =>
          run.localOnly &&
          (typeof options.quickTurns === "function"
            ? options.quickTurns()
            : !!options.quickTurns),
        draftAt: options.speculate === false ? Infinity : 16_000 * 0.95,
        draftVersion: 0,
        vad,
        recorded: [],
        recordedLength: 0,
        listening: true,
        lastLevel: 0,
        chain: Promise.resolve(),
      };
      current = run;
      notice?.({});
      if (previous) {
        cancelCloud(previous);
        await release(previous);
      }
      if (current !== run || !run.listening) return;
      try {
        if (run.manual && cloud) {
          const reply = await cloud({ action: "begin" }).catch(offline);
          run.cloudId = reply.id;
          if (current !== run || !run.listening) {
            cancelCloud(run);
            return;
          }
          notice?.({ provider: reply.provider, problem: reply.problem });
        }
        const stream = await navigator.mediaDevices.getUserMedia({
          audio: {
            channelCount: 1,
            echoCancellation: true,
            noiseSuppression: true,
            autoGainControl: true,
          },
        });
        // Permission can resolve after cancellation, stop, or a replacement start.
        if (current !== run || !run.listening) {
          stream.getTracks().forEach((track) => track.stop());
          return;
        }
        run.stream = stream;
        const context = (run.context = new AudioContext());
        const source = (run.source = context.createMediaStreamSource(stream));
        const node = (run.node = context.createScriptProcessor(4096, 1, 1));
        const rate = context.sampleRate;
        node.onaudioprocess = (event) => {
          if (current !== run || !run.listening) return;
          const samples = downsample(event.inputBuffer.getChannelData(0), rate);
          let peak = 0;
          for (const s of samples) peak = Math.max(peak, Math.abs(s));
          const now = performance.now();
          const vadDeaf = deaf && mode !== "push";
          if (now - run.lastLevel > 100) {
            run.lastLevel = now;
            events.level?.(vadDeaf ? 0 : Math.min(1, peak * 2));
          }
          if (current !== run || !run.listening) return;
          if (mode === "push") {
            if (
              run.recordedLength + samples.length >
              16000 * PUSH_MAX_SECONDS
            ) {
              cancelCloud(run);
              void release(run);
              events.error(
                "Dictation limit reached. Try a shorter recording.",
                { terminal: true },
              );
              return;
            }
            run.recorded.push(samples);
            run.recordedLength += samples.length;
            draft(run, run.recordedLength);
            return;
          }
          // The device's own voice never reaches the detector, including its floor.
          if (vadDeaf) return;
          for (const happened of vad.push(samples)) {
            if (current !== run || !run.listening) break;
            if (happened.start) {
              discard(run);
              run.utterance = ++utterances;
              events.speechStart(run.utterance);
            }
            if (current !== run || !run.listening) break;
            if (happened.limit) {
              discard(run);
              cancelCloud(run);
              void release(run);
              events.error(
                "Speech exceeded 30 seconds without a pause. Nothing from this turn was sent.",
                { terminal: true },
              );
              break;
            }
            if (happened.resume) {
              discard(run);
              if (mode === "one-shot") events.partial?.("");
            }
            if (happened.pause) speculate(run, happened.pause);
            if (happened.utterance) {
              if (mode === "one-shot") {
                void finish(run, happened.utterance);
                break;
              }
              recognize(run, happened.utterance);
            }
          }
          if (run.listening) draft(run, vad.sampleCount);
        };
        source.connect(node);
        // A processor only runs connected to an output; it writes silence there.
        node.connect(context.destination);
        if (mode === "push") {
          run.utterance = ++utterances;
          events.speechStart(run.utterance);
        }
      } catch (error) {
        cancelCloud(run);
        const live = current === run && run.listening;
        await release(run);
        if (live && current === run) throw error;
      }
    },
    async stop() {
      const run = current;
      if (!run) return;
      if (!run.finished) {
        let samples: Float32Array | undefined;
        if (run.mode === "push") {
          samples = new Float32Array(run.recordedLength);
          let at = 0;
          for (const chunk of run.recorded) {
            samples.set(chunk, at);
            at += chunk.length;
          }
        } else samples = run.vad.flush();
        finish(run, samples);
      }
      await run.finished;
    },
    async cancel() {
      const run = current;
      current = undefined;
      if (run) {
        cancelCloud(run);
        discard(run);
        await release(run);
      }
    },
    setEchoGuard(playing) {
      guard = playing;
      if (current) current.vad.guard = playing;
    },
    setDeaf(on) {
      if (on && !deaf) {
        // What was heard so far never comes: the utterance under way, and any queued.
        deafEpoch++;
        if (current) {
          current.vad.reset();
          current.utterance = undefined;
          discard(current);
        }
      }
      deaf = on;
    },
  };
}

/** A `pause_ms` within its bounds; anything else is the default. */
export function clampPause(ms: number): number {
  if (!Number.isFinite(ms)) return PAUSE_MS;
  return Math.min(PAUSE_MS_MAX, Math.max(PAUSE_MS_MIN, Math.round(ms)));
}

// ---------------------------------------------------------------------------
// The session

export interface VoiceSubmitResult {
  action?: string;
  heard?: string;
  reason?: string;
  [key: string]: unknown;
}

/** What a transcript heard while a spoken approval waits became (SpokenApprovals.heard):
 * false, no approval waits after all. */
export type ConfirmHeard = "dropped" | "cancelled" | "sent" | false;

/** What a spoken approval is told of the utterance it hears (`confirmHeard`). */
export interface ConfirmUtterance {
  /** When it began (a monotonic clock, `performance.now()`); undefined when the capture
   * can't vouch for it, which a spoken approval takes as before its window. */
  startedAt?: number;
  /** This device's own words (a read-back, a briefing, a notice) were being said while it
   * was: its echo may be in it. */
  overOwnVoice: boolean;
}

/** The clock utterances and spoken approvals' windows are measured with. */
export const monotonicNow = () => performance.now();

/** This device saying twr's own words (OwnVoice): a read-back, a briefing. */
export interface OwnVoiceLike {
  /** A control said while it reads; false: nothing of its own was being said. */
  control(control: "quiet" | "pause" | "resume" | "skip" | "repeat"): boolean;
}

export interface VoiceSessionDeps {
  capture: VoiceCapture;
  speaker?: VoiceSpeaker;
  /** Sends a transcript to the orchestrator (`say` with `voice: true`). */
  submit(text: string): Promise<VoiceSubmitResult>;
  /** Adds push-to-talk text to the composer, retaining its speech provenance. */
  draft(text: string): void;
  /** Reads the last orchestrator message aloud again. */
  repeat?(): Promise<void>;
  /** Readies the microphone (recognizer set up, access granted); false: not now. */
  prepare?(mode: "push" | "hands-free"): Promise<boolean>;
  hint(): string[];
  manualHints?(): string[];
  quickTurns?(): boolean;
  /** What was read aloud lately (the orchestrator's last messages), for echo checks. */
  spoken(): string[];
  /** What this device said lately in twr's own words (read-backs, briefings): echoes only
   * of an utterance said while it spoke. */
  ownSpoken?(): string[];
  /** A monotonic clock in ms (`performance.now()`): when utterances began. */
  now?(): number;
  onChange(state: VoiceSessionState): void;
  /**
   * A hand-back of a spoken message (`say`'s `{action: "confirm"}`): true when it became a
   * spoken approval waiting for its confirmation (SpokenApprovals.handBack), so it is not
   * offered for review and what this session paused stays paused until it is over.
   */
  handBack?(
    result: VoiceSubmitResult,
    text: string,
    how: { overSpeaker: boolean },
  ): boolean;
  /** Whether a spoken approval waits for its confirmation now. */
  confirming?(): boolean;
  /** A transcript while one waits: only the confirmation, "never mind", Quiet and "stop
   * listening" mean anything then (SpokenApprovals.heard). `startedAt` (the `now` clock):
   * when the utterance began, only where the capture vouches for it (its `speechStart`
   * named the same utterance as its `final`); `overOwnVoice`: this device's own words were
   * being said while it was. */
  confirmHeard?(
    text: string,
    utterance: ConfirmUtterance,
  ): Promise<ConfirmHeard>;
  /** "Catch me up", "what needs me" said alone: a briefing, never a message. */
  briefing?(kind: "catchUp" | "needsMe"): void;
  /** This device's own words being said (a briefing): Skip, Repeat and Quiet are theirs. */
  own?: OwnVoiceLike;
}

export interface VoiceSessionState {
  phase: VoicePhase;
  mode: VoiceMode;
  level: number;
  partial: string;
  /** The last thing heard, and what became of it. */
  heard?: {
    text: string;
    outcome:
      | "draft"
      | "sent"
      | "confirm"
      | "control"
      | "echo"
      | "empty"
      /** Sent to the hub as a spoken approval's confirmation. */
      | "answer";
  };
  /** A transcript the hub handed back to confirm (it reads as an answer or a mode change). */
  confirm?: { text: string; reason: string };
  error?: string;
  speaker?: SpeakerState;
  /**
   * Hands-free is not listening now: the device's own voice is being read aloud (or just
   * was), and what the microphone hears is its echo.
   */
  deaf?: boolean;
}

export interface VoiceSessionOptions {
  /**
   * Hands-free keeps listening while replies are read aloud, so talking interrupts them
   * (`[voice] listen_while_speaking`). Off: it stops listening until they end.
   */
  listenWhileSpeaking: boolean;
  /** How long it stays deaf after they end, in ms. */
  echoTailMs: number;
}

/**
 * Voice mode's state machine. Push-to-talk: `press` starts recording, `release` transcribes it into the composer.
 * Hands-free: `begin` listens until `end`, one message per utterance. While the device's own
 * voice reads a reply, and for `echoTailMs` after, hands-free does not listen (its echo would be
 * sent as a message); a user already talking when a reply starts holds the reply until what
 * they said is handled. With `listenWhileSpeaking`, and in push to talk, the device's own voice
 * is paused at once when speech starts (barge-in), without waiting for the hub. A transcript is
 * a local control (`quiet`, `skip`), the device's own echo (dropped), or a message.
 */
export class VoiceSession {
  private s: VoiceSessionState = {
    phase: "off",
    mode: "push",
    level: 0,
    partial: "",
  };
  /** Whether this session paused the speaker (and so may resume it). */
  private held = false;
  /** The hold is the user talking over the voice (barge-in): a message sent goes past it. */
  private barged = false;
  /** Utterances begun while deaf: their transcripts are dropped. */
  private dropping = 0;
  /** Deaf until this time (ms, `Date.now()`); Infinity while the voice plays. */
  private deafUntil = 0;
  private deafTimer?: ReturnType<typeof setTimeout>;
  options: VoiceSessionOptions = {
    listenWhileSpeaking: false,
    echoTailMs: ECHO_TAIL_MS,
  };
  /** Utterances begun (speech started) and not yet handled: the hold lasts until none is. */
  private pending = 0;
  /** Each utterance begun and not yet recognized: its id (from a capture that names them)
   * and when it began (`now`). */
  private starts: { id?: number; at: number }[] = [];
  /** Utterances (by id) begun while deaf, or cut as it went deaf: their finals are dropped. */
  private droppedIds = new Set<number>();
  /** When it last heard again after being deaf (`now`): nothing begun before counts. */
  private lastDeafEnd = -Infinity;
  /** Whether this device's own words were being said while these utterances were. */
  private heardOverOwn = false;
  /** This device says twr's own words (OwnVoice); `ownStrict`: a read-back, which keeps
   * hands-free deaf whatever its options, and for the echo tail after (`strictTail`). */
  private ownPlaying = false;
  private ownStrict = false;
  private strictTail = false;
  /** A spoken approval keeps the speaker this session paused paused until it is over. */
  private kept = false;
  /** A message was sent while the speaker was held: it goes past what it was reading. */
  private sentWhileHeld = false;
  /** Whether the speaker played (or may have) while these utterances were spoken. */
  private heardWhilePlaying = false;
  /** The microphone is being opened; a release meanwhile is kept for when it is. */
  private starting = false;
  private ending = 0;
  private releaseWanted = false;
  private busy = Promise.resolve();
  /** Invalidates callbacks and queued recognition when the context ends. */
  private generation = 0;
  constructor(private deps: VoiceSessionDeps) {}
  private now() {
    return this.deps.now?.() ?? monotonicNow();
  }
  get state() {
    return this.s;
  }
  private set(patch: Partial<VoiceSessionState>) {
    this.s = { ...this.s, ...patch };
    this.deps.onChange(this.s);
  }
  /** Whether a recording can start now (none is being made, recognized or sent). */
  get idle() {
    return (
      !this.starting &&
      this.ending === 0 &&
      this.pending === 0 &&
      ["off", "ready", "error"].includes(this.s.phase)
    );
  }
  /** What the device's speaker reports. */
  speakerState(state: SpeakerState) {
    this.set({ speaker: state });
    this.deps.capture.setEchoGuard?.(
      Boolean(state.unknown) || (state.playing && !state.paused),
    );
    this.updateDeaf();
  }
  /**
   * Changes the options and applies them at once: turning `listenWhileSpeaking` off while a
   * reply plays deafens hands-free now (and for the echo tail after), not at the speaker's
   * next report.
   */
  setOptions(patch: Partial<VoiceSessionOptions>) {
    this.options = { ...this.options, ...patch };
    this.updateDeaf();
  }
  /** Whether hands-free stops listening while the device's own voice plays: unless it
   * listens while speaking, and always for a read-back (its echo tail too) and while a
   * spoken approval waits for its confirmation. */
  private get gated() {
    return (
      this.s.mode === "hands-free" &&
      this.s.phase !== "off" &&
      (!this.options.listenWhileSpeaking || this.strict)
    );
  }
  private get strict() {
    return this.ownStrict || this.strictTail || !!this.deps.confirming?.();
  }
  /**
   * This device says twr's own words (OwnVoice): hands-free doesn't hear them, and for the
   * echo tail after. `strict` (a spoken approval's read-back, which says the confirmation
   * phrase itself): not even with `listenWhileSpeaking`.
   */
  ownVoice(state: { playing: boolean; strict: boolean }) {
    const wasStrict = this.ownStrict;
    this.ownPlaying = state.playing;
    this.ownStrict = state.playing && state.strict;
    if (wasStrict && !this.ownStrict) this.strictTail = true;
    this.updateDeaf();
  }
  /**
   * Hands-free goes deaf while this device's voice plays (one it can see: a speaker of this
   * computer standing by can't tell, and the echo check stays its guard), and for the echo
   * tail after. A user already talking when it starts holds it instead.
   */
  private updateDeaf() {
    const sp = this.s.speaker;
    const playing =
      Boolean(sp && !sp.unknown && sp.playing && !sp.paused) || this.ownPlaying;
    if (!this.gated) {
      this.listenAgain();
      return;
    }
    if (playing) {
      if (this.deafUntil === Infinity) return;
      // Its own words can't wait for the user (nor be paused): deaf at once.
      if (this.pending > 0 && !this.ownPlaying) {
        // The user spoke first: the reply waits until what they said is handled. (Deafening
        // the microphone now would drop their utterance half heard.)
        if (!this.held && this.deps.speaker) {
          this.held = true;
          this.barged = false;
          void this.deps.speaker.control("pause").catch(() => {});
        }
        return;
      }
      clearTimeout(this.deafTimer);
      this.deafTimer = undefined;
      this.deafUntil = Infinity;
      if (this.ownPlaying && this.starts.length) {
        // Utterances under way as its own words start are cut: a capture that goes deaf
        // drops them (no transcript follows); one that can't has theirs dropped as they come
        // (by their id where it names them).
        const cut = this.starts;
        this.starts = [];
        this.pending = Math.max(0, this.pending - cut.length);
        for (const start of cut)
          if (start.id !== undefined) this.droppedIds.add(start.id);
          else if (!this.deps.capture.setDeaf) this.dropping++;
      }
      this.deps.capture.setDeaf?.(true);
      if (!this.s.deaf)
        this.set({
          deaf: true,
          partial: "",
          ...(this.s.phase === "hearing" && this.pending === 0
            ? { phase: this.after() }
            : {}),
        });
      return;
    }
    if (this.deafUntil !== Infinity) return;
    // It stopped: the end of its echo is still in the room.
    const tail = Math.max(0, this.options.echoTailMs);
    this.deafUntil = Date.now() + tail;
    clearTimeout(this.deafTimer);
    this.deafTimer = setTimeout(() => this.listenAgain(), tail);
  }
  /** Hands-free hears again. */
  private listenAgain() {
    this.strictTail = false;
    clearTimeout(this.deafTimer);
    this.deafTimer = undefined;
    if (this.deafUntil !== 0) this.lastDeafEnd = this.now();
    this.deafUntil = 0;
    this.deps.capture.setDeaf?.(false);
    if (this.s.deaf) this.set({ deaf: false });
  }
  private get deaf() {
    return this.gated && Date.now() < this.deafUntil;
  }
  private events(): VoiceCaptureEvents {
    const generation = this.generation;
    const current = () => generation === this.generation;
    return {
      speechStart: (utterance) => {
        if (current()) this.speechStarted(utterance);
      },
      partial: (text) => {
        if (current() && this.dropping === 0 && !this.deaf)
          this.set({ partial: text });
      },
      level: (level) => {
        if (current()) this.set({ level: this.deaf ? 0 : level });
      },
      final: (text, utterance) => {
        if (!current()) return;
        const start = this.startOf(utterance);
        if (start === "drop") return;
        // Begun before it last heard again, or (a counted one) heard while deaf: like any
        // utterance begun while deaf, dropped; its count goes.
        if (start && (start.at < this.lastDeafEnd || this.deaf)) {
          this.busy = this.busy.then(() => {
            if (current()) return this.done({});
          });
          return;
        }
        this.busy = this.busy.then(() => {
          if (current())
            return this.heard(text, generation, {
              // Only a start the capture tied to this utterance vouches for when it began.
              startedAt:
                start && start.id !== undefined && start.id === utterance
                  ? start.at
                  : undefined,
              overOwnVoice: this.heardOverOwn,
            });
        });
      },
      error: (message, info) => {
        if (!current()) return;
        if (this.dropping > 0) this.dropping--;
        else this.starts.shift();
        this.busy = this.busy.then(() => {
          if (current()) return this.failed(message, info?.terminal === true);
        });
      },
    };
  }
  /**
   * Which begun utterance a final is: by its id where the capture names it, else the oldest.
   * "drop": begun (or still heard) while deaf, or cut as it went deaf, or no utterance of
   * this session's: the device's own voice, or the end of it.
   */
  private startOf(
    utterance: number | undefined,
  ): { id?: number; at: number } | undefined | "drop" {
    if (utterance !== undefined) {
      if (this.droppedIds.delete(utterance)) return "drop";
      const at = this.starts.findIndex((s) => s.id === utterance);
      if (at < 0) return "drop";
      return this.starts.splice(at, 1)[0];
    }
    // A capture that names its utterances never gives an unnamed final: no utterance of
    // this session's, and it takes no other one's start.
    if (this.starts[0]?.id !== undefined) return "drop";
    // A capture that doesn't name them: one dropped for each begun while deaf.
    if (this.dropping > 0) {
      this.dropping--;
      return "drop";
    }
    // Heard while deaf, with nothing begun while deaf to count against: no utterance of
    // this session's (it began before, and was cut).
    if (this.deaf) return "drop";
    return this.starts.shift();
  }
  private speechStarted(utterance?: number) {
    if (this.deaf || this.dropping > 0) {
      if (utterance !== undefined) this.droppedIds.add(utterance);
      else this.dropping++;
      return;
    }
    this.pending++;
    this.starts.push({ id: utterance, at: this.now() });
    const sp = this.s.speaker;
    // A speaker this device can't see (another one of this computer speaks for it) may be
    // playing: it is paused all the same, and what is heard is checked for its echo.
    const playing = Boolean(sp?.unknown) || Boolean(sp?.playing && !sp.paused);
    if (playing) this.heardWhilePlaying = true;
    if (this.ownPlaying) this.heardOverOwn = true;
    if (playing && !this.held && this.deps.speaker) {
      this.held = true;
      this.barged = true;
      void this.deps.speaker.control("pause").catch(() => {});
    }
    this.set({ phase: "hearing", partial: "" });
  }
  private after(): VoicePhase {
    if (this.s.phase === "off") return "off";
    if (this.pending > 0) return "hearing";
    return this.s.mode === "hands-free" ? "listening" : "ready";
  }
  /** One utterance is handled: once none is left, the speaker this session paused goes on. */
  private async done(patch: Partial<VoiceSessionState>) {
    const generation = this.generation;
    this.pending = Math.max(0, this.pending - 1);
    if (this.pending === 0) {
      await this.letGo(this.sentWhileHeld);
      this.sentWhileHeld = false;
      this.heardWhilePlaying = false;
      this.heardOverOwn = false;
    }
    if (generation !== this.generation) return;
    this.set({ partial: "", ...patch, phase: patch.phase || this.after() });
    if (this.s.phase === "off") this.listenAgain();
  }
  private async failed(message: string, terminal = false) {
    if (this.s.mode === "push") {
      const generation = ++this.generation;
      await this.deps.capture.cancel().catch(() => {});
      if (generation !== this.generation) return;
    }
    if (terminal && this.s.mode === "hands-free") {
      // Listening ended for good (the app left the screen, an interruption): so does the
      // session, and what waited on it (a spoken approval) with it.
      await this.end();
      this.set({ error: message });
      return;
    }
    await this.done({ phase: "error", error: message });
  }
  private async heard(
    raw: string,
    generation: number,
    utterance: ConfirmUtterance = { overOwnVoice: false },
  ) {
    const text = raw.trim();
    if (!text) {
      await this.done({ heard: undefined });
      return;
    }
    // The replies read aloud heard back (a speaker of this computer it can't see too), and
    // this device's own words, only by an utterance said while they were.
    if (
      (this.heardWhilePlaying && isLikelyEcho(text, this.deps.spoken())) ||
      (utterance.overOwnVoice &&
        isLikelyEcho(text, this.deps.ownSpoken?.() ?? []))
    ) {
      await this.done({ heard: { text, outcome: "echo" } });
      return;
    }
    // Dictation is literal text, including words such as "stop" and "cancel".
    if (this.s.mode === "push") {
      this.deps.draft(text);
      await this.done({ heard: { text, outcome: "draft" }, error: undefined });
      return;
    }
    const control = localCommand(text);
    // A spoken approval waits: only its confirmation, "never mind", Quiet and "stop
    // listening" mean anything now. Anything else goes to the hub as heard, which answers
    // only the exact phrase.
    if (
      this.deps.confirming?.() &&
      this.deps.confirmHeard &&
      control !== "quiet" &&
      control !== "end"
    ) {
      const outcome = await this.deps.confirmHeard(text, utterance);
      if (generation !== this.generation) return;
      if (outcome !== false) {
        await this.done({
          heard: {
            text,
            outcome:
              outcome === "dropped"
                ? "echo"
                : outcome === "cancelled"
                  ? "control"
                  : "answer",
          },
        });
        return;
      }
    }
    if (control) {
      await this.applyControl(control);
      if (generation !== this.generation) return;
      await this.done({
        heard: { text, outcome: "control" },
        ...(control === "end" ? { phase: "off" as VoicePhase } : {}),
      });
      return;
    }
    if (this.pending <= 1) this.set({ phase: "sending", partial: "" });
    try {
      const result = await this.deps.submit(text);
      if (generation !== this.generation) return;
      if (
        result.action === "confirm" &&
        // Said while a speaker played, or one this device can't see ran: what it heard may
        // be that speaker's voice.
        this.deps.handBack?.(result, text, {
          overSpeaker: this.heardWhilePlaying,
        })
      ) {
        // A spoken approval: its read-back is said now, and what this session paused for
        // the user waits until it is over.
        this.keepHold();
        await this.done({
          heard: { text, outcome: "confirm" },
          confirm: undefined,
        });
        return;
      }
      if (result.action === "confirm") {
        // Nothing was sent: what was being read goes on.
        await this.done({
          confirm: { text, reason: result.reason || "" },
          heard: { text, outcome: "confirm" },
        });
        return;
      }
      // The message moves the conversation on: what the user talked over is not resumed.
      this.sentWhileHeld = this.held && this.barged;
      await this.done({
        heard: { text, outcome: "sent" },
        confirm: undefined,
        error: undefined,
      });
    } catch (error) {
      if (generation !== this.generation) return;
      await this.failed(error instanceof Error ? error.message : String(error));
    }
  }
  private async applyControl(control: LocalCommand) {
    const speaker = this.deps.speaker;
    // Each of these decides what the speaker does next: the hold is over.
    const own = () => {
      this.held = false;
      this.barged = false;
      this.sentWhileHeld = false;
    };
    // A briefing being said takes Skip, Repeat, Pause and Go on; Quiet stops it too.
    const mine = this.deps.own;
    switch (control) {
      case "quiet":
        own();
        mine?.control("quiet");
        await speaker?.control("stop");
        await speaker?.control("resume");
        break;
      case "pause":
        own();
        if (mine?.control("pause")) break;
        await speaker?.control("pause");
        break;
      case "resume":
        own();
        if (mine?.control("resume")) break;
        await speaker?.control("resume");
        break;
      case "skip":
        own();
        if (mine?.control("skip")) break;
        await speaker?.control("skip");
        await speaker?.control("resume");
        break;
      case "repeat":
        own();
        if (mine?.control("repeat")) break;
        await this.deps.repeat?.();
        await speaker?.control("resume");
        break;
      case "catchUp":
      case "needsMe":
        this.deps.briefing?.(control);
        break;
      case "cancel":
        this.set({ confirm: undefined });
        break;
      case "end":
        await this.deps.capture.cancel();
        break;
    }
  }
  /** A spoken approval began: the speaker this session paused for the user stays paused
   * until `releaseKept` (it would talk over the read-back and the confirmation). */
  private keepHold() {
    if (!this.held) return;
    this.held = false;
    this.barged = false;
    this.kept = true;
  }
  /** The spoken approval is over: the speaker it kept paused goes on. */
  releaseKept() {
    if (!this.kept) return;
    this.kept = false;
    void this.deps.speaker?.control("resume").catch(() => {});
  }
  /** Something it has to say is over: hands-free listens again after the echo tail (a
   * spoken approval that ended may have kept it deaf). */
  recheck() {
    this.updateDeaf();
  }
  /** Resumes the speaker this session paused; `skip`: past the message it was reading. */
  private async letGo(skip: boolean) {
    if (!this.held || !this.deps.speaker) return;
    this.held = false;
    this.barged = false;
    if (skip) await this.deps.speaker.control("skip").catch(() => {});
    await this.deps.speaker.control("resume").catch(() => {});
  }
  /** Each new hands-free session enables live reading; toolbar-off during it stays off. */
  private async startSpeaker() {
    if (!this.deps.speaker) return;
    const generation = this.generation;
    try {
      await this.deps.speaker.live(true);
    } catch (error) {
      if (generation !== this.generation) return;
      // An older gateway or a missing engine: voice still sends, nothing is read aloud here.
      this.set({
        error:
          "Replies are not read aloud on this device: " +
          (error instanceof Error ? error.message : String(error)),
      });
    }
  }
  /** Push-to-talk pressed. Refused while a recording is made, recognized or sent. */
  async press() {
    if (!this.idle) return;
    this.starting = true;
    this.releaseWanted = false;
    const generation = ++this.generation;
    const previous = this.s.phase;
    this.set({ mode: "push", phase: "hearing", error: undefined, partial: "" });
    try {
      if (this.deps.prepare && !(await this.deps.prepare("push"))) {
        if (generation !== this.generation) {
          this.starting = false;
          this.set({});
          return;
        }
        this.starting = false;
        this.set({ phase: previous === "error" ? "off" : previous });
        return;
      }
      if (generation !== this.generation) {
        this.starting = false;
        this.set({});
        return;
      }
      await this.deps.capture.start(
        "push",
        this.events(),
        this.deps.hint(),
        this.deps.manualHints
          ? { manualHints: this.deps.manualHints() }
          : undefined,
      );
      if (generation !== this.generation) {
        await this.deps.capture.cancel();
        this.starting = false;
        this.set({});
        return;
      }
    } catch (error) {
      this.starting = false;
      if (generation !== this.generation) {
        this.set({});
        return;
      }
      this.pending = 0;
      await this.letGo(false);
      if (generation !== this.generation) return;
      this.set({
        phase: "error",
        error: error instanceof Error ? error.message : String(error),
      });
      return;
    }
    this.starting = false;
    if (this.releaseWanted) await this.release();
  }
  /** Push-to-talk released: what was said is recognized and drafted. */
  async release() {
    if (this.starting) {
      this.releaseWanted = true;
      return;
    }
    if (this.s.mode !== "push" || this.s.phase !== "hearing") return;
    const generation = this.generation;
    this.set({ phase: "transcribing" });
    try {
      await this.deps.capture.stop();
      await this.busy;
    } catch (error) {
      if (generation !== this.generation) return;
      await this.failed(error instanceof Error ? error.message : String(error));
    }
  }
  /** A hands-free session: listens until `end`. */
  async begin() {
    if (!this.idle) return;
    this.starting = true;
    const generation = ++this.generation;
    this.set({
      mode: "hands-free",
      phase: "listening",
      error: undefined,
      partial: "",
    });
    this.dropping = 0;
    this.starts = [];
    this.droppedIds.clear();
    this.listenAgain();
    try {
      if (this.deps.prepare && !(await this.deps.prepare("hands-free"))) {
        if (generation !== this.generation) return;
        this.set({ phase: "off" });
        return;
      }
      if (generation !== this.generation) return;
      await this.startSpeaker();
      if (generation !== this.generation) return;
      await this.deps.capture.start(
        "hands-free",
        this.events(),
        this.deps.hint(),
        this.deps.quickTurns ? { quickTurns: this.deps.quickTurns } : undefined,
      );
      if (generation !== this.generation) {
        await this.deps.capture.cancel();
        return;
      }
      // A reply may be read aloud already.
      this.updateDeaf();
    } catch (error) {
      if (generation !== this.generation) return;
      this.set({
        phase: "error",
        error: error instanceof Error ? error.message : String(error),
      });
    } finally {
      this.starting = false;
      this.set({});
    }
  }
  /** Ends a session (hands-free) or drops a recording (push). */
  async end() {
    this.ending++;
    ++this.generation;
    this.set({
      phase: "off",
      level: 0,
      partial: "",
      confirm: undefined,
      heard: undefined,
      error: undefined,
    });
    this.releaseWanted = false;
    try {
      await this.deps.capture.cancel();
    } finally {
      this.pending = 0;
      this.dropping = 0;
      this.starts = [];
      this.droppedIds.clear();
      this.releaseKept();
      this.sentWhileHeld = false;
      await this.letGo(false);
      this.ending--;
      this.set({ phase: "off", level: 0, partial: "" });
      this.listenAgain();
    }
  }
  /** Drops the transcript waiting for confirmation. */
  dismissConfirm() {
    this.set({ confirm: undefined });
  }
}

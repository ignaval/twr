// The phone's half of voice mode (docs/mobile.md, Voice). The platform's own recognizer
// (iOS Speech, Android SpeechRecognizer) hears the user; the text goes to the orchestrator
// through `say` like a typed message. Replies are read aloud by a speaker the gateway runs
// for this phone on the hub's machine (`voice-speaker`): it sends each utterance here
// (`voice-speak`), the platform's voice says it (AVSpeechSynthesizer, TextToSpeech) and this
// module acks it. With one of twr's natural voices chosen, the hub's computer makes the audio
// and sends it instead (`voice-audio`), which the plugin plays and this module acks the same
// way. No audio leaves the phone; utterances only come from the hub's speech feed.
// `readAloudVoices` is Settings › Read-aloud voice: the phone's own voices and twr's natural
// ones, the choice kept by the gateway for this phone's speaker.
// `phone` is what only a phone has (docs/mobile.md, Voice in the background): keeping voice on
// in the background, the headset's buttons, haptics and iOS's Live Activity.
import { Capacitor, registerPlugin } from "@capacitor/core";
import type { DesktopEvent, Json } from "../../shared/types";
import type {
  ReadAloudVoices,
  ReadAloudVoicesEvent,
  VoiceListing,
  VoiceOption,
} from "../../shared/readAloudVoices";
import { previewText, voiceLanguages } from "../../shared/readAloudVoices";
import type {
  NativeVoice,
  NativeVoiceEvent,
  SpeakerState,
  VoiceCaptureStatus,
  VoiceMode,
} from "../../shared/voice";

/** What voice is doing, as the dock shows it: the notification's, Now Playing's and the Live Activity's words. */
export type VoiceActivity =
  "idle" | "listening" | "thinking" | "speaking" | "confirming";

/** A haptic (`haptic`): a state changed, listening began, an answer was taken, a warning. */
export type HapticKind = "tick" | "listening" | "confirm" | "warning";

/**
 * A media control (`remote`): the headset's button, the lock screen's or Control Center's, a
 * watch's, or (Android) the background notification's Stop. `talkStart`/`talkEnd`: the button
 * held and let go (Android only, where the headset sends the key's repeats).
 */
export type RemoteCommand =
  "togglePlayPause" | "play" | "pause" | "stop" | "talkStart" | "talkEnd";

/** What this phone offers (`capabilities`). */
export interface VoiceCapabilities {
  /** Voice can go on in the background (iOS `UIBackgroundModes` audio; Android's service). */
  background: boolean;
  /** Settings › Voice › Keep voice on in the background, kept on the phone (off by default). */
  backgroundEnabled: boolean;
  /** twr is in the background now and voice goes on. */
  backgroundActive: boolean;
  /** The headset's play/pause comes as `remote` events while a session is on. */
  headsetControls: boolean;
  /** Holding the headset's button comes as `talkStart`/`talkEnd` (Android only). */
  headsetLongPress: boolean;
  haptics: boolean;
  /** iOS with Live Activities allowed; Android shows its background notification instead. */
  liveActivity: boolean;
  /** Android: whether notifications may show (the background notification). */
  notifications?: "granted" | "denied";
}

/** An event of the native plugin (`TwrVoice`, its one `voice` listener). */
export interface VoicePluginEvent {
  type:
    | "speechStart"
    | "partial"
    | "final"
    | "level"
    | "error"
    | "spoken"
    | "speakError"
    | "background"
    | "remote";
  text?: string;
  level?: number;
  message?: string;
  /** The utterance (`spoken`, `speakError`). */
  id?: number;
  /** `speechStart`, `partial`, `final`, `error`: the recognized utterance's id, the same for
   * each of one utterance; a `final` that has one follows its `speechStart`
   * (`status().utterances`). A `final` without one is words with no start to tie them to. */
  utterance?: number;
  /**
   * `error`: it came from the app leaving the foreground, and voice mode ends. `background`:
   * whether twr is in the background now.
   */
  background?: boolean;
  /** `background`: voice goes on there (the setting is on and a session was). */
  kept?: boolean;
  /**
   * `error`: a call, Siri or another app's audio ended voice (listening, the voice, the
   * session): it never comes back by itself.
   */
  interrupted?: boolean;
  /** `remote`: the control. */
  command?: RemoteCommand;
  /** `remote`: a media control, or (Android) the background notification. */
  source?: "media" | "notification";
}

/** The session's state as the plugin takes it (`setSession`, the Live Activity). */
export interface VoiceStatus {
  state: VoiceActivity;
  /** Requests waiting on the user in the workspace. */
  waiting: number;
}

/** The native plugin: TwrVoicePlugin.swift (iOS), TwrVoicePlugin.java (Android). */
export interface VoicePlugin {
  status(): Promise<VoiceCaptureStatus>;
  start(options: { mode: VoiceMode; hint: string[] }): Promise<void>;
  stop(): Promise<void>;
  cancel(): Promise<void>;
  /** Hands-free stops hearing until called with false, dropping recognition under way: no
   * `final` for an utterance begun before (shared/voice.ts `NativeVoice.setDeaf`). */
  setDeaf?(options: { deaf: boolean }): Promise<void>;
  /**
   * Says an utterance; `spoken` or `speakError` with its id follows. Without `voice` (or one
   * the phone doesn't have), a voice of `lang`.
   */
  speak(options: {
    id: number;
    text: string;
    voice?: string | null;
    rate?: number;
    lang?: string | null;
  }): Promise<void>;
  /**
   * Plays one piece of an utterance's audio (16-bit little-endian mono PCM, base64): pieces
   * of one id back to back; a first piece of a new id replaces what plays. `spoken` follows
   * the last piece once it has played; a rejected piece ends the utterance with no event.
   */
  playAudio(options: {
    id: number;
    seq: number;
    pcm: string;
    sampleRate: number;
    last: boolean;
  }): Promise<void>;
  /** The phone's own voices. */
  voices(): Promise<{ voices: PhoneVoice[] }>;
  /** Stops the voice now: utterance `id` only, or whatever it says. Nothing is acked. */
  stopSpeaking(options: { id?: number }): Promise<void>;
  capabilities(): Promise<VoiceCapabilities>;
  /** Keep voice on in the background; Android 13+ asks for notifications when turned on. */
  setBackground(options: {
    enabled: boolean;
  }): Promise<{ enabled: boolean; notifications?: "granted" | "denied" }>;
  /**
   * `active` while hands-free listens or a reply is being read: what may go on in the
   * background, and while the headset's buttons are twr's. Counts and a state only. Ignored
   * with twr in the background unless voice went on there.
   */
  setSession(options: VoiceStatus & { active: boolean }): Promise<void>;
  haptic(options: { kind: HapticKind }): Promise<void>;
  /** iOS: needs twr on screen; `started: false` where Live Activities are off (and on Android). */
  liveActivityStart(
    options: VoiceStatus,
  ): Promise<{ started: boolean; problem?: string }>;
  liveActivityUpdate(options: VoiceStatus): Promise<void>;
  liveActivityEnd(): Promise<void>;
  addListener(
    event: "voice",
    callback: (event: VoicePluginEvent) => void,
  ): Promise<{ remove(): Promise<void> }>;
}

/** A voice of the phone's (TwrVoicePlugin `voices`). */
export interface PhoneVoice {
  id: string;
  name: string;
  /** BCP-47 (`en-US`). */
  language: string;
  quality: "premium" | "enhanced" | "default";
  /** Android: the text goes to its maker's servers. */
  network?: boolean;
  /** Android: false until its data is downloaded on the phone. */
  installed?: boolean;
}

/** The phone's voices as Settings lists them: those of the languages twr tells apart. */
export function phoneOptions(voices: PhoneVoice[]): VoiceOption[] {
  return voices
    .filter((v) => v.installed !== false)
    .map((v) => ({
      v,
      lang: v.language.split(/[-_]/)[0].toLowerCase(),
    }))
    .filter(({ lang }) => (voiceLanguages as readonly string[]).includes(lang))
    .map(({ v, lang }) => ({
      id: v.id,
      name: v.name,
      engine: "system" as const,
      languages: [lang],
      locale: v.language,
      quality: v.quality,
      ready: true,
      ...(v.network ? { network: true } : {}),
    }));
}

/** The gateway's `voice-voices` and the phone's voices, as Settings shows them. */
export function mobileListing(
  gateway: any,
  phone: PhoneVoice[],
  platform: string,
): VoiceListing {
  const natural = gateway?.natural || {};
  const byLanguage: VoiceListing["byLanguage"] = {};
  for (const lang of voiceLanguages) {
    const v = gateway?.by_language?.[lang];
    if (typeof v === "string" && v) byLanguage[lang] = v;
  }
  return {
    voices: [
      ...phoneOptions(phone),
      ...(Array.isArray(natural.voices) ? natural.voices : []),
    ],
    models: Array.isArray(natural.models)
      ? natural.models.map((m: any) => ({
          ...m,
          needs: typeof m.needs === "string" ? m.needs : undefined,
        }))
      : [],
    byLanguage,
    platform,
    naturalWhere: "hub",
    canInstall: gateway?.can_install === true,
    ...(typeof natural.error === "string"
      ? { naturalProblem: natural.error }
      : {}),
  };
}

/**
 * What a media control does (docs/mobile.md, Voice in the background): play/pause is Quiet
 * while twr speaks or reads a reply, else it ends hands-free or starts it; pause only quiets or
 * ends; held (Android), push to talk while hands-free is off; stop ends voice (the plugin has
 * ended it already: `endedNatively`). Nothing opens
 * the microphone from a bare play (headsets send one as they connect), within a moment of twr
 * falling silent (a late Quiet), or with twr in the background.
 */
export type RemoteAction =
  | "quiet"
  | "startHandsFree"
  | "endHandsFree"
  | "talkStart"
  | "talkEnd"
  | "stop";

/** What `remoteAction` decides on: the adapter's `phone.remoteState()` and the dock's own. */
export interface RemoteNow {
  /** twr's voice is saying something now. */
  speaking: boolean;
  handsFree: boolean;
  /** Push to talk from the headset is under way. */
  talking?: boolean;
  /** A reply is being read (playing or queued), between its sentences too. */
  reading?: boolean;
  /** twr fell silent less than `QUIET_GRACE_MS` ago. */
  recentlySpoke?: boolean;
  /** twr is in the background: nothing starts listening there. */
  background?: boolean;
}

/** A play/pause this soon after twr fell silent is a late Quiet, never hands-free on. */
export const QUIET_GRACE_MS = 2_000;
/**
 * Reading aloud counts as on this long after its last sentence, while the phone's speaker
 * runs: a reply's next sentence comes over the network. Past it, nothing holds the headset's
 * buttons or keeps voice on in the background for reading.
 */
export const READING_GRACE_MS = 15_000;

export function remoteAction(
  command: RemoteCommand,
  now: RemoteNow,
): RemoteAction | undefined {
  const quiet = now.speaking || now.reading === true;
  switch (command) {
    case "togglePlayPause":
      if (quiet) return "quiet";
      if (now.handsFree) return "endHandsFree";
      return now.background || now.recentlySpoke ? undefined : "startHandsFree";
    case "play":
      // AirPods and other headsets send play as they connect: it never opens the microphone.
      return undefined;
    case "pause":
      return quiet ? "quiet" : now.handsFree ? "endHandsFree" : undefined;
    case "stop":
      return "stop";
    case "talkStart":
      // Hands-free hears already; while twr speaks, the press is Quiet first.
      if (now.handsFree) return undefined;
      if (quiet) return "quiet";
      return now.background || now.recentlySpoke ? undefined : "talkStart";
    case "talkEnd":
      return now.talking ? "talkEnd" : undefined;
  }
}

/** What only a phone has: background voice, the headset's buttons, haptics, the Live Activity. */
export interface PhoneVoiceControls {
  capabilities(): Promise<VoiceCapabilities>;
  /** Settings › Voice › Keep voice on in the background (off by default). */
  setBackground(enabled: boolean): Promise<VoiceCapabilities>;
  /**
   * What the dock shows, for the notification, Now Playing and the Live Activity. Whether a
   * session is on is this adapter's own: a hands-free session started here, or a reply being
   * read (`READING_GRACE_MS`), never reading aloud merely turned on.
   */
  show(status: Partial<VoiceStatus>): void;
  /** A haptic tick; nothing where the phone has none. */
  haptic(kind: HapticKind): void;
  /**
   * iOS's Live Activity of a hands-free session: `start` does nothing (false) unless hands-free
   * listens, and it ends by itself however hands-free ends. A `start` while hands-free is still
   * starting (the permission prompts, the microphone opening) waits for it and starts the Live
   * Activity once it listens, with the dock's latest words. No-ops elsewhere.
   */
  liveActivity: {
    start(status?: Partial<VoiceStatus>): Promise<boolean>;
    update(status?: Partial<VoiceStatus>): void;
    end(): void;
  };
  /** The headset's and the lock screen's controls, while a session is on. */
  onRemote(
    callback: (
      command: RemoteCommand,
      source: "media" | "notification",
    ) => void,
  ): () => void;
  /** What this adapter knows for `remoteAction`; the dock adds `talking` (and may its `speaking`). */
  remoteState(): RemoteNow;
  /** Maps a control to what voice does (the module's `remoteAction`), for the dock. */
  remoteAction(
    command: RemoteCommand,
    now: RemoteNow,
  ): RemoteAction | undefined;
  /**
   * twr left the screen or came back, and whether voice went on there. A `kept: false` after a
   * `kept: true` is voice ending in the background: this adapter has ended its session and
   * the phone's speaker already.
   */
  onBackground(
    callback: (state: { background: boolean; kept: boolean }) => void,
  ): () => void;
  /**
   * Voice goes on with twr off screen: the plugin's own word once it has said (`background`),
   * else whether it would (the setting is on and a session is).
   */
  keepsInBackground(): boolean;
}

/** One of twr's natural voices (`<model>/<voice>`): the hub's computer makes it. */
export const isNatural = (voice: string) => voice.includes("/");

/**
 * What a pending `say` rejects with when the plugin ended voice (a call, Stop, twr leaving the
 * screen) or the adapter was let go: the words were cut off, never said. A read-back that
 * ends so must not open a spoken approval's confirmation window.
 */
export const VOICE_ENDED = "Voice ended before twr finished saying it";

/** `say`'s rejection when voice ended under it (`VOICE_ENDED`). */
export const isVoiceEnded = (error: unknown) =>
  error instanceof Error && error.message === VOICE_ENDED;

/** The gateway connection: its calls and its events (a `RemoteHost`). */
export interface VoiceGateway {
  request(method: string, params?: Json, timeout?: number): Promise<any>;
  onEvent(callback: (event: DesktopEvent) => void): () => void;
}

type SpeakerOp = "start" | "stop" | "pause" | "resume" | "skip" | "silence";
export type MobileSpeakerState = SpeakerState & {
  running: boolean;
  name?: string;
};

/** The gateway's `voice-device-speaker` status, as the composer takes it. */
export function speakerState(value: any): MobileSpeakerState {
  return {
    running: value?.running === true,
    playing: value?.playing === true,
    paused: value?.paused === true,
    queued: Number.isFinite(value?.queued) ? Number(value.queued) : 0,
    ...(typeof value?.name === "string" ? { name: value.name } : {}),
  };
}

const SPEAKER_TIMEOUT = 15_000;
/** The longest a spoken approval holds the gateway's utterances (`holdSpeech`): longer than
 * any approval (the hub waits 60 s for the read-back, then 15 s for the confirmation). */
export const HOLD_MAX_MS = 120_000;

/**
 * Voice mode over the native plugin and the gateway's speaker. Recognition events pass
 * through; the gateway's utterances are said and acked; its speaker state becomes `speaker`
 * events. Pausing, skipping and silencing stop the platform's voice at once, before the
 * gateway answers (barge-in never waits for the network).
 */
export function createMobileVoice(
  plugin: VoicePlugin,
  gateway: VoiceGateway,
  platform = "ios",
): NativeVoice & {
  voices: ReadAloudVoices;
  phone: PhoneVoiceControls;
  dispose(): void;
} {
  const listeners = new Set<(event: NativeVoiceEvent) => void>();
  const remoteListeners = new Set<
    (command: RemoteCommand, source: "media" | "notification") => void
  >();
  const backgroundListeners = new Set<
    (state: { background: boolean; kept: boolean }) => void
  >();
  // The session as the plugin hears it (`setSession`): on while hands-free listens (started
  // here) or a reply is being read (`reading`); the words are the dock's (`show`).
  let handsFree = false;
  let backgroundEnabled = false;
  let shown: VoiceStatus = { state: "idle", waiting: 0 };
  let sent = "";
  // Bumped by stop, cancel and voice ending natively: a start that resolves after is no
  // session of this page's.
  let epoch = 0;
  // The Live Activity this adapter started (hands-free's).
  let activity = false;
  // A hands-free start the plugin has not answered yet (its epoch), and a Live Activity asked
  // for meanwhile: started once hands-free listens, dropped if it never does.
  let startingHandsFree: number | undefined;
  let activityRequest:
    { status: VoiceStatus; resolve(started: boolean): void } | undefined;
  // twr's own words said by the phone (a spoken approval's read-back, a briefing): negative
  // ids like a preview's, never acked to the gateway; each resolves `completed` once said,
  // `stopped` once cut short (`endOwnWords`), and rejects (`VOICE_ENDED`) when voice ends
  // under it.
  const ownWords = new Map<
    number,
    { resolve(end: "completed" | "stopped"): void; reject(e: Error): void }
  >();
  // The gateway's utterances (`voice-speak`, `voice-audio`) that came while the phone said its
  // own words or a spoken approval held the speaker (`holdSpeech`): they wait, in order, and
  // play once both are over; one the gateway stops meanwhile goes. A hold is let go by
  // itself after `HOLD_MAX_MS`, should nothing let it go.
  type GatewayUtterance = DesktopEvent & {
    id?: number;
    text?: string;
    voice?: string | null;
    rate?: number;
    lang?: string | null;
    seq?: number;
    pcm?: string;
    last?: boolean;
  };
  let speechHeld = false;
  let holdTimer: ReturnType<typeof setTimeout> | undefined;
  let heldSpeech: GatewayUtterance[] = [];
  const holding = () => speechHeld || ownWords.size > 0;
  // The plugin's last word on the background (`background` events).
  let away = { background: false, kept: false };
  // The phone's speaker: the gateway's last state, the utterance the phone says or plays now
  // (one at a time; previews aside), when it last fell silent, and whether reading counts as
  // on (`READING_GRACE_MS` past its last sentence).
  let running = false;
  let speakerNow: MobileSpeakerState = speakerState(undefined);
  let current: number | undefined;
  let lastSpoke = -Infinity;
  let reading = false;
  let readingTimer: ReturnType<typeof setTimeout> | undefined;
  const status = (more?: Partial<VoiceStatus>): VoiceStatus => ({
    state: more?.state ?? shown.state,
    waiting: Math.max(0, Math.floor(more?.waiting ?? shown.waiting) || 0),
  });
  const readingNow = () =>
    current !== undefined ||
    ownWords.size > 0 ||
    (running &&
      !speakerNow.paused &&
      (speakerNow.playing || speakerNow.queued > 0));
  // Reading counts twr's own words too: a briefing keeps the background session and its
  // headset Quiet.
  const active = () => handsFree || reading;
  const sync = () => {
    const next = { active: active(), ...status() };
    const key = JSON.stringify(next);
    if (key === sent) return;
    sent = key;
    void plugin.setSession(next).catch(() => {});
  };
  const stopReadingTimer = () => {
    clearTimeout(readingTimer);
    readingTimer = undefined;
  };
  /** Works out `reading` again, then tells the plugin. */
  const refresh = () => {
    if (readingNow()) {
      stopReadingTimer();
      reading = true;
    } else if (!running) {
      stopReadingTimer();
      reading = false;
    } else if (reading && !readingTimer) {
      readingTimer = setTimeout(() => {
        readingTimer = undefined;
        if (!readingNow()) reading = false;
        sync();
      }, READING_GRACE_MS);
    }
    sync();
  };
  const saying = (id: number | undefined) => {
    if (current !== undefined && id === undefined) lastSpoke = Date.now();
    current = id;
  };
  /** A Live Activity asked for while hands-free started: it won't start. */
  const dropActivityRequest = () => {
    const request = activityRequest;
    activityRequest = undefined;
    request?.resolve(false);
  };
  const setHandsFree = (on: boolean) => {
    handsFree = on;
    if (on) return;
    dropActivityRequest();
    if (activity) {
      activity = false;
      void plugin.liveActivityEnd().catch(() => {});
    }
  };
  /** Starts the Live Activity while hands-free listens; false where it can't (or ended meanwhile). */
  const startActivity = async (state: VoiceStatus) => {
    if (!handsFree) return false;
    const { started } = await plugin
      .liveActivityStart(state)
      .catch(() => ({ started: false }));
    if (started && !handsFree) {
      // Hands-free ended while it started.
      void plugin.liveActivityEnd().catch(() => {});
      return false;
    }
    activity = started;
    return started;
  };
  void plugin
    .capabilities()
    .then((c) => {
      backgroundEnabled = c.backgroundEnabled === true;
    })
    .catch(() => {});
  const voiceListeners = new Set<(event: ReadAloudVoicesEvent) => void>();
  const voiceEvent = (event: ReadAloudVoicesEvent) =>
    voiceListeners.forEach((listener) => listener(event));
  // The preview playing: its utterance id (negative: said by the phone from its own text,
  // never acked to the gateway) and voice.
  let previewing: { id: number; voice: string } | undefined;
  let localPreview = 0;
  const endPreview = (id?: number) => {
    if (!previewing || (id !== undefined && previewing.id !== id)) return;
    previewing = undefined;
    voiceEvent({ type: "preview" });
  };
  const emit = (event: NativeVoiceEvent) =>
    listeners.forEach((listener) => listener(event));
  const said = (id: number, error?: string) => {
    const waiting = ownWords.get(id);
    if (!waiting) return false;
    ownWords.delete(id);
    lastSpoke = Date.now();
    refresh();
    if (error) waiting.reject(new Error(error));
    else waiting.resolve("completed");
    releaseSpeech();
    return true;
  };
  /**
   * Settles every word of twr's own still waiting: `stopped` when stopped or replaced here,
   * or cut short by anything that stops the platform's voice without an event of it (the
   * speaker paused, skipped, silenced or stopped, the gateway's utterance taking the voice);
   * rejected (`VOICE_ENDED`) when voice ended under them, so a read-back cut off by a call
   * never counts as said.
   */
  const endOwnWords = (ended = false, release = true) => {
    if (!ownWords.size) return;
    const waiting = [...ownWords.values()];
    ownWords.clear();
    lastSpoke = Date.now();
    refresh();
    for (const w of waiting) {
      if (ended) w.reject(new Error(VOICE_ENDED));
      else w.resolve("stopped");
    }
    if (release) releaseSpeech();
  };
  const ack = (id: number, error?: string) => {
    if (said(id, error)) return Promise.resolve();
    endPreview(id);
    // A preview the phone says by itself is no utterance of the gateway's.
    if (id < 0) return Promise.resolve();
    return gateway
      .request(
        "voice-speaker",
        error ? { op: "failed", id, error } : { op: "said", id },
        SPEAKER_TIMEOUT,
      )
      .catch(() => {});
  };
  const speaker = async (op: SpeakerOp): Promise<MobileSpeakerState> => {
    if (op === "pause" || op === "skip" || op === "silence" || op === "stop") {
      void plugin.stopSpeaking({}).catch(() => {});
      saying(undefined);
      // The gateway drops what it sent (and sends it again on resume): nothing that waited
      // plays now.
      heldSpeech = [];
      endOwnWords();
    }
    const state = speakerState(
      await gateway.request("voice-speaker", { op }, SPEAKER_TIMEOUT),
    );
    running = state.running;
    speakerNow = state;
    refresh();
    return state;
  };
  /**
   * The plugin ended voice (Stop from the notification or a media control, a call, twr leaving
   * the screen, voice ending in the background): hands-free, reading and twr's own words end
   * here at once (those words' `say` rejects: `VOICE_ENDED`), the plugin hears it once, and
   * this phone's speaker stops so nothing more is read. With `message`, a hands-free session
   * the plugin said nothing of ends with it as an error.
   */
  const endedNatively = (message?: string) => {
    const wasHandsFree = handsFree;
    const wasRunning = running;
    epoch++;
    startingHandsFree = undefined;
    setHandsFree(false);
    running = false;
    saying(undefined);
    heldSpeech = [];
    endOwnWords(true);
    refresh();
    if (wasRunning) void speaker("stop").catch(() => {});
    if (message && wasHandsFree) emit({ type: "error", message });
  };
  const native = plugin.addListener("voice", (event) => {
    switch (event.type) {
      case "background": {
        const state = {
          background: event.background === true,
          kept: event.kept === true,
        };
        const ended =
          state.background && !state.kept && away.background && away.kept;
        away = state;
        if (ended) endedNatively("Voice stopped in the background");
        // The plugin may have dropped the session it had: it hears it again.
        sent = "";
        sync();
        backgroundListeners.forEach((listener) => listener(state));
        return;
      }
      case "remote":
        // Stop (Android's notification, a media control's on both) has ended listening and
        // the voice in the plugin already: this phone's speaker stops too, so nothing more
        // is read.
        if (event.command === "stop") endedNatively();
        if (event.command)
          remoteListeners.forEach((listener) =>
            listener(event.command!, event.source || "media"),
          );
        return;
      case "spoken":
      case "speakError":
        if (!Number.isSafeInteger(event.id)) return;
        if (event.id === current) {
          saying(undefined);
          refresh();
        }
        if (event.type === "spoken") void ack(event.id!);
        else void ack(event.id!, event.message || "The phone could not say it");
        return;
      case "error":
        // A recognition error ends hands-free (the session hears it as one). Leaving the app,
        // a call or the plugin giving up in the background end voice altogether, this
        // phone's speaker too; the error says which, so the session ends for good.
        if (event.background || event.interrupted) endedNatively();
        else {
          epoch++;
          setHandsFree(false);
          sync();
        }
        emit({
          type: "error",
          message: event.message || "Voice failed",
          ...(event.background === true ? { background: true } : {}),
          ...(event.interrupted === true ? { interrupted: true } : {}),
          ...(Number.isSafeInteger(event.utterance)
            ? { utterance: event.utterance }
            : {}),
        });
        return;
      case "speechStart":
      case "partial":
      case "final":
      case "level":
        emit({
          type: event.type,
          text: event.text,
          level: event.level,
          ...(Number.isSafeInteger(event.utterance)
            ? { utterance: event.utterance }
            : {}),
        });
    }
  });
  // The phone could not say or play an utterance: the gateway hears it failed.
  const failed = (id: number, error: any) => {
    if (id === current) {
      saying(undefined);
      refresh();
    }
    void ack(id, String(error?.message || error));
  };
  /** Says or plays one of the gateway's utterances (or a piece of one) now. */
  function play(value: GatewayUtterance) {
    if (value.type === "voice-speak") {
      const id = value.id;
      if (!Number.isSafeInteger(id) || typeof value.text !== "string") return;
      // The gateway's utterance takes the platform's voice: what the phone said of its own
      // is cut short.
      endOwnWords();
      saying(id);
      refresh();
      plugin
        .speak({
          id: id!,
          text: value.text,
          voice: typeof value.voice === "string" ? value.voice : null,
          rate: Number.isFinite(value.rate) ? value.rate : 0,
          lang: typeof value.lang === "string" ? value.lang : null,
        })
        .catch((error) => failed(id!, error));
    } else if (value.type === "voice-audio") {
      const id = value.id;
      if (
        !Number.isSafeInteger(id) ||
        !Number.isSafeInteger(value.seq) ||
        typeof value.pcm !== "string" ||
        !Number.isFinite(value.rate)
      )
        return;
      if (value.seq === 0) {
        endOwnWords();
        saying(id);
        refresh();
      }
      plugin
        .playAudio({
          id: id!,
          seq: value.seq!,
          pcm: value.pcm,
          sampleRate: value.rate!,
          last: value.last === true,
        })
        .catch((error) => failed(id!, error));
    }
  }
  /** What waited plays, once nothing holds it. */
  function releaseSpeech() {
    if (holding() || !heldSpeech.length) return;
    const waiting = heldSpeech;
    heldSpeech = [];
    for (const value of waiting) play(value);
  }
  const offGateway = gateway.onEvent((event) => {
    const value = event as GatewayUtterance & { install?: any };
    if (value.type === "voice-speak" || value.type === "voice-audio") {
      // The phone's own words, or a spoken approval, hold it: it waits.
      if (holding()) heldSpeech.push(value);
      else play(value);
    } else if (value.type === "voice-preview-error") {
      if (Number.isSafeInteger(value.id)) {
        void plugin.stopSpeaking({ id: value.id }).catch(() => {});
        endPreview(value.id);
      }
    } else if (value.type === "voice-install" && value.install) {
      voiceEvent({ type: "install", install: value.install });
    } else if (value.type === "voice-speak-stop") {
      if (Number.isSafeInteger(value.id)) {
        heldSpeech = heldSpeech.filter((held) => held.id !== value.id);
        void plugin.stopSpeaking({ id: value.id }).catch(() => {});
        if (value.id === current) {
          saying(undefined);
          refresh();
        }
      }
    } else if (value.type === "voice-device-speaker" && value.speaker) {
      const state = speakerState(value.speaker);
      running = state.running;
      speakerNow = state;
      if (!state.running) {
        void plugin.stopSpeaking({}).catch(() => {});
        saying(undefined);
        heldSpeech = [];
        endOwnWords();
      }
      refresh();
      emit({ type: "speaker", speaker: state });
    }
  });
  return {
    status: () => plugin.status(),
    async start(options) {
      if (options.mode === "one-shot")
        throw new Error("One-shot voice capture is not supported on mobile");
      const at = epoch;
      const hands = options.mode === "hands-free";
      if (hands) startingHandsFree = at;
      try {
        await plugin.start(options);
      } catch (error) {
        // Stopped or cancelled while it started (the permission prompts): nothing to report.
        if (at !== epoch) return;
        startingHandsFree = undefined;
        dropActivityRequest();
        throw error;
      }
      if (at !== epoch) return;
      startingHandsFree = undefined;
      setHandsFree(hands);
      sync();
      // The Live Activity asked for while it started, if twr is still on screen.
      const request = activityRequest;
      activityRequest = undefined;
      if (!request) return;
      if (!handsFree || away.background) request.resolve(false);
      else void startActivity(request.status).then(request.resolve);
    },
    stop() {
      epoch++;
      startingHandsFree = undefined;
      setHandsFree(false);
      sync();
      return plugin.stop();
    },
    cancel() {
      epoch++;
      startingHandsFree = undefined;
      setHandsFree(false);
      sync();
      return plugin.cancel();
    },
    async say(text) {
      const id = --localPreview;
      // One voice at a time: what the phone says of the gateway's waits (VoiceDock pauses
      // it), and a word of its own replaces the last one.
      for (const old of ownWords.keys())
        void plugin.stopSpeaking({ id: old }).catch(() => {});
      // What the gateway sent meanwhile keeps waiting: these words come first.
      endOwnWords(false, false);
      const done = new Promise<"completed" | "stopped">((resolve, reject) =>
        ownWords.set(id, { resolve, reject }),
      );
      refresh();
      try {
        await plugin.speak({ id, text, voice: null, lang: "en" });
      } catch (error) {
        ownWords.delete(id);
        refresh();
        releaseSpeech();
        throw error;
      }
      return done;
    },
    holdSpeech(held) {
      clearTimeout(holdTimer);
      holdTimer = undefined;
      speechHeld = held;
      if (held)
        holdTimer = setTimeout(() => {
          holdTimer = undefined;
          speechHeld = false;
          releaseSpeech();
        }, HOLD_MAX_MS);
      else releaseSpeech();
    },
    setDeaf: (deaf) =>
      plugin.setDeaf ? plugin.setDeaf({ deaf }) : Promise.resolve(),
    async stopSaying() {
      const ids = [...ownWords.keys()];
      endOwnWords();
      await Promise.all(
        ids.map((id) => plugin.stopSpeaking({ id }).catch(() => {})),
      );
    },
    onEvent(callback) {
      listeners.add(callback);
      return () => {
        listeners.delete(callback);
      };
    },
    speaker,
    phone: {
      async capabilities() {
        const c = await plugin.capabilities();
        backgroundEnabled = c.backgroundEnabled === true;
        return c;
      },
      async setBackground(enabled) {
        await plugin.setBackground({ enabled });
        return this.capabilities();
      },
      show(more) {
        shown = status(more);
        if (activityRequest) activityRequest.status = shown;
        sync();
      },
      haptic(kind) {
        void plugin.haptic({ kind }).catch(() => {});
      },
      liveActivity: {
        start(more) {
          if (!handsFree && startingHandsFree === epoch) {
            // Hands-free is still starting: the Live Activity follows once it listens.
            dropActivityRequest();
            return new Promise<boolean>((resolve) => {
              activityRequest = { status: status(more), resolve };
            });
          }
          return startActivity(status(more));
        },
        update(more) {
          if (activity)
            void plugin.liveActivityUpdate(status(more)).catch(() => {});
        },
        end() {
          activity = false;
          void plugin.liveActivityEnd().catch(() => {});
        },
      },
      onRemote(callback) {
        remoteListeners.add(callback);
        return () => {
          remoteListeners.delete(callback);
        };
      },
      onBackground(callback) {
        backgroundListeners.add(callback);
        return () => {
          backgroundListeners.delete(callback);
        };
      },
      remoteState: () => ({
        speaking: current !== undefined || ownWords.size > 0,
        handsFree,
        reading: readingNow(),
        recentlySpoke: Date.now() - lastSpoke < QUIET_GRACE_MS,
        background: away.background,
      }),
      remoteAction,
      keepsInBackground: () =>
        (away.background ? away.kept : backgroundEnabled) && active(),
    },
    voices: {
      async list() {
        const [hub, phone] = await Promise.all([
          gateway.request("voice-voices", {}, 45_000),
          plugin.voices().catch(() => ({ voices: [] as PhoneVoice[] })),
        ]);
        return mobileListing(hub, phone.voices || [], platform);
      },
      async select(lang, voice) {
        await gateway.request("voice-select", { lang, voice }, SPEAKER_TIMEOUT);
        return this.list();
      },
      async install(model) {
        // The gateway starts the download and answers; its end comes as an event (a model is
        // hundreds of MB: as long as the hub's computer takes, up to an hour here).
        let off = () => {};
        const finished = new Promise<void>((resolve, reject) => {
          const timer = setTimeout(
            () => reject(new Error("The download is taking too long")),
            60 * 60_000,
          );
          const stop = gateway.onEvent((event) => {
            const install = (event as any).install;
            if (event.type !== "voice-install" || install?.model !== model)
              return;
            if (install.phase !== "done" && install.phase !== "error") return;
            off();
            if (install.phase === "done") resolve();
            else reject(new Error(install.error || "The download failed"));
          });
          off = () => {
            clearTimeout(timer);
            stop();
          };
        });
        try {
          await gateway.request("voice-install", { model }, SPEAKER_TIMEOUT);
        } catch (error) {
          off();
          throw error;
        }
        await finished;
        return this.list();
      },
      async preview(voice, lang) {
        await this.stopPreview();
        // The voice reading replies stops: one voice at a time.
        if (running) await speaker("silence").catch(() => {});
        if (voice && isNatural(voice)) {
          const { id } = await gateway.request(
            "voice-preview",
            { voice, lang },
            SPEAKER_TIMEOUT,
          );
          previewing = { id, voice };
        } else {
          const id = --localPreview;
          previewing = { id, voice: voice || `default:${lang}` };
          // The phone says one thing at a time: the preview replaces it.
          saying(undefined);
          refresh();
          await plugin
            .speak({ id, text: previewText[lang], voice: voice || null, lang })
            .catch((error) => {
              endPreview(id);
              throw error;
            });
        }
        voiceEvent({ type: "preview", voice: previewing.voice });
      },
      async stopPreview() {
        const was = previewing;
        if (!was) return;
        endPreview();
        if (was.id > 0)
          await gateway
            .request("voice-preview-stop", {}, SPEAKER_TIMEOUT)
            .catch(() => {});
        await plugin.stopSpeaking({ id: was.id }).catch(() => {});
      },
      onEvent(callback) {
        voiceListeners.add(callback);
        return () => {
          voiceListeners.delete(callback);
        };
      },
    },
    dispose() {
      offGateway();
      listeners.clear();
      voiceListeners.clear();
      remoteListeners.clear();
      backgroundListeners.clear();
      epoch++;
      startingHandsFree = undefined;
      handsFree = false;
      dropActivityRequest();
      activity = false;
      running = false;
      saying(undefined);
      endOwnWords(true);
      refresh();
      void plugin.liveActivityEnd().catch(() => {});
      void native.then((handle) => handle.remove()).catch(() => {});
      void plugin.stopSpeaking({}).catch(() => {});
      void plugin.cancel().catch(() => {});
    },
  };
}

let plugin: VoicePlugin | undefined;

/** Voice mode for this hub connection, where the app has the native plugin. */
export function mobileVoice(gateway: VoiceGateway) {
  if (!Capacitor.isNativePlatform() || !Capacitor.isPluginAvailable("TwrVoice"))
    return undefined;
  plugin ||= registerPlugin<VoicePlugin>("TwrVoice");
  return createMobileVoice(plugin, gateway, Capacitor.getPlatform());
}

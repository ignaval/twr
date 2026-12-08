// A device's speaker run by a hub's gateway (`voice-speaker`, docs/mobile.md "Voice" and
// docs/voice.md "Where it plays"): the gateway attaches a speaker for the device on the hub's
// machine and sends it each utterance to say (`voice-speak`) or play (`voice-audio`); the
// device says it with its own voice, on its own speakers, and acks it. Shared by the phone
// (mobile/src/voice.ts, the native plugin's voice) and the desktop app showing a remote hub
// (desktop/remote-speaker.ts, this computer's read-aloud voice).
//
// One voice at a time: the device's own words (a spoken approval's read-back, a briefing:
// `say`) and the gateway's utterances share it. Its own words come first; what the gateway
// sends meanwhile, or while a spoken approval holds the speaker (`holdSpeech`), waits and plays
// once both are over. Pausing, skipping and silencing stop the voice at once, before the
// gateway answers (barge-in never waits for the network).
import type { DesktopEvent, Json } from "./types";
import type { SpeakerState } from "./voice";

/** The gateway connection: its calls and its events (a `RemoteHost`). */
export interface VoiceGateway {
  request(method: string, params?: Json, timeout?: number): Promise<any>;
  onEvent(callback: (event: DesktopEvent) => void): () => void;
}

/** What says and plays the gateway's utterances on the device. `speak` and `playAudio`
 * resolve once begun; their end is reported to `finished`. A stopped one reports nothing. */
export interface UtterancePlayer {
  /**
   * Says an utterance; its end (or failure) goes to `finished` with its id. Without `voice`
   * (or one the device doesn't have), a voice of `lang`.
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
   * of one id back to back; a first piece of a new id replaces what plays. `finished`
   * follows the last piece once it has played; a rejected piece ends the utterance.
   */
  playAudio(options: {
    id: number;
    seq: number;
    pcm: string;
    sampleRate: number;
    last: boolean;
  }): Promise<void>;
  /** Stops the voice now: utterance `id` only, or whatever it says. Nothing is reported. */
  stopSpeaking(options: { id?: number }): Promise<void>;
}

export type SpeakerOp =
  "start" | "stop" | "pause" | "resume" | "skip" | "silence";

/** The gateway's `voice-device-speaker` status. */
export type GatewaySpeakerState = SpeakerState & {
  running: boolean;
  name?: string;
  /** Its device id on the hub (a newer gateway): `speech.*`'s `speaker` reaches it alone. */
  device?: string;
  /** The hub's id of its registration while attached (a newer gateway and hub). */
  attachment?: string;
  /** The workspace it reads. */
  workspace?: string;
  live?: boolean;
  error?: string;
  /** The message being said (docs/read-aloud.md#highlighting), as the gateway reports it. */
  reading?: unknown;
};

/** The gateway's `voice-device-speaker` status, as the composer takes it. */
export function speakerState(value: any): GatewaySpeakerState {
  const text = (v: unknown) =>
    typeof v === "string" && v ? { value: v } : undefined;
  return {
    running: value?.running === true,
    playing: value?.playing === true,
    paused: value?.paused === true,
    queued: Number.isFinite(value?.queued) ? Number(value.queued) : 0,
    ...(typeof value?.name === "string" ? { name: value.name } : {}),
    ...(text(value?.device) ? { device: value.device } : {}),
    ...(text(value?.attachment) ? { attachment: value.attachment } : {}),
    ...(text(value?.workspace) ? { workspace: value.workspace } : {}),
    ...(typeof value?.live === "boolean" ? { live: value.live } : {}),
    ...(text(value?.error) ? { error: value.error } : {}),
    ...(value?.reading ? { reading: value.reading } : {}),
  };
}

export const SPEAKER_TIMEOUT = 15_000;
/** The longest a spoken approval holds the gateway's utterances (`holdSpeech`): longer than
 * any approval (the hub waits 60 s for the read-back, then 15 s for the confirmation). */
export const HOLD_MAX_MS = 120_000;

/**
 * What a pending `say` rejects with when voice ended under it (a call, Stop, twr leaving the
 * screen) or the speaker was let go: the words were cut off, never said. A read-back that
 * ends so must not open a spoken approval's confirmation window.
 */
export const VOICE_ENDED = "Voice ended before twr finished saying it";

/** `say`'s rejection when voice ended under it (`VOICE_ENDED`). */
export const isVoiceEnded = (error: unknown) =>
  error instanceof Error && error.message === VOICE_ENDED;

/** One of the gateway's utterances (`voice-speak`, `voice-audio`). */
type GatewayUtterance = DesktopEvent & {
  id?: number;
  text?: string;
  voice?: string | null;
  rate?: number;
  lang?: string | null;
  seq?: number;
  pcm?: string;
  last?: boolean;
  speaker?: unknown;
};

export interface GatewaySpeakerOptions {
  /** What the speaker does changed (an utterance began or ended, the gateway's state). */
  changed?(): void;
  /** The gateway's report of the speaker (`voice-device-speaker`), as taken. */
  reported?(state: GatewaySpeakerState): void;
  /** An utterance that is neither the gateway's nor this device's own words ended (a
   * voice's preview), before anything else is done with it. */
  otherEnded?(id: number): void;
  /** What `start` sends the gateway beyond `op` (the desktop's `keep_live`, `kind`). */
  start?: Json;
  /** The gateway's other events (previews, downloads): one subscription for both. */
  otherEvent?(event: DesktopEvent): void;
}

export interface GatewaySpeaker {
  /** Starts, controls or stops the speaker: the gateway's status after. */
  speaker(op: SpeakerOp): Promise<GatewaySpeakerState>;
  /** The gateway's status, changing nothing; rejects on an older gateway (no `status`). */
  status(): Promise<GatewaySpeakerState>;
  /** Says the device's own words (see `NativeVoice.say`). */
  say(text: string): Promise<"completed" | "stopped">;
  stopSaying(): Promise<void>;
  holdSpeech(held: boolean): void;
  /** The player's end of utterance `id`: said to its end, or failed with `error`. */
  finished(id: number, error?: string): void;
  /** Voice ended under everything (a call, Stop, the connection or the app going): what plays
   * stops being followed, what waited goes, the device's own words reject (`VOICE_ENDED`),
   * and the speaker counts as stopped. Whether it ran. */
  end(): boolean;
  /** What plays is no longer the gateway's (a preview took the voice). */
  forgetCurrent(): void;
  /** The connection to the gateway was lost: its utterance being said stops (its ack could
   * not reach the gateway, which gives up on it and goes on) and what waited goes; the
   * device's own words go on. */
  interrupt(): void;
  /** A new id for the device's own words and previews (negative: never acked). */
  localId(): number;
  /** The gateway's last status of the speaker. */
  readonly state: GatewaySpeakerState;
  /** It runs, as last told (`end` counts it stopped at once). */
  running(): boolean;
  /** Something is said now: the gateway's utterance or the device's own words. */
  speaking(): boolean;
  /** A reply is being read: said now, the device's own words, or the speaker playing. */
  reading(): boolean;
  /** When the voice last fell silent (`Date.now()`). */
  lastSpoke(): number;
  dispose(): void;
}

export function createGatewaySpeaker(
  player: UtterancePlayer,
  gateway: VoiceGateway,
  options: GatewaySpeakerOptions = {},
): GatewaySpeaker {
  const changed = () => options.changed?.();
  // The device's own words (a spoken approval's read-back, a briefing): negative ids like a
  // preview's, never acked to the gateway; each resolves `completed` once said, `stopped`
  // once cut short (`endOwnWords`), and rejects (`VOICE_ENDED`) when voice ends under it.
  const ownWords = new Map<
    number,
    { resolve(end: "completed" | "stopped"): void; reject(e: Error): void }
  >();
  // The gateway's utterances that came while the device said its own words or a spoken
  // approval held the speaker (`holdSpeech`): they wait, in order, and play once both are
  // over; one the gateway stops meanwhile goes. A hold is let go by itself after
  // `HOLD_MAX_MS`, should nothing let it go.
  let speechHeld = false;
  let holdTimer: ReturnType<typeof setTimeout> | undefined;
  let heldSpeech: GatewayUtterance[] = [];
  const holding = () => speechHeld || ownWords.size > 0;
  // The gateway's last state of the speaker, the utterance said or played now (one at a
  // time; previews aside), and when the voice last fell silent.
  let running = false;
  let speakerNow = speakerState(undefined);
  let current: number | undefined;
  let lastSpoke = -Infinity;
  let localIds = 0;
  const saying = (id: number | undefined) => {
    if (current !== undefined && id === undefined) lastSpoke = Date.now();
    current = id;
  };
  const said = (id: number, error?: string) => {
    const waiting = ownWords.get(id);
    if (!waiting) return false;
    ownWords.delete(id);
    lastSpoke = Date.now();
    changed();
    if (error) waiting.reject(new Error(error));
    else waiting.resolve("completed");
    releaseSpeech();
    return true;
  };
  /**
   * Settles every word of the device's own still waiting: `stopped` when stopped or replaced
   * here, or cut short by anything that stops the voice without an end of it (the speaker
   * paused, skipped, silenced or stopped, the gateway's utterance taking the voice); rejected
   * (`VOICE_ENDED`) when voice ended under them, so a read-back cut off never counts as said.
   */
  const endOwnWords = (ended = false, release = true) => {
    if (!ownWords.size) return;
    const waiting = [...ownWords.values()];
    ownWords.clear();
    lastSpoke = Date.now();
    changed();
    for (const w of waiting) {
      if (ended) w.reject(new Error(VOICE_ENDED));
      else w.resolve("stopped");
    }
    if (release) releaseSpeech();
  };
  const finished = (id: number, error?: string) => {
    if (id === current) {
      saying(undefined);
      changed();
    }
    if (said(id, error)) return;
    options.otherEnded?.(id);
    // The device's own utterances (previews) are no utterance of the gateway's.
    if (id < 0) return;
    void gateway
      .request(
        "voice-speaker",
        error ? { op: "failed", id, error } : { op: "said", id },
        SPEAKER_TIMEOUT,
      )
      .catch(() => {});
  };
  const take = (value: unknown) => {
    const state = speakerState(value);
    running = state.running;
    speakerNow = state;
    changed();
    return state;
  };
  /** Says or plays one of the gateway's utterances (or a piece of one) now. */
  function play(value: GatewayUtterance) {
    if (value.type === "voice-speak") {
      const id = value.id;
      if (!Number.isSafeInteger(id) || typeof value.text !== "string") return;
      // The gateway's utterance takes the voice: what the device said of its own is cut short.
      endOwnWords();
      saying(id);
      changed();
      player
        .speak({
          id: id!,
          text: value.text,
          voice: typeof value.voice === "string" ? value.voice : null,
          rate: Number.isFinite(value.rate) ? value.rate : 0,
          lang: typeof value.lang === "string" ? value.lang : null,
        })
        .catch((error) => finished(id!, failure(error)));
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
        changed();
      }
      player
        .playAudio({
          id: id!,
          seq: value.seq!,
          pcm: value.pcm,
          sampleRate: value.rate!,
          last: value.last === true,
        })
        .catch((error) => finished(id!, failure(error)));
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
    const value = event as GatewayUtterance;
    if (value.type === "voice-speak" || value.type === "voice-audio") {
      // The device's own words, or a spoken approval, hold it: it waits.
      if (holding()) heldSpeech.push(value);
      else play(value);
    } else if (value.type === "voice-speak-stop") {
      if (Number.isSafeInteger(value.id)) {
        heldSpeech = heldSpeech.filter((held) => held.id !== value.id);
        void player.stopSpeaking({ id: value.id }).catch(() => {});
        if (value.id === current) {
          saying(undefined);
          changed();
        }
      }
    } else if (value.type === "voice-device-speaker" && value.speaker) {
      const state = speakerState(value.speaker);
      running = state.running;
      speakerNow = state;
      if (!state.running) {
        void player.stopSpeaking({}).catch(() => {});
        saying(undefined);
        heldSpeech = [];
        endOwnWords();
      }
      changed();
      options.reported?.(state);
    } else options.otherEvent?.(event);
  });
  return {
    async speaker(op) {
      if (
        op === "pause" ||
        op === "skip" ||
        op === "silence" ||
        op === "stop"
      ) {
        void player.stopSpeaking({}).catch(() => {});
        saying(undefined);
        // The gateway drops what it sent (and sends it again on resume): nothing that waited
        // plays now.
        heldSpeech = [];
        endOwnWords();
      }
      return take(
        await gateway.request(
          "voice-speaker",
          op === "start" ? { ...options.start, op } : { op },
          SPEAKER_TIMEOUT,
        ),
      );
    },
    async status() {
      return take(
        await gateway.request(
          "voice-speaker",
          { op: "status" },
          SPEAKER_TIMEOUT,
        ),
      );
    },
    async say(text) {
      const id = --localIds;
      // One voice at a time: what the device says of the gateway's waits (VoiceDock pauses
      // it), and a word of its own replaces the last one.
      for (const old of ownWords.keys())
        void player.stopSpeaking({ id: old }).catch(() => {});
      // What the gateway sent meanwhile keeps waiting: these words come first.
      endOwnWords(false, false);
      const done = new Promise<"completed" | "stopped">((resolve, reject) =>
        ownWords.set(id, { resolve, reject }),
      );
      changed();
      try {
        await player.speak({ id, text, voice: null, lang: "en" });
      } catch (error) {
        ownWords.delete(id);
        changed();
        releaseSpeech();
        throw error;
      }
      return done;
    },
    async stopSaying() {
      const ids = [...ownWords.keys()];
      endOwnWords();
      await Promise.all(
        ids.map((id) => player.stopSpeaking({ id }).catch(() => {})),
      );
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
    finished,
    end() {
      const was = running;
      running = false;
      saying(undefined);
      heldSpeech = [];
      endOwnWords(true);
      changed();
      return was;
    },
    forgetCurrent() {
      saying(undefined);
      changed();
    },
    interrupt() {
      if (current !== undefined)
        void player.stopSpeaking({ id: current }).catch(() => {});
      saying(undefined);
      heldSpeech = [];
      changed();
    },
    localId: () => --localIds,
    get state() {
      return speakerNow;
    },
    running: () => running,
    speaking: () => current !== undefined || ownWords.size > 0,
    reading: () =>
      current !== undefined ||
      ownWords.size > 0 ||
      (running &&
        !speakerNow.paused &&
        (speakerNow.playing || speakerNow.queued > 0)),
    lastSpoke: () => lastSpoke,
    dispose() {
      offGateway();
      clearTimeout(holdTimer);
      holdTimer = undefined;
      speechHeld = false;
      running = false;
      saying(undefined);
      heldSpeech = [];
      endOwnWords(true);
      changed();
    },
  };
}

/** A player's failure, one line, for the gateway's `failed` ack. */
function failure(error: unknown) {
  return String((error as Error)?.message || error);
}

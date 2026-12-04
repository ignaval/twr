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
  /**
   * `error`: it came from the app leaving the foreground, and voice mode ends. `background`:
   * whether twr is in the background now.
   */
  background?: boolean;
  /** `background`: voice goes on there (the setting is on and a session was). */
  kept?: boolean;
  /** iOS: a call, Siri or another app's audio interrupted listening and the voice. */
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
   * `active` while a hands-free session or reading aloud is on: what may go on in the
   * background, and while the headset's buttons are twr's. Counts and a state only.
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
 * What a media control does (docs/voice.md, On a phone): play/pause is Quiet while twr speaks,
 * else it starts or ends hands-free; play and pause only start or end; held (Android), push to
 * talk while hands-free is off; stop ends voice.
 */
export type RemoteAction =
  | "quiet"
  | "startHandsFree"
  | "endHandsFree"
  | "talkStart"
  | "talkEnd"
  | "stop";

export function remoteAction(
  command: RemoteCommand,
  now: { speaking: boolean; handsFree: boolean; talking?: boolean },
): RemoteAction | undefined {
  switch (command) {
    case "togglePlayPause":
      return now.speaking
        ? "quiet"
        : now.handsFree
          ? "endHandsFree"
          : "startHandsFree";
    case "play":
      return now.speaking || now.handsFree ? undefined : "startHandsFree";
    case "pause":
      return now.speaking
        ? "quiet"
        : now.handsFree
          ? "endHandsFree"
          : undefined;
    case "stop":
      return "stop";
    case "talkStart":
      // Hands-free hears already; while twr speaks, the press is Quiet first.
      return now.handsFree ? undefined : now.speaking ? "quiet" : "talkStart";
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
   * session is on is this adapter's own: a hands-free session started here, or the speaker.
   */
  show(status: Partial<VoiceStatus>): void;
  /** A haptic tick; nothing where the phone has none. */
  haptic(kind: HapticKind): void;
  /** iOS's Live Activity, started with hands-free and ended with it. No-ops elsewhere. */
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
  /** twr left the screen or came back, and whether voice went on there. */
  onBackground(
    callback: (state: { background: boolean; kept: boolean }) => void,
  ): () => void;
  /** Voice would go on if twr left the screen now: the setting is on and a session is. */
  keepsInBackground(): boolean;
}

/** One of twr's natural voices (`<model>/<voice>`): the hub's computer makes it. */
export const isNatural = (voice: string) => voice.includes("/");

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
  // here) or the speaker runs; the words are the dock's (`show`).
  let handsFree = false;
  let backgroundEnabled = false;
  let shown: VoiceStatus = { state: "idle", waiting: 0 };
  let sent = "";
  const status = (more?: Partial<VoiceStatus>): VoiceStatus => ({
    state: more?.state ?? shown.state,
    waiting: Math.max(0, Math.floor(more?.waiting ?? shown.waiting) || 0),
  });
  const active = () => handsFree || running;
  const sync = () => {
    const next = { active: active(), ...status() };
    const key = JSON.stringify(next);
    if (key === sent) return;
    sent = key;
    void plugin.setSession(next).catch(() => {});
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
  let running = false;
  // twr's own words said by the phone (a spoken approval's read-back, a briefing): negative
  // ids like a preview's, never acked to the gateway; each resolves once said or stopped.
  const saying = new Map<number, { resolve(): void; reject(e: Error): void }>();
  const said = (id: number, error?: string) => {
    const waiting = saying.get(id);
    if (!waiting) return false;
    saying.delete(id);
    if (error) waiting.reject(new Error(error));
    else waiting.resolve();
    return true;
  };
  const stopSaying = () => {
    const waiting = [...saying.values()];
    saying.clear();
    for (const w of waiting) w.resolve();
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
    if (op === "pause" || op === "skip" || op === "silence" || op === "stop")
      void plugin.stopSpeaking({}).catch(() => {});
    const state = speakerState(
      await gateway.request("voice-speaker", { op }, SPEAKER_TIMEOUT),
    );
    running = state.running;
    sync();
    return state;
  };
  const native = plugin.addListener("voice", (event) => {
    switch (event.type) {
      case "background":
        backgroundListeners.forEach((listener) =>
          listener({
            background: event.background === true,
            kept: event.kept === true,
          }),
        );
        return;
      case "remote":
        // The background notification's Stop has ended listening and the voice already
        // (Android): this phone's speaker stops too, so nothing more is read.
        if (
          event.command === "stop" &&
          event.source === "notification" &&
          running
        )
          void speaker("stop").catch(() => {});
        if (event.command)
          remoteListeners.forEach((listener) =>
            listener(event.command!, event.source || "media"),
          );
        return;
      case "spoken":
        if (Number.isSafeInteger(event.id)) void ack(event.id!);
        return;
      case "speakError":
        if (Number.isSafeInteger(event.id))
          void ack(event.id!, event.message || "The phone could not say it");
        return;
      case "error":
        // A recognition error ends hands-free (the session hears it as one).
        handsFree = false;
        sync();
        emit({ type: "error", message: event.message || "Voice failed" });
        // Voice mode is foreground only: leaving the app ends this phone's speaker too.
        if (event.background && running) void speaker("stop").catch(() => {});
        return;
      case "speechStart":
      case "partial":
      case "final":
      case "level":
        emit({
          type: event.type,
          text: event.text,
          level: event.level,
        });
    }
  });
  const offGateway = gateway.onEvent((event) => {
    const value = event as DesktopEvent & {
      id?: number;
      text?: string;
      voice?: string | null;
      rate?: number;
      lang?: string | null;
      seq?: number;
      pcm?: string;
      last?: boolean;
      install?: any;
    };
    if (value.type === "voice-speak") {
      const id = value.id;
      if (!Number.isSafeInteger(id) || typeof value.text !== "string") return;
      plugin
        .speak({
          id: id!,
          text: value.text,
          voice: typeof value.voice === "string" ? value.voice : null,
          rate: Number.isFinite(value.rate) ? value.rate : 0,
          lang: typeof value.lang === "string" ? value.lang : null,
        })
        .catch((error) => void ack(id!, String(error?.message || error)));
    } else if (value.type === "voice-audio") {
      const id = value.id;
      if (
        !Number.isSafeInteger(id) ||
        !Number.isSafeInteger(value.seq) ||
        typeof value.pcm !== "string" ||
        !Number.isFinite(value.rate)
      )
        return;
      plugin
        .playAudio({
          id: id!,
          seq: value.seq!,
          pcm: value.pcm,
          sampleRate: value.rate!,
          last: value.last === true,
        })
        .catch((error) => void ack(id!, String(error?.message || error)));
    } else if (value.type === "voice-preview-error") {
      if (Number.isSafeInteger(value.id)) {
        void plugin.stopSpeaking({ id: value.id }).catch(() => {});
        endPreview(value.id);
      }
    } else if (value.type === "voice-install" && value.install) {
      voiceEvent({ type: "install", install: value.install });
    } else if (value.type === "voice-speak-stop") {
      if (Number.isSafeInteger(value.id))
        void plugin.stopSpeaking({ id: value.id }).catch(() => {});
    } else if (value.type === "voice-device-speaker" && value.speaker) {
      const state = speakerState(value.speaker);
      running = state.running;
      sync();
      if (!state.running) void plugin.stopSpeaking({}).catch(() => {});
      emit({ type: "speaker", speaker: state });
    }
  });
  return {
    status: () => plugin.status(),
    async start(options) {
      if (options.mode === "one-shot")
        throw new Error("One-shot voice capture is not supported on mobile");
      await plugin.start(options);
      handsFree = options.mode === "hands-free";
      sync();
    },
    stop() {
      handsFree = false;
      sync();
      return plugin.stop();
    },
    cancel() {
      handsFree = false;
      sync();
      return plugin.cancel();
    },
    async say(text) {
      const id = --localPreview;
      // One voice at a time: what the phone says of the gateway's waits (VoiceDock pauses
      // it), and a word of its own replaces the last one.
      for (const old of saying.keys())
        void plugin.stopSpeaking({ id: old }).catch(() => {});
      stopSaying();
      const done = new Promise<void>((resolve, reject) =>
        saying.set(id, { resolve, reject }),
      );
      try {
        await plugin.speak({ id, text, voice: null, lang: "en" });
      } catch (error) {
        said(id);
        throw error;
      }
      return done;
    },
    async stopSaying() {
      const ids = [...saying.keys()];
      stopSaying();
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
        sync();
      },
      haptic(kind) {
        void plugin.haptic({ kind }).catch(() => {});
      },
      liveActivity: {
        async start(more) {
          const { started } = await plugin
            .liveActivityStart(status(more))
            .catch(() => ({ started: false }));
          return started;
        },
        update(more) {
          void plugin.liveActivityUpdate(status(more)).catch(() => {});
        },
        end() {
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
      keepsInBackground: () => backgroundEnabled && active(),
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
      handsFree = false;
      running = false;
      sync();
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

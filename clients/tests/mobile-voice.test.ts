import { describe, expect, it, vi } from "vitest";
vi.mock("@capacitor/core", () => ({
  Capacitor: {
    isNativePlatform: () => false,
    isPluginAvailable: () => false,
  },
  registerPlugin: () => ({}),
}));
import {
  createMobileVoice,
  HOLD_MAX_MS,
  isVoiceEnded,
  mobileVoice,
  QUIET_GRACE_MS,
  READING_GRACE_MS,
  remoteAction,
  speakerState,
  type VoicePlugin,
  type VoicePluginEvent,
} from "../mobile/src/voice";
import {
  createNativeCapture,
  type NativeVoiceEvent,
  type VoiceCaptureStatus,
} from "../shared/voice";
import type { DesktopEvent } from "../shared/types";

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

const hubVoices = {
  by_language: { es: "kokoro/ef_dora" },
  can_install: true,
  natural: {
    voices: [
      {
        id: "kokoro/ef_dora",
        name: "Kokoro Dora",
        engine: "twr",
        model: "kokoro",
        languages: ["es"],
        locale: "es-ES",
        quality: "neural",
        ready: true,
      },
    ],
    models: [
      {
        name: "kokoro",
        title: "Kokoro",
        installed: true,
        bytes: 1,
        size: "350 MB",
        license: "Apache-2.0",
        needs: null,
      },
    ],
  },
};

function rig(
  options: {
    speakFails?: string;
    audioFails?: string;
    hub?: any;
    background?: boolean;
  } = {},
) {
  let backgroundEnabled = options.background === true;
  let native: ((event: VoicePluginEvent) => void) | undefined;
  const removed = vi.fn(async () => {});
  const plugin = {
    status: vi.fn(async (): Promise<VoiceCaptureStatus> => ({
      available: true,
      local: true,
    })),
    start: vi.fn(async () => {}),
    stop: vi.fn(async () => {}),
    cancel: vi.fn(async () => {}),
    speak: vi.fn(async () => {
      if (options.speakFails) throw new Error(options.speakFails);
    }),
    stopSpeaking: vi.fn(async () => {}),
    playAudio: vi.fn(async () => {
      if (options.audioFails) throw new Error(options.audioFails);
    }),
    voices: vi.fn(async () => ({
      voices: [
        {
          id: "com.apple.voice.premium.en-US.Ava",
          name: "Ava",
          language: "en-US",
          quality: "premium" as const,
        },
        {
          id: "es-us-x-esd-network",
          name: "Spanish (United States) · ESD",
          language: "es-US",
          quality: "enhanced" as const,
          network: true,
        },
        {
          id: "fr-fr-x-frd-local",
          name: "French",
          language: "fr-FR",
          quality: "default" as const,
        },
        {
          id: "es-es-x-eed-local",
          name: "Spanish (Spain)",
          language: "es-ES",
          quality: "default" as const,
          installed: false,
        },
      ],
    })),
    capabilities: vi.fn(async () => ({
      background: true,
      backgroundEnabled,
      backgroundActive: false,
      headsetControls: true,
      headsetLongPress: false,
      haptics: true,
      liveActivity: true,
    })),
    setBackground: vi.fn(async ({ enabled }: { enabled: boolean }) => {
      backgroundEnabled = enabled;
      return { enabled };
    }),
    setSession: vi.fn(async () => {}),
    haptic: vi.fn(async () => {}),
    liveActivityStart: vi.fn(async () => ({ started: true })),
    liveActivityUpdate: vi.fn(async () => {}),
    liveActivityEnd: vi.fn(async () => {}),
    addListener: vi.fn(async (_name: "voice", callback) => {
      native = callback;
      return { remove: removed };
    }),
  } satisfies VoicePlugin;
  const gatewayListeners = new Set<(event: DesktopEvent) => void>();
  const status = {
    running: true,
    playing: false,
    paused: false,
    queued: 0,
    live: true,
    name: "Pixel phone",
    workspace: "default",
  };
  const request = vi.fn(async (method: string, params?: any) =>
    method === "voice-voices"
      ? (options.hub ?? hubVoices)
      : method === "voice-select"
        ? { by_language: { [params.lang]: params.voice } }
        : method === "voice-preview"
          ? { id: 41 }
          : method === "voice-install" || method === "voice-preview-stop"
            ? null
            : params?.op === "said" || params?.op === "failed"
              ? { acked: true }
              : { ...status, running: params?.op !== "stop" },
  );
  const voice = createMobileVoice(plugin, {
    request,
    onEvent: (callback) => {
      gatewayListeners.add(callback);
      return () => gatewayListeners.delete(callback);
    },
  });
  const events: NativeVoiceEvent[] = [];
  voice.onEvent((event) => events.push(event));
  return {
    voice,
    plugin,
    request,
    events,
    removed,
    native: (event: VoicePluginEvent) => native!(event),
    gateway: (event: Record<string, unknown>) =>
      gatewayListeners.forEach((listener) =>
        listener(event as unknown as DesktopEvent),
      ),
    gatewayListeners,
  };
}

describe("mobile voice", () => {
  it("rejects direct one-shot calls without changing ordinary native modes", async () => {
    const r = rig();
    await expect(r.voice.start({ mode: "one-shot", hint: [] })).rejects.toThrow(
      "not supported",
    );
    expect(r.plugin.start).not.toHaveBeenCalled();
    await r.voice.start({ mode: "push", hint: ["api"] });
    expect(r.plugin.start).toHaveBeenCalledExactlyOnceWith({
      mode: "push",
      hint: ["api"],
    });
    r.voice.dispose();
  });

  it("passes recognition events through to the composer's capture", async () => {
    const r = rig();
    await flush();
    const capture = createNativeCapture(r.voice);
    const heard: string[] = [];
    await capture.start(
      "hands-free",
      {
        speechStart: () => heard.push("start"),
        partial: (text) => heard.push(`partial:${text}`),
        final: (text) => heard.push(`final:${text}`),
        level: (level) => heard.push(`level:${level}`),
        error: (message) => heard.push(`error:${message}`),
      },
      ["api", "web"],
    );
    expect(r.plugin.start).toHaveBeenCalledWith({
      mode: "hands-free",
      hint: ["api", "web"],
    });
    r.native({ type: "speechStart" });
    r.native({ type: "level", level: 0.4 });
    r.native({ type: "partial", text: "ask the" });
    r.native({ type: "final", text: "ask the api thread" });
    r.native({ type: "error", message: "Speech recognition is off" });
    expect(heard).toEqual([
      "start",
      "level:0.4",
      "partial:ask the",
      "final:ask the api thread",
      "error:Speech recognition is off",
    ]);
    await capture.stop();
    expect(r.plugin.stop).toHaveBeenCalled();
    await capture.cancel();
    expect(r.plugin.cancel).toHaveBeenCalled();
    expect(await r.voice.status()).toEqual({ available: true, local: true });
  });

  it("names each utterance from start to final, and passes setDeaf to the plugin", async () => {
    const r = rig();
    await flush();
    const setDeaf = vi.fn(async (_options: { deaf: boolean }) => {});
    r.plugin.status.mockResolvedValueOnce({
      available: true,
      local: true,
      utterances: true,
    });
    (r.plugin as VoicePlugin).setDeaf = setDeaf;
    // The phone's recognizer vouches for its utterances: spoken approvals can be on.
    expect(await r.voice.status()).toMatchObject({ utterances: true });
    const capture = createNativeCapture(r.voice);
    const heard: string[] = [];
    await capture.start(
      "hands-free",
      {
        speechStart: (u) => heard.push(`start:${u}`),
        partial: (text) => heard.push(`partial:${text}`),
        final: (text, u) => heard.push(`final:${text}:${u}`),
        error: (message) => heard.push(`error:${message}`),
      },
      [],
    );
    r.native({ type: "speechStart", utterance: 4 });
    r.native({ type: "partial", text: "confirm", utterance: 4 });
    r.native({ type: "final", text: "confirm allow", utterance: 4 });
    // Words with no start to tie them to: no id, so never a confirmation.
    r.native({ type: "final", text: "allow it" });
    // An id that isn't one is dropped.
    r.native({ type: "final", text: "x", utterance: 1.5 });
    r.native({ type: "error", message: "Busy", utterance: 5 });
    expect(heard).toEqual([
      "start:4",
      "partial:confirm",
      "final:confirm allow:4",
      "final:allow it:undefined",
      "final:x:undefined",
      "error:Busy",
    ]);
    expect(r.events.at(-1)).toEqual({
      type: "error",
      message: "Busy",
      utterance: 5,
    });
    // Going deaf reaches the plugin, which drops the recognition under way.
    capture.setDeaf!(true);
    capture.setDeaf!(false);
    await flush();
    expect(setDeaf.mock.calls).toEqual([[{ deaf: true }], [{ deaf: false }]]);
    r.voice.dispose();
  });

  it("says the gateway's utterances and acks each one", async () => {
    const r = rig();
    await flush();
    r.gateway({
      type: "voice-speak",
      id: 7,
      text: "The tests pass.",
      voice: "Ava",
      rate: 180,
    });
    expect(r.plugin.speak).toHaveBeenCalledWith({
      id: 7,
      text: "The tests pass.",
      voice: "Ava",
      rate: 180,
      // An older gateway names no language: the phone's own then.
      lang: null,
    });
    r.native({ type: "spoken", id: 7 });
    expect(r.request).toHaveBeenCalledWith(
      "voice-speaker",
      { op: "said", id: 7 },
      15000,
    );
    r.native({ type: "speakError", id: 8, message: "No voice installed" });
    expect(r.request).toHaveBeenCalledWith(
      "voice-speaker",
      { op: "failed", id: 8, error: "No voice installed" },
      15000,
    );
    // A malformed utterance is ignored, never said.
    r.gateway({ type: "voice-speak", id: "x", text: "hi" });
    r.gateway({ type: "voice-speak", id: 9 });
    expect(r.plugin.speak).toHaveBeenCalledTimes(1);
    r.gateway({ type: "voice-speak-stop", id: 7 });
    expect(r.plugin.stopSpeaking).toHaveBeenCalledWith({ id: 7 });
    // Recognition events never ack anything.
    expect(r.events).toEqual([]);
  });

  it("acks a failure when the platform voice cannot start", async () => {
    const r = rig({ speakFails: "TextToSpeech is not ready" });
    await flush();
    r.gateway({ type: "voice-speak", id: 3, text: "Hello." });
    await flush();
    expect(r.request).toHaveBeenCalledWith(
      "voice-speaker",
      { op: "failed", id: 3, error: "TextToSpeech is not ready" },
      15000,
    );
  });

  it("maps the gateway speaker state to speaker events", async () => {
    const r = rig();
    await flush();
    r.gateway({
      type: "voice-device-speaker",
      speaker: {
        running: true,
        playing: true,
        paused: false,
        queued: 2,
        live: true,
        name: "Pixel phone",
      },
    });
    expect(r.events).toEqual([
      {
        type: "speaker",
        speaker: {
          running: true,
          playing: true,
          paused: false,
          queued: 2,
          name: "Pixel phone",
        },
      },
    ]);
    expect(r.plugin.stopSpeaking).not.toHaveBeenCalled();
    // A speaker that ended silences the platform voice.
    r.gateway({ type: "voice-device-speaker", speaker: { running: false } });
    expect(r.events[1]).toEqual({
      type: "speaker",
      speaker: { running: false, playing: false, paused: false, queued: 0 },
    });
    expect(r.plugin.stopSpeaking).toHaveBeenCalledWith({});
    expect(speakerState({ queued: "lots" }).queued).toBe(0);
  });

  it("sends speaker ops to the gateway and stops the voice at once for barge-in", async () => {
    const r = rig();
    await flush();
    const started = await r.voice.speaker!("start");
    expect(started).toEqual({
      running: true,
      playing: false,
      paused: false,
      queued: 0,
      name: "Pixel phone",
    });
    expect(r.request).toHaveBeenLastCalledWith(
      "voice-speaker",
      { op: "start" },
      15000,
    );
    expect(r.plugin.stopSpeaking).not.toHaveBeenCalled();
    for (const op of ["pause", "skip", "silence"] as const) {
      r.plugin.stopSpeaking.mockClear();
      await r.voice.speaker!(op);
      expect(r.plugin.stopSpeaking).toHaveBeenCalledWith({});
      expect(r.request).toHaveBeenLastCalledWith(
        "voice-speaker",
        { op },
        15000,
      );
    }
    r.plugin.stopSpeaking.mockClear();
    await r.voice.speaker!("resume");
    expect(r.plugin.stopSpeaking).not.toHaveBeenCalled();
    const stopped = await r.voice.speaker!("stop");
    expect(stopped.running).toBe(false);
  });

  it("ends this phone's speaker when the app leaves the foreground", async () => {
    const r = rig();
    await flush();
    await r.voice.speaker!("start");
    r.native({
      type: "error",
      message: "Voice mode stops while the app is in the background",
      background: true,
    });
    await flush();
    // Said to be the end of listening, so the session (and a spoken approval) ends with it.
    expect(r.events).toContainEqual({
      type: "error",
      message: "Voice mode stops while the app is in the background",
      background: true,
    });
    expect(r.request).toHaveBeenLastCalledWith(
      "voice-speaker",
      { op: "stop" },
      15000,
    );
  });

  it("lets go of everything when the hub connection closes", async () => {
    const r = rig();
    await flush();
    r.voice.dispose();
    await flush();
    expect(r.gatewayListeners.size).toBe(0);
    expect(r.removed).toHaveBeenCalled();
    expect(r.plugin.cancel).toHaveBeenCalled();
    r.native({ type: "final", text: "late" });
    expect(r.events).toEqual([]);
  });

  it("is only offered where the native plugin exists", () => {
    expect(
      mobileVoice({ request: async () => ({}), onEvent: () => () => {} }),
    ).toBeUndefined();
  });

  it("plays a natural voice's audio pieces and acks the utterance like a spoken one", async () => {
    const r = rig();
    await flush();
    r.gateway({
      type: "voice-audio",
      id: 5,
      seq: 0,
      rate: 24000,
      pcm: "AAAA",
      last: false,
    });
    r.gateway({
      type: "voice-audio",
      id: 5,
      seq: 1,
      rate: 24000,
      pcm: "",
      last: true,
    });
    expect(r.plugin.playAudio).toHaveBeenNthCalledWith(1, {
      id: 5,
      seq: 0,
      pcm: "AAAA",
      sampleRate: 24000,
      last: false,
    });
    expect(r.plugin.playAudio).toHaveBeenNthCalledWith(2, {
      id: 5,
      seq: 1,
      pcm: "",
      sampleRate: 24000,
      last: true,
    });
    r.native({ type: "spoken", id: 5 });
    expect(r.request).toHaveBeenCalledWith(
      "voice-speaker",
      { op: "said", id: 5 },
      15000,
    );
    // Malformed audio is ignored.
    r.gateway({
      type: "voice-audio",
      id: 6,
      seq: "0",
      rate: 24000,
      pcm: "AAAA",
    });
    r.gateway({ type: "voice-audio", id: 6, seq: 0, rate: 24000 });
    expect(r.plugin.playAudio).toHaveBeenCalledTimes(2);
  });

  it("acks a failure when the phone refuses a piece of audio", async () => {
    const r = rig({ audioFails: "A piece of the audio went missing" });
    await flush();
    r.gateway({
      type: "voice-audio",
      id: 4,
      seq: 0,
      rate: 24000,
      pcm: "AAAA",
      last: true,
    });
    await flush();
    expect(r.request).toHaveBeenCalledWith(
      "voice-speaker",
      { op: "failed", id: 4, error: "A piece of the audio went missing" },
      15000,
    );
  });

  it("passes a message's language to the phone's voice", async () => {
    const r = rig();
    await flush();
    r.gateway({
      type: "voice-speak",
      id: 2,
      text: "Hola.",
      voice: null,
      rate: 0,
      lang: "es",
    });
    expect(r.plugin.speak).toHaveBeenCalledWith({
      id: 2,
      text: "Hola.",
      voice: null,
      rate: 0,
      lang: "es",
    });
  });

  it("lists the phone's voices of English and Spanish with the hub's natural ones", async () => {
    const r = rig();
    const listing = await r.voice.voices.list();
    expect(listing.voices.map((v) => [v.id, v.engine, v.languages])).toEqual([
      ["com.apple.voice.premium.en-US.Ava", "system", ["en"]],
      ["es-us-x-esd-network", "system", ["es"]],
      ["kokoro/ef_dora", "twr", ["es"]],
    ]);
    expect(listing.voices[1].network).toBe(true);
    expect(listing.byLanguage).toEqual({ es: "kokoro/ef_dora" });
    expect(listing.naturalWhere).toBe("hub");
    expect(listing.canInstall).toBe(true);
    expect(listing.models[0].needs).toBeUndefined();
    // A hub without natural voices still lists the phone's.
    const bare = await rig({
      hub: {
        by_language: {},
        natural: { voices: [], models: [], error: "no `twr voices`" },
      },
    }).voice.voices.list();
    expect(bare.voices).toHaveLength(2);
    expect(bare.naturalProblem).toBe("no `twr voices`");
    expect(bare.canInstall).toBe(false);
  });

  it("previews a phone voice on the phone and a natural one through the gateway", async () => {
    const r = rig();
    await flush();
    const seen: unknown[] = [];
    r.voice.voices.onEvent((e) => seen.push(e));
    await r.voice.voices.preview("com.apple.voice.premium.en-US.Ava", "en");
    const local = (r.plugin.speak.mock.calls[0] as any)[0];
    expect(local.id).toBeLessThan(0);
    expect(local.voice).toBe("com.apple.voice.premium.en-US.Ava");
    expect(local.text).toContain("read your replies aloud");
    // Its end is no ack of the gateway's.
    r.native({ type: "spoken", id: local.id });
    expect(r.request).not.toHaveBeenCalledWith(
      "voice-speaker",
      expect.objectContaining({ op: "said" }),
      15000,
    );
    expect(seen).toEqual([
      { type: "preview", voice: "com.apple.voice.premium.en-US.Ava" },
      { type: "preview" },
    ]);
    await r.voice.voices.preview("kokoro/ef_dora", "es");
    expect(r.request).toHaveBeenCalledWith(
      "voice-preview",
      { voice: "kokoro/ef_dora", lang: "es" },
      15000,
    );
    await r.voice.voices.stopPreview();
    expect(r.request).toHaveBeenCalledWith("voice-preview-stop", {}, 15000);
    expect(r.plugin.stopSpeaking).toHaveBeenLastCalledWith({ id: 41 });
  });

  it("forwards the hub's download progress and saves a choice through the gateway", async () => {
    const r = rig();
    await flush();
    const seen: unknown[] = [];
    r.voice.voices.onEvent((e) => seen.push(e));
    r.gateway({
      type: "voice-install",
      install: { model: "kokoro", phase: "downloading", bytes: 1, total: 2 },
    });
    expect(seen).toEqual([
      {
        type: "install",
        install: { model: "kokoro", phase: "downloading", bytes: 1, total: 2 },
      },
    ]);
    await r.voice.voices.select("en", "com.apple.voice.premium.en-US.Ava");
    expect(r.request).toHaveBeenCalledWith(
      "voice-select",
      { lang: "en", voice: "com.apple.voice.premium.en-US.Ava" },
      15000,
    );
    const installing = r.voice.voices.install("kokoro");
    await flush();
    expect(r.request).toHaveBeenCalledWith(
      "voice-install",
      { model: "kokoro" },
      15000,
    );
    // Another model's end, then this one's: only its own ends the wait.
    r.gateway({
      type: "voice-install",
      install: { model: "supertonic", phase: "done" },
    });
    r.gateway({
      type: "voice-install",
      install: { model: "kokoro", phase: "done" },
    });
    expect((await installing).voices.length).toBeGreaterThan(0);
    const failing = r.voice.voices.install("piper-en");
    await flush();
    r.gateway({
      type: "voice-install",
      install: { model: "piper-en", phase: "error", error: "disk full" },
    });
    await expect(failing).rejects.toThrow("disk full");
  });

  it("tells the plugin when a session is on, with the dock's words only", async () => {
    const r = rig();
    await flush();
    expect(r.plugin.setSession).not.toHaveBeenCalled();
    await r.voice.start({ mode: "hands-free", hint: [] });
    expect(r.plugin.setSession).toHaveBeenLastCalledWith({
      active: true,
      state: "idle",
      waiting: 0,
    });
    r.voice.phone.show({ state: "listening", waiting: 2.7 });
    expect(r.plugin.setSession).toHaveBeenLastCalledWith({
      active: true,
      state: "listening",
      waiting: 2,
    });
    // Nothing changed, nothing sent.
    const calls = r.plugin.setSession.mock.calls.length;
    r.voice.phone.show({ state: "listening" });
    expect(r.plugin.setSession.mock.calls.length).toBe(calls);
    // Hands-free ends but the phone's speaker still reads: still on.
    r.gateway({
      type: "voice-device-speaker",
      speaker: { running: true, playing: true, paused: false, queued: 0 },
    });
    await r.voice.cancel();
    expect(r.plugin.setSession).toHaveBeenLastCalledWith(
      expect.objectContaining({ active: true }),
    );
    r.gateway({
      type: "voice-device-speaker",
      speaker: { running: false, playing: false, paused: false, queued: 0 },
    });
    expect(r.plugin.setSession).toHaveBeenLastCalledWith(
      expect.objectContaining({ active: false }),
    );
    r.voice.dispose();
  });

  it("keeps voice in the background only with the setting on and a session", async () => {
    const r = rig();
    await flush();
    await r.voice.start({ mode: "hands-free", hint: [] });
    expect(r.voice.phone.keepsInBackground()).toBe(false);
    const caps = await r.voice.phone.setBackground(true);
    expect(r.plugin.setBackground).toHaveBeenCalledWith({ enabled: true });
    expect(caps.backgroundEnabled).toBe(true);
    expect(r.voice.phone.keepsInBackground()).toBe(true);
    // A recognition error ends hands-free: nothing is kept.
    r.native({ type: "error", message: "Speech recognition stopped" });
    expect(r.voice.phone.keepsInBackground()).toBe(false);
    expect(r.plugin.setSession).toHaveBeenLastCalledWith(
      expect.objectContaining({ active: false }),
    );
    r.voice.dispose();
  });

  it("reads the saved setting from the phone at start", async () => {
    const r = rig({ background: true });
    await flush();
    await r.voice.start({ mode: "hands-free", hint: [] });
    expect(r.voice.phone.keepsInBackground()).toBe(true);
    await r.voice.stop();
    expect(r.voice.phone.keepsInBackground()).toBe(false);
    r.voice.dispose();
  });

  it("passes background and media control events on, and keeps them from the composer", async () => {
    const r = rig();
    await flush();
    const background: unknown[] = [];
    const remote: unknown[] = [];
    const offBackground = r.voice.phone.onBackground((state) =>
      background.push(state),
    );
    r.voice.phone.onRemote((command, source) => remote.push([command, source]));
    r.native({ type: "background", background: true, kept: true });
    r.native({ type: "remote", command: "togglePlayPause", source: "media" });
    r.native({ type: "remote", command: "stop", source: "notification" });
    r.native({ type: "remote" });
    offBackground();
    r.native({ type: "background", background: false, kept: false });
    expect(background).toEqual([{ background: true, kept: true }]);
    expect(remote).toEqual([
      ["togglePlayPause", "media"],
      ["stop", "notification"],
    ]);
    expect(r.events).toEqual([]);
    r.voice.dispose();
  });

  it("ends voice natively for a media control's Stop as for the notification's", async () => {
    const r = rig();
    await flush();
    await r.voice.start({ mode: "hands-free", hint: [] });
    r.gateway({
      type: "voice-device-speaker",
      speaker: { running: true, playing: true, paused: false, queued: 1 },
    });
    r.native({ type: "remote", command: "stop", source: "media" });
    expect(r.request).toHaveBeenCalledWith(
      "voice-speaker",
      { op: "stop" },
      expect.any(Number),
    );
    expect(r.voice.phone.remoteState().handsFree).toBe(false);
    expect(r.plugin.setSession).toHaveBeenLastCalledWith(
      expect.objectContaining({ active: false }),
    );
    r.voice.dispose();
  });

  it("starts the Live Activity once a hands-free start that was still under way listens", async () => {
    const r = rig();
    await flush();
    let resolveStart!: () => void;
    r.plugin.start.mockImplementationOnce(
      () => new Promise<void>((resolve) => (resolveStart = resolve)),
    );
    const starting = r.voice.start({ mode: "hands-free", hint: [] });
    // The dock shows listening before the microphone is open.
    r.voice.phone.show({ state: "listening", waiting: 1 });
    const activity = r.voice.phone.liveActivity.start({ state: "listening" });
    await flush();
    expect(r.plugin.liveActivityStart).not.toHaveBeenCalled();
    r.voice.phone.show({ waiting: 2 });
    resolveStart();
    await starting;
    expect(await activity).toBe(true);
    expect(r.plugin.liveActivityStart).toHaveBeenCalledWith({
      state: "listening",
      waiting: 2,
    });
    r.voice.phone.liveActivity.update({ state: "speaking" });
    expect(r.plugin.liveActivityUpdate).toHaveBeenCalled();
    r.voice.dispose();
  });

  it("drops a Live Activity asked for while hands-free starts if it never listens", async () => {
    const r = rig();
    await flush();
    const deferStart = () => {
      const control: { resolve(): void; reject(e: Error): void } = {
        resolve: () => {},
        reject: () => {},
      };
      r.plugin.start.mockImplementationOnce(
        () =>
          new Promise<void>((resolve, reject) => {
            control.resolve = resolve;
            control.reject = reject;
          }),
      );
      return control;
    };
    // Stopped while it started.
    let start = deferStart();
    let starting = r.voice.start({ mode: "hands-free", hint: [] });
    let activity = r.voice.phone.liveActivity.start();
    await r.voice.stop();
    expect(await activity).toBe(false);
    start.resolve();
    await starting;
    // Cancelled.
    start = deferStart();
    starting = r.voice.start({ mode: "hands-free", hint: [] });
    activity = r.voice.phone.liveActivity.start();
    await r.voice.cancel();
    expect(await activity).toBe(false);
    start.resolve();
    await starting;
    // The start failed.
    start = deferStart();
    starting = r.voice.start({ mode: "hands-free", hint: [] });
    activity = r.voice.phone.liveActivity.start();
    start.reject(new Error("No microphone"));
    await expect(starting).rejects.toThrow("No microphone");
    expect(await activity).toBe(false);
    // Voice ended natively (a call) while it started.
    start = deferStart();
    starting = r.voice.start({ mode: "hands-free", hint: [] });
    activity = r.voice.phone.liveActivity.start();
    r.native({ type: "error", message: "A call", interrupted: true });
    expect(await activity).toBe(false);
    start.resolve();
    await starting;
    // twr left the screen before it listened: iOS starts none off screen.
    start = deferStart();
    starting = r.voice.start({ mode: "hands-free", hint: [] });
    activity = r.voice.phone.liveActivity.start();
    r.native({ type: "background", background: true, kept: true });
    start.resolve();
    await starting;
    expect(await activity).toBe(false);
    expect(r.plugin.liveActivityStart).not.toHaveBeenCalled();
    r.voice.dispose();
  });

  it("rejects twr's own words cut off when voice ends, and counts them as a session", async () => {
    const r = rig();
    await flush();
    const active = () =>
      (r.plugin.setSession.mock.calls.at(-1) as any)?.[0]?.active === true;
    // A briefing is a session: the background and the headset's Quiet hold for it.
    const briefing = r.voice.say!("Two threads wait.");
    await flush();
    expect(active()).toBe(true);
    expect(r.voice.phone.remoteState()).toMatchObject({
      speaking: true,
      reading: true,
    });
    const id = (r.plugin.speak.mock.calls.at(-1) as any)[0].id;
    r.native({ type: "spoken", id });
    await expect(briefing).resolves.toBe("completed");
    expect(active()).toBe(false);
    expect(r.voice.phone.remoteState()).toMatchObject({
      speaking: false,
      recentlySpoke: true,
    });
    // A call ends voice under a read-back: it never counts as said.
    const readBack = r.voice.say!("Approve the push?");
    await flush();
    r.native({
      type: "error",
      message: "Voice mode stopped for a call",
      interrupted: true,
    });
    const error = await readBack.catch((e) => e);
    expect(isVoiceEnded(error)).toBe(true);
    expect(active()).toBe(false);
    // Stop ends them too.
    const stopped = r.voice.say!("Approve?");
    await flush();
    r.native({ type: "remote", command: "stop", source: "media" });
    expect(isVoiceEnded(await stopped.catch((e) => e))).toBe(true);
    // Stopping them on purpose resolves.
    const quieted = r.voice.say!("Approve?");
    await flush();
    await r.voice.stopSaying!();
    await expect(quieted).resolves.toBe("stopped");
    // Letting go of the hub ends them.
    const last = r.voice.say!("Approve?");
    await flush();
    r.voice.dispose();
    expect(isVoiceEnded(await last.catch((e) => e))).toBe(true);
    expect(isVoiceEnded(new Error("other"))).toBe(false);
  });

  it("settles twr's own words as stopped when the platform's voice is stopped without an event", async () => {
    const r = rig();
    await flush();
    // The speaker paused (or skipped, silenced, stopped).
    const paused = r.voice.say!("Approve the push?");
    await flush();
    await r.voice.speaker!("pause");
    await expect(paused).resolves.toBe("stopped");
    // The speaker stopped at the gateway.
    const ended = r.voice.say!("Approve the push?");
    await flush();
    r.gateway({
      type: "voice-device-speaker",
      speaker: { running: false, playing: false, paused: false, queued: 0 },
    });
    await expect(ended).resolves.toBe("stopped");
    // Said to its end, it completes.
    const said = r.voice.say!("Approve the push?");
    await flush();
    r.native({
      type: "spoken",
      id: (r.plugin.speak.mock.calls.at(-1) as any)[0].id,
    });
    await expect(said).resolves.toBe("completed");
    r.voice.dispose();
  });

  it("keeps the gateway's utterances waiting while the phone says its own words", async () => {
    const r = rig();
    await flush();
    const own = r.voice.say!("Approve the push?");
    await flush();
    const ownId = (r.plugin.speak.mock.calls.at(-1) as any)[0].id;
    // A reply (and a natural voice's audio) comes while the read-back is said: it waits, and
    // the read-back goes on to its end.
    r.gateway({ type: "voice-speak", id: 7, text: "Done." });
    r.gateway({ type: "voice-audio", id: 8, seq: 0, pcm: "", rate: 24_000 });
    r.gateway({ type: "voice-audio", id: 8, seq: 1, pcm: "", rate: 24_000 });
    await flush();
    expect(r.plugin.speak).toHaveBeenCalledTimes(1);
    expect(r.plugin.playAudio).not.toHaveBeenCalled();
    // One the gateway stops meanwhile goes.
    r.gateway({ type: "voice-speak", id: 9, text: "Never said." });
    r.gateway({ type: "voice-speak-stop", id: 9 });
    r.native({ type: "spoken", id: ownId });
    await expect(own).resolves.toBe("completed");
    await flush();
    // Said: what waited plays, in order.
    expect(r.plugin.speak.mock.calls.slice(1).map((c: any) => c[0].id)).toEqual(
      [7],
    );
    expect(r.plugin.playAudio.mock.calls.map((c: any) => c[0].seq)).toEqual([
      0, 1,
    ]);
    r.voice.dispose();
  });

  it("holds the gateway's utterances for a spoken approval until let go", async () => {
    vi.useFakeTimers();
    try {
      const r = rig();
      await vi.advanceTimersByTimeAsync(0);
      r.voice.holdSpeech!(true);
      r.gateway({ type: "voice-speak", id: 7, text: "Done." });
      await vi.advanceTimersByTimeAsync(0);
      expect(r.plugin.speak).not.toHaveBeenCalled();
      // The read-back is said, and the window opens: still held.
      const own = r.voice.say!("Approve the push?");
      await vi.advanceTimersByTimeAsync(0);
      const ownId = (r.plugin.speak.mock.calls.at(-1) as any)[0].id;
      r.native({ type: "spoken", id: ownId });
      await expect(own).resolves.toBe("completed");
      expect(r.plugin.speak).toHaveBeenCalledTimes(1);
      // Let go: it plays.
      r.voice.holdSpeech!(false);
      await vi.advanceTimersByTimeAsync(0);
      expect((r.plugin.speak.mock.calls.at(-1) as any)[0].id).toBe(7);
      // A hold nothing lets go ends by itself.
      r.voice.holdSpeech!(true);
      r.gateway({ type: "voice-speak", id: 10, text: "Later." });
      await vi.advanceTimersByTimeAsync(HOLD_MAX_MS - 1);
      expect(r.plugin.speak).toHaveBeenCalledTimes(2);
      await vi.advanceTimersByTimeAsync(1);
      expect((r.plugin.speak.mock.calls.at(-1) as any)[0].id).toBe(10);
      // Pausing the speaker drops what waits (the gateway sends it again on resume).
      r.voice.holdSpeech!(true);
      r.gateway({ type: "voice-speak", id: 12, text: "Resent later." });
      await r.voice.speaker!("pause");
      r.voice.holdSpeech!(false);
      await vi.advanceTimersByTimeAsync(0);
      expect(r.plugin.speak).toHaveBeenCalledTimes(3);
      // The speaker stopping at the gateway drops what waits.
      r.voice.holdSpeech!(true);
      r.gateway({ type: "voice-speak", id: 11, text: "Dropped." });
      r.gateway({
        type: "voice-device-speaker",
        speaker: { running: false, playing: false, paused: false, queued: 0 },
      });
      r.voice.holdSpeech!(false);
      await vi.advanceTimersByTimeAsync(0);
      expect(r.plugin.speak).toHaveBeenCalledTimes(3);
      r.voice.dispose();
    } finally {
      vi.useRealTimers();
    }
  });

  it("passes on a recognition error's background and interrupted flags", async () => {
    const r = rig();
    await flush();
    r.native({ type: "error", message: "A call", interrupted: true });
    r.native({ type: "error", message: "Left", background: true });
    r.native({ type: "error", message: "No speech" });
    expect(r.events.filter((e) => e.type === "error")).toEqual([
      { type: "error", message: "A call", interrupted: true },
      { type: "error", message: "Left", background: true },
      { type: "error", message: "No speech" },
    ]);
    r.voice.dispose();
  });

  it("stops this phone's speaker when the notification's Stop ends voice", async () => {
    const r = rig();
    await flush();
    r.native({ type: "remote", command: "stop", source: "media" });
    r.native({ type: "remote", command: "stop", source: "notification" });
    expect(r.request).not.toHaveBeenCalled();
    r.gateway({
      type: "voice-device-speaker",
      speaker: { running: true, playing: true, paused: false, queued: 0 },
    });
    r.native({ type: "remote", command: "stop", source: "notification" });
    expect(r.request).toHaveBeenCalledWith(
      "voice-speaker",
      { op: "stop" },
      expect.any(Number),
    );
    r.voice.dispose();
  });

  it("drives haptics and the Live Activity with counts and a state", async () => {
    const r = rig();
    await flush();
    r.voice.phone.show({ waiting: 3 });
    await r.voice.start({ mode: "hands-free", hint: [] });
    expect(await r.voice.phone.liveActivity.start({ state: "listening" })).toBe(
      true,
    );
    expect(r.plugin.liveActivityStart).toHaveBeenCalledWith({
      state: "listening",
      waiting: 3,
    });
    r.voice.phone.liveActivity.update({ state: "speaking", waiting: 1 });
    expect(r.plugin.liveActivityUpdate).toHaveBeenCalledWith({
      state: "speaking",
      waiting: 1,
    });
    r.voice.phone.liveActivity.end();
    expect(r.plugin.liveActivityEnd).toHaveBeenCalled();
    r.voice.phone.haptic("confirm");
    expect(r.plugin.haptic).toHaveBeenCalledWith({ kind: "confirm" });
    r.plugin.liveActivityStart.mockRejectedValueOnce(new Error("not here"));
    expect(await r.voice.phone.liveActivity.start()).toBe(false);
    r.voice.dispose();
    // Letting go of the hub ends the session and the Live Activity.
    expect(r.plugin.liveActivityEnd).toHaveBeenCalledTimes(2);
  });

  it("shows the Live Activity only for hands-free, and ends it with hands-free", async () => {
    const r = rig();
    await flush();
    // Reading aloud alone has none.
    expect(await r.voice.phone.liveActivity.start()).toBe(false);
    expect(r.plugin.liveActivityStart).not.toHaveBeenCalled();
    await r.voice.start({ mode: "push", hint: [] });
    expect(await r.voice.phone.liveActivity.start()).toBe(false);
    await r.voice.start({ mode: "hands-free", hint: [] });
    expect(await r.voice.phone.liveActivity.start()).toBe(true);
    // A recognition error ends hands-free, and the Live Activity with it.
    r.native({ type: "error", message: "Speech recognition stopped" });
    expect(r.plugin.liveActivityEnd).toHaveBeenCalledTimes(1);
    r.voice.phone.liveActivity.update({ state: "speaking" });
    expect(r.plugin.liveActivityUpdate).not.toHaveBeenCalled();
    // Hands-free that ends while the Live Activity starts takes it down at once.
    await r.voice.start({ mode: "hands-free", hint: [] });
    let started!: (value: { started: boolean }) => void;
    r.plugin.liveActivityStart.mockImplementationOnce(
      () => new Promise((resolve) => (started = resolve)),
    );
    const starting = r.voice.phone.liveActivity.start();
    await r.voice.stop();
    started({ started: true });
    expect(await starting).toBe(false);
    expect(r.plugin.liveActivityEnd).toHaveBeenCalledTimes(2);
    r.voice.dispose();
  });

  it("ends hands-free and reading at once when the plugin ends voice, and stops the speaker once", async () => {
    const r = rig({ background: true });
    await flush();
    await r.voice.start({ mode: "hands-free", hint: [] });
    r.gateway({
      type: "voice-device-speaker",
      speaker: { running: true, playing: true, paused: false, queued: 2 },
    });
    expect(r.plugin.setSession).toHaveBeenLastCalledWith(
      expect.objectContaining({ active: true }),
    );
    // The gateway is slow to answer the stop.
    let answer!: (value: unknown) => void;
    r.request.mockImplementationOnce(
      () => new Promise((resolve) => (answer = resolve)),
    );
    r.native({ type: "remote", command: "stop", source: "notification" });
    // Before the gateway answers, the plugin hears the session is off.
    expect(r.plugin.setSession).toHaveBeenLastCalledWith(
      expect.objectContaining({ active: false }),
    );
    expect(r.voice.phone.keepsInBackground()).toBe(false);
    r.native({
      type: "error",
      message: "Voice stopped from its notification",
      background: true,
    });
    const stops = () =>
      r.request.mock.calls.filter((call) => call[1]?.op === "stop").length;
    expect(stops()).toBe(1);
    answer({ running: false, playing: false, paused: false, queued: 0 });
    await flush();
    const calls = r.plugin.setSession.mock.calls as unknown as [
      { active: boolean },
    ][];
    const after = calls.findIndex((call) => call[0].active === false);
    expect(calls.slice(after).every((call) => !call[0].active)).toBe(true);
    // The error keeps its flag: the session ends for good.
    expect(r.events).toContainEqual({
      type: "error",
      message: "Voice stopped from its notification",
      background: true,
    });
    r.voice.dispose();
  });

  it("ends voice and the speaker when a call interrupts it", async () => {
    const r = rig();
    await flush();
    await r.voice.start({ mode: "hands-free", hint: [] });
    r.gateway({
      type: "voice-device-speaker",
      speaker: { running: true, playing: false, paused: false, queued: 0 },
    });
    r.native({
      type: "error",
      message: "Voice mode stopped for a call or another app's audio",
      interrupted: true,
    });
    expect(r.request).toHaveBeenCalledWith(
      "voice-speaker",
      { op: "stop" },
      15000,
    );
    expect(r.plugin.setSession).toHaveBeenLastCalledWith(
      expect.objectContaining({ active: false }),
    );
    r.voice.dispose();
  });

  it("counts reading aloud as on while a reply is read, not while it is merely turned on", async () => {
    vi.useFakeTimers();
    try {
      const r = rig();
      await vi.advanceTimersByTimeAsync(0);
      const active = () =>
        (r.plugin.setSession.mock.calls.at(-1) as any)?.[0]?.active === true;
      r.gateway({
        type: "voice-device-speaker",
        speaker: { running: true, playing: false, paused: false, queued: 0 },
      });
      expect(active()).toBe(false);
      r.gateway({ type: "voice-speak", id: 5, text: "Hello." });
      expect(active()).toBe(true);
      expect(r.voice.phone.remoteState()).toMatchObject({
        speaking: true,
        reading: true,
      });
      r.native({ type: "spoken", id: 5 });
      // Between sentences it stays on, for a while.
      expect(active()).toBe(true);
      expect(r.voice.phone.remoteState()).toMatchObject({
        speaking: false,
        reading: false,
        recentlySpoke: true,
      });
      await vi.advanceTimersByTimeAsync(QUIET_GRACE_MS);
      expect(r.voice.phone.remoteState().recentlySpoke).toBe(false);
      // Queued sentences are reading too.
      r.gateway({
        type: "voice-device-speaker",
        speaker: { running: true, playing: false, paused: false, queued: 1 },
      });
      await vi.advanceTimersByTimeAsync(READING_GRACE_MS);
      expect(active()).toBe(true);
      r.gateway({
        type: "voice-device-speaker",
        speaker: { running: true, playing: false, paused: false, queued: 0 },
      });
      await vi.advanceTimersByTimeAsync(READING_GRACE_MS - 1);
      expect(active()).toBe(true);
      await vi.advanceTimersByTimeAsync(1);
      expect(active()).toBe(false);
      // A natural voice's audio counts from its first piece; a refused piece ends it.
      r.plugin.playAudio.mockRejectedValueOnce(new Error("no"));
      r.gateway({
        type: "voice-audio",
        id: 6,
        seq: 0,
        pcm: "",
        rate: 24000,
        last: false,
      });
      expect(active()).toBe(true);
      await vi.advanceTimersByTimeAsync(0);
      expect(r.voice.phone.remoteState().speaking).toBe(false);
      // The speaker stopping ends it at once.
      r.gateway({
        type: "voice-device-speaker",
        speaker: { running: false, playing: false, paused: false, queued: 0 },
      });
      expect(active()).toBe(false);
      // A paused reader holds nothing.
      r.gateway({
        type: "voice-device-speaker",
        speaker: { running: true, playing: false, paused: true, queued: 3 },
      });
      expect(active()).toBe(false);
      r.voice.dispose();
    } finally {
      vi.useRealTimers();
    }
  });

  it("drops a start that resolves after stop or cancel", async () => {
    const r = rig({ background: true });
    await flush();
    let resolveStart!: () => void;
    r.plugin.start.mockImplementationOnce(
      () => new Promise<void>((resolve) => (resolveStart = resolve)),
    );
    const starting = r.voice.start({ mode: "hands-free", hint: [] });
    await r.voice.cancel();
    resolveStart();
    await starting;
    expect(r.voice.phone.keepsInBackground()).toBe(false);
    expect(r.plugin.setSession).not.toHaveBeenCalledWith(
      expect.objectContaining({ active: true }),
    );
    // A start refused because it was stopped meanwhile is no error of the page's.
    let rejectStart!: (error: Error) => void;
    r.plugin.start.mockImplementationOnce(
      () => new Promise<void>((_, reject) => (rejectStart = reject)),
    );
    const refused = r.voice.start({ mode: "hands-free", hint: [] });
    await r.voice.stop();
    rejectStart(new Error("Voice mode was stopped"));
    await expect(refused).resolves.toBeUndefined();
    // Otherwise a refusal is the page's to show.
    r.plugin.start.mockRejectedValueOnce(new Error("No microphone"));
    await expect(
      r.voice.start({ mode: "hands-free", hint: [] }),
    ).rejects.toThrow("No microphone");
    r.voice.dispose();
  });

  it("follows the plugin's own word on the background", async () => {
    const r = rig({ background: true });
    await flush();
    await r.voice.start({ mode: "hands-free", hint: [] });
    expect(r.voice.phone.keepsInBackground()).toBe(true);
    // The plugin did not keep it (Android refused its service): that is the answer.
    r.native({ type: "background", background: true, kept: false });
    expect(r.voice.phone.keepsInBackground()).toBe(false);
    expect(r.voice.phone.remoteState().background).toBe(true);
    // Back on screen, the guess again; the plugin hears the session again.
    const calls = r.plugin.setSession.mock.calls.length;
    r.native({ type: "background", background: false, kept: false });
    expect(r.plugin.setSession.mock.calls.length).toBe(calls + 1);
    expect(r.voice.phone.keepsInBackground()).toBe(true);
    r.native({ type: "background", background: true, kept: true });
    expect(r.voice.phone.keepsInBackground()).toBe(true);
    r.voice.dispose();
  });

  it("ends the session and the speaker when voice ends in the background", async () => {
    const r = rig({ background: true });
    await flush();
    await r.voice.start({ mode: "hands-free", hint: [] });
    r.gateway({
      type: "voice-device-speaker",
      speaker: { running: true, playing: false, paused: false, queued: 0 },
    });
    const seen: unknown[] = [];
    r.voice.phone.onBackground((state) => seen.push(state));
    r.native({ type: "background", background: true, kept: true });
    // The plugin said nothing of hands-free ending: the composer hears it.
    r.native({ type: "background", background: true, kept: false });
    expect(seen).toEqual([
      { background: true, kept: true },
      { background: true, kept: false },
    ]);
    expect(r.events.filter((event) => event.type === "error")).toEqual([
      { type: "error", message: "Voice stopped in the background" },
    ]);
    expect(r.request).toHaveBeenCalledWith(
      "voice-speaker",
      { op: "stop" },
      15000,
    );
    expect(r.plugin.setSession).toHaveBeenLastCalledWith(
      expect.objectContaining({ active: false }),
    );
    // With the plugin's own error first, the composer hears one.
    await r.voice.start({ mode: "hands-free", hint: [] });
    r.native({ type: "background", background: false, kept: false });
    r.native({ type: "background", background: true, kept: true });
    r.native({
      type: "error",
      message: "Voice stopped: Android ended its background service",
      background: true,
    });
    r.native({ type: "background", background: true, kept: false });
    expect(r.events.filter((event) => event.type === "error")).toHaveLength(2);
    r.voice.dispose();
  });

  it("maps media controls to what voice does", () => {
    const idle = { speaking: false, handsFree: false };
    const speaking = { speaking: true, handsFree: true };
    const listening = { speaking: false, handsFree: true };
    const reading = { speaking: false, handsFree: false, reading: true };
    expect(remoteAction("togglePlayPause", idle)).toBe("startHandsFree");
    expect(remoteAction("togglePlayPause", speaking)).toBe("quiet");
    expect(remoteAction("togglePlayPause", listening)).toBe("endHandsFree");
    // Between a reply's sentences the press is Quiet, never the microphone.
    expect(remoteAction("togglePlayPause", reading)).toBe("quiet");
    expect(remoteAction("pause", reading)).toBe("quiet");
    // A late Quiet just after twr fell silent does nothing.
    expect(
      remoteAction("togglePlayPause", { ...idle, recentlySpoke: true }),
    ).toBeUndefined();
    // Nothing starts listening in the background; ending and quieting still work there.
    expect(
      remoteAction("togglePlayPause", { ...idle, background: true }),
    ).toBeUndefined();
    expect(
      remoteAction("togglePlayPause", { ...listening, background: true }),
    ).toBe("endHandsFree");
    expect(
      remoteAction("talkStart", { ...idle, background: true }),
    ).toBeUndefined();
    // A hold just after twr fell silent is a late Quiet, never push to talk.
    expect(
      remoteAction("talkStart", { ...idle, recentlySpoke: true }),
    ).toBeUndefined();
    expect(remoteAction("talkStart", { ...reading, background: true })).toBe(
      "quiet",
    );
    // A bare play (AirPods send one as they connect) never opens the microphone.
    expect(remoteAction("play", idle)).toBeUndefined();
    expect(remoteAction("play", listening)).toBeUndefined();
    expect(remoteAction("pause", speaking)).toBe("quiet");
    expect(remoteAction("pause", listening)).toBe("endHandsFree");
    expect(remoteAction("pause", idle)).toBeUndefined();
    expect(remoteAction("stop", idle)).toBe("stop");
    expect(remoteAction("talkStart", idle)).toBe("talkStart");
    expect(
      remoteAction("talkStart", { speaking: true, handsFree: false }),
    ).toBe("quiet");
    expect(remoteAction("talkStart", listening)).toBeUndefined();
    expect(remoteAction("talkEnd", { ...idle, talking: true })).toBe("talkEnd");
    expect(remoteAction("talkEnd", idle)).toBeUndefined();
  });
});

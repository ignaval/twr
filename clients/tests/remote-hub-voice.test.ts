import { afterEach, describe, expect, it, vi } from "vitest";
import { remoteHubApi } from "../desktop/remote-hub-api";
import {
  OLD_GATEWAY,
  createRemoteSpeaker,
  voiceSayPlayer,
} from "../desktop/remote-speaker";
import { readMessageAloud } from "../shared/Conversation";
import type { DesktopAPI, DesktopEvent, Json } from "../shared/types";
import { FakeEvent, installFakeDOM, type FakeElement } from "./fake-dom";

/* The desktop app showing a remote hub (desktop/renderer.tsx): the page's host is the remote
 * hub's API with this computer's voice kept (desktop/remote-hub-api.ts), and replies are read
 * aloud here by a speaker the hub's gateway runs for the app (desktop/remote-speaker.ts).
 * Before, the remote API replaced the local one whole (no voice dock), and then the dock had
 * no speaker: a message's play button asked the hub to read it to every speaker, so it played
 * on the hub machine's own. */

type Listener = (event: DesktopEvent) => void;
const flush = async (n = 10) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};

/** A host whose every call is recorded under its name; `extra` overrides. */
function fakeHost(name: string, log: string[], extra: Record<string, unknown>) {
  const listeners = new Set<Listener>();
  const record =
    (method: string, result: unknown = undefined) =>
    async (...args: unknown[]) => {
      log.push(
        `${name}.${method}${args.length ? ` ${JSON.stringify(args)}` : ""}`,
      );
      return result;
    };
  const host = {
    rpc: record("rpc", {}),
    connect: record("connect", {}),
    configSet: record("configSet"),
    onEvent: (callback: Listener) => {
      listeners.add(callback);
      return () => listeners.delete(callback);
    },
    ...extra,
  } as unknown as DesktopAPI;
  return {
    host,
    emit: (event: DesktopEvent) => listeners.forEach((l) => l(event)),
    listeners,
  };
}

/** This computer's voice for its own words: each `voiceSay` waits until `end`ed or stopped. */
function localVoice(log: string[]) {
  let current:
    { text: string; resolve(end: "completed" | "stopped"): void } | undefined;
  return {
    voiceSay: vi.fn(
      (text: string) =>
        new Promise<"completed" | "stopped">((resolve) => {
          current?.resolve("stopped");
          log.push(`local.voiceSay ${text}`);
          current = { text, resolve };
        }),
    ),
    voiceSayStop: vi.fn(async () => {
      log.push("local.voiceSayStop");
      const was = current;
      current = undefined;
      was?.resolve("stopped");
    }),
    /** What is said now, said to its end. */
    end() {
      const was = current;
      current = undefined;
      was?.resolve("completed");
      return was?.text;
    },
    get saying() {
      return current?.text;
    },
  };
}

/** This computer's host as the desktop preload gives it: voice included. */
function localHost(log: string[], transcript = "run the tests") {
  const speaker = {
    running: true,
    active: true,
    device: "computer",
    name: "desktop",
    playing: false,
    paused: false,
    queued: 0,
  };
  const voice = localVoice(log);
  const readAloudVoices = { list: async () => ({}) };
  const fake = fakeHost("local", log, {
    voiceStatus: async () => ({
      available: true,
      local: true,
      pauseMs: 500,
      listenWhileSpeaking: false,
    }),
    voiceSetup: async () => ({ available: true, local: true }),
    voiceArm: async (on: boolean) => void log.push(`local.voiceArm ${on}`),
    voiceTranscribe: async () => {
      log.push("local.voiceTranscribe");
      return { text: transcript };
    },
    voiceSpeaker: async (op: string) => {
      log.push(`local.voiceSpeaker ${op}`);
      return speaker;
    },
    voiceSay: voice.voiceSay,
    voiceSayStop: voice.voiceSayStop,
    screenReader: async () => false,
    readAloudVoices,
  });
  return { ...fake, voice };
}

/**
 * A remote hub: its API (shared/remote.ts `RemoteHost.api()`), its gateway's own calls with
 * a speaker it runs for this device (`voice-speaker`, as crates/twr-app/src/remote/voice.rs),
 * and the hub's speakers: the hub machine's own (the Mac mini's desktop app) and, once
 * started, this device's. `speech.request` and `speech.control` reach them as the hub's
 * `speech_targets` does: every speaker unless one is named by name, device or attachment.
 */
function remoteHub(
  log: string[],
  options: { old?: boolean; attachment?: boolean } = {},
) {
  const delivered: { speaker: string; method: string; params: Json }[] = [];
  let state: Json = {
    running: false,
    playing: false,
    paused: false,
    queued: 0,
    live: false,
    name: "xps-13-omarchy desktop",
  };
  const fake = fakeHost("remote", log, {
    rpc: async (method: string, params: Json = {}) => {
      log.push(`remote.rpc ${method} ${JSON.stringify(params)}`);
      if (method === "speech.status")
        return { speakers: speakers().map((s) => ({ ...s })) } as Json;
      if (method === "speech.request" || method === "speech.control") {
        const targets = speakers().filter(
          (s) =>
            (params.speaker == null ||
              params.speaker === s.name ||
              params.speaker === s.device) &&
            (params.attachment == null || params.attachment === s.attachment),
        );
        for (const s of targets) {
          delivered.push({ speaker: s.device, method, params });
          if (method === "speech.control" && params.op === "live") {
            if (s.device === state.device)
              state = { ...state, live: params.value };
            else machine.live = params.value;
          }
        }
        return { speakers: targets.length, count: 1 } as Json;
      }
      return {} as Json;
    },
  });
  const machine = {
    device: "mac-mini",
    name: "mac-mini desktop",
    attachment: "m1",
    live: true,
  };
  const speakers = () => [
    machine,
    ...(state.running && state.device
      ? [
          {
            device: state.device as string,
            name: state.name as string,
            attachment: state.attachment as string | undefined,
            live: state.live as boolean,
          },
        ]
      : []),
  ];
  const report = () =>
    fake.emit({ type: "voice-device-speaker", speaker: state } as DesktopEvent);
  const request = vi.fn(async (method: string, params: Json = {}) => {
    log.push(`gateway ${method} ${JSON.stringify(params)}`);
    if (method !== "voice-speaker") return {};
    switch (params.op) {
      case "status":
        if (options.old) throw new Error("Unknown speaker operation");
        return state;
      case "start":
        if (state.running) return state;
        state = { ...state, running: true, workspace: "default" };
        if (!params.keep_live) state.live = true;
        // The hub attaches it a moment later: its device, and its attachment.
        setTimeout(() => {
          state = {
            ...state,
            device: "dev-omarchy",
            ...(options.attachment === false ? {} : { attachment: "a1" }),
          };
          report();
        }, 5);
        return state;
      case "stop":
        state = { ...state, running: false, playing: false };
        delete state.attachment;
        report();
        return state;
      case "said":
      case "failed":
        return { acked: true };
      default:
        return state;
    }
  });
  return {
    ...fake,
    gateway: { request, onEvent: fake.host.onEvent },
    request,
    delivered,
    machine,
    get state() {
      return state;
    },
    /** The gateway's speaker for this device reports `more`. */
    speaker(more: Json) {
      state = { ...state, ...more };
      report();
    },
    /** The gateway sends this device an utterance to say. */
    say(id: number, text: string) {
      fake.emit({ type: "voice-speak", id, text } as unknown as DesktopEvent);
    },
  };
}

const gatewayCalls = (log: string[]) =>
  log.filter((l) => l.startsWith("gateway voice-speaker"));

describe("a remote hub's host", () => {
  it("keeps this computer's voice and sends everything else to the remote hub", async () => {
    const log: string[] = [];
    const local = localHost(log);
    const hub = remoteHub(log);
    const api = remoteHubApi(hub.host, local.host, hub.gateway);
    // Recording and recognition: this computer's.
    expect(api.voiceStatus).toBe(local.host.voiceStatus);
    expect(api.voiceSetup).toBe(local.host.voiceSetup);
    expect(api.voiceArm).toBe(local.host.voiceArm);
    expect(api.voiceTranscribe).toBe(local.host.voiceTranscribe);
    expect(api.readAloudVoices).toBe(local.host.readAloudVoices);
    expect(api.screenReader).toBe(local.host.screenReader);
    // Reading aloud: a speaker of the hub's gateway, not this computer's `twr speak` (which
    // registers with this computer's hubs only).
    expect(typeof api.voiceSpeaker).toBe("function");
    expect(api.voiceSpeaker).not.toBe(local.host.voiceSpeaker);
    expect(api.connect).toBe(hub.host.connect);
    // The hub-facing calls are the remote hub's.
    await api.rpc("voice.session", {});
    await api.rpc("briefing", {});
    expect(log).toEqual([
      "remote.rpc voice.session {}",
      "remote.rpc briefing {}",
    ]);
    // Without the hub connection's own calls, nothing reads aloud here.
    expect(remoteHubApi(hub.host, local.host).voiceSpeaker).toBeUndefined();
  });

  it("writes Listen while speaking to this computer's config, the rest to the hub's", async () => {
    const log: string[] = [];
    const api = remoteHubApi(
      remoteHub(log).host,
      localHost(log).host,
      remoteHub(log).gateway,
    );
    await api.configSet(["voice"], "listen_while_speaking", true);
    await api.configSet(["voice"], "model", "small");
    await api.configSet(["speech"], "read", "live");
    expect(log).toEqual([
      'local.configSet [["voice"],"listen_while_speaking",true]',
      'remote.configSet [["voice"],"model","small"]',
      'remote.configSet [["speech"],"read","live"]',
    ]);
  });

  it("passes on the remote hub's events, this computer's app-wide ones, and its speaker's", async () => {
    const log: string[] = [];
    const local = localHost(log);
    const hub = remoteHub(log);
    const api = remoteHubApi(hub.host, local.host, hub.gateway);
    const seen: string[] = [];
    const off = api.onEvent((event) => seen.push(event.type));
    hub.emit({ type: "state" });
    // The gateway's own voice events are the speaker's to take, not the page's.
    for (const type of [
      "voice-speak",
      "voice-audio",
      "voice-speak-stop",
      "voice-preview-error",
      "voice-install",
    ])
      hub.emit({ type });
    for (const type of [
      "menu-hands-free",
      "menu-catch-up",
      "screen-reader",
      "voice-install",
      "voice-preview",
      // This computer's speaker reads this computer's hubs; its local workspace's own events.
      "voice-speaker",
      "state",
      "connection",
    ])
      local.emit({ type });
    // The app's speaker of the hub reports as `voice-speaker`.
    hub.speaker({ running: true, name: "xps-13-omarchy desktop" });
    expect(seen).toEqual([
      "state",
      "menu-hands-free",
      "menu-catch-up",
      "screen-reader",
      "voice-install",
      "voice-preview",
      "voice-speaker",
    ]);
    off();
    expect(local.listeners.size).toBe(0);
    // The speaker's own subscription to the gateway stays until the app leaves the hub.
    expect(hub.listeners.size).toBe(2);
    await api.dispose();
    expect(hub.listeners.size).toBe(0);
  });
});

describe("reading aloud on a remote hub", () => {
  it("plays a message's play button here, never on the hub machine's speaker", async () => {
    const log: string[] = [];
    const local = localHost(log);
    const hub = remoteHub(log);
    // As it was: the request named no speaker, so the hub's own (the Mac mini's) read it.
    await readMessageAloud(hub.host, "T", 5);
    expect(hub.delivered.map((d) => d.speaker)).toEqual(["mac-mini"]);
    hub.delivered.length = 0;

    const api = remoteHubApi(hub.host, local.host, hub.gateway);
    await readMessageAloud(api, "T", 5);
    // This app's speaker was started on the hub's gateway, with live reading left as it was,
    // and the request named its attachment: only it reads.
    expect(gatewayCalls(log).slice(0, 2)).toEqual([
      'gateway voice-speaker {"op":"status"}',
      'gateway voice-speaker {"keep_live":true,"kind":"desktop","op":"start"}',
    ]);
    expect(hub.delivered).toEqual([
      {
        speaker: "dev-omarchy",
        method: "speech.request",
        params: { thread: "T", seq: 5, attachment: "a1" },
      },
    ]);
    expect(hub.state.live).toBe(false);
    expect(hub.machine.live).toBe(true);
    // The gateway sends its sentences: said with this computer's read-aloud voice, and acked.
    hub.say(1, "The tests pass.");
    await flush();
    expect(local.voice.saying).toBe("The tests pass.");
    local.voice.end();
    await flush();
    expect(gatewayCalls(log).at(-1)).toBe(
      'gateway voice-speaker {"op":"said","id":1}',
    );
    // Asked again: the running speaker, no new start.
    await readMessageAloud(api, "T", 6);
    expect(gatewayCalls(log).filter((l) => l.includes('"start"'))).toHaveLength(
      1,
    );
    expect(hub.delivered.map((d) => d.speaker)).toEqual([
      "dev-omarchy",
      "dev-omarchy",
    ]);
    await api.dispose();
  });

  it("names the speaker by its device where the hub gives no attachment", async () => {
    const log: string[] = [];
    const hub = remoteHub(log, { attachment: false });
    const api = remoteHubApi(hub.host, localHost(log).host, hub.gateway);
    await api.rpc("speech.control", { op: "stop" });
    expect(hub.delivered).toEqual([
      {
        speaker: "dev-omarchy",
        method: "speech.control",
        params: { op: "stop", speaker: "dev-omarchy" },
      },
    ]);
    await api.dispose();
  });

  it("leaves a request that names a speaker as it is", async () => {
    const log: string[] = [];
    const hub = remoteHub(log);
    const api = remoteHubApi(hub.host, localHost(log).host, hub.gateway);
    // `/read 2 on mac-mini`, Settings › Speakers: the hub machine's speaker, on purpose.
    await api.rpc("speech.request", { last: 2, speaker: "mac-mini" });
    await api.rpc("speech.status");
    expect(hub.delivered.map((d) => d.speaker)).toEqual(["mac-mini"]);
    expect(gatewayCalls(log)).toEqual([]);
  });

  it("reads nothing anywhere through an older gateway, and says why", async () => {
    const log: string[] = [];
    const hub = remoteHub(log, { old: true });
    const api = remoteHubApi(hub.host, localHost(log).host, hub.gateway);
    await expect(readMessageAloud(api, "T", 5)).rejects.toThrow(OLD_GATEWAY);
    await expect(api.voiceSpeaker!("start")).rejects.toThrow(OLD_GATEWAY);
    // Neither the hub machine's speaker nor a speaker that would turn live reading on.
    expect(hub.delivered).toEqual([]);
    expect(gatewayCalls(log)).toEqual([
      'gateway voice-speaker {"op":"status"}',
    ]);
  });

  it("says this computer's own words first and holds the hub's sentences meanwhile", async () => {
    const log: string[] = [];
    const local = localHost(log);
    const hub = remoteHub(log);
    const api = remoteHubApi(hub.host, local.host, hub.gateway);
    await api.voiceSpeaker!("start");
    // A read-back is said; a reply's sentence comes meanwhile and waits.
    const readBack = api.voiceSay!("Approve the push?");
    await flush();
    hub.say(3, "Done.");
    await flush();
    expect(local.voice.saying).toBe("Approve the push?");
    local.voice.end();
    await expect(readBack).resolves.toBe("completed");
    await flush();
    expect(local.voice.saying).toBe("Done.");
    // Quiet: what is said stops at once, and the gateway hears it before it answers.
    await api.voiceSpeaker!("silence");
    expect(local.voice.saying).toBeUndefined();
    expect(gatewayCalls(log).at(-1)).toBe(
      'gateway voice-speaker {"op":"silence"}',
    );
    // A sentence stopped here is never acked: the gateway dropped it.
    await flush();
    expect(log.some((l) => l.includes('"op":"said","id":3'))).toBe(false);
    await api.dispose();
  });

  it("stops the sentence being said when the hub connection drops, and leaves the hub cleanly", async () => {
    const log: string[] = [];
    const local = localHost(log);
    const hub = remoteHub(log);
    const api = remoteHubApi(hub.host, local.host, hub.gateway);
    const reports: (DesktopEvent["speaker"] | undefined)[] = [];
    api.onEvent((event) => {
      if (event.type === "voice-speaker") reports.push(event.speaker);
    });
    await api.voiceSpeaker!("start");
    hub.speaker({ playing: true });
    hub.say(4, "First sentence.");
    await flush();
    expect(local.voice.saying).toBe("First sentence.");
    hub.emit({ type: "connection", connected: false });
    await flush();
    expect(local.voice.saying).toBeUndefined();
    expect(reports.at(-1)?.playing).toBe(false);
    expect(log.some((l) => l.includes('"id":4'))).toBe(false);
    // Back: the speaker's state is asked again.
    const before = gatewayCalls(log).length;
    hub.emit({ type: "authenticated" });
    await flush();
    expect(gatewayCalls(log).slice(before)).toEqual([
      'gateway voice-speaker {"op":"status"}',
    ]);
    // Another hub, or this computer's: the speaker stops there.
    await api.dispose();
    expect(gatewayCalls(log).at(-1)).toBe(
      'gateway voice-speaker {"op":"stop"}',
    );
    hub.say(5, "Never said.");
    await flush();
    expect(local.voice.saying).toBeUndefined();
  });

  it("reports its speaker with its device once the hub attached it", async () => {
    const log: string[] = [];
    const hub = remoteHub(log);
    const speaker = createRemoteSpeaker(hub.gateway, localHost(log).host);
    const started = await speaker.voiceSpeaker("start");
    expect(started).toMatchObject({
      running: true,
      active: true,
      device: "dev-omarchy",
      name: "xps-13-omarchy desktop",
    });
    hub.speaker({
      playing: true,
      reading: { thread: "T", seq: 5, chunk: 1, of: 2, text: "One." },
    });
    const seen: DesktopEvent[] = [];
    speaker.onEvent((event) => seen.push(event));
    hub.speaker({ queued: 1 });
    expect(seen[0].speaker).toMatchObject({
      playing: true,
      queued: 1,
      reading: { workspace: "default", thread: "T", seq: 5, chunk: 1, of: 2 },
    });
    await speaker.dispose();
  });
});

describe("this computer's voice saying a gateway's sentences", () => {
  it("reports each said to its end or failed, and nothing it stopped", async () => {
    const log: string[] = [];
    const voice = localVoice(log);
    const ended: [number, string | undefined][] = [];
    const player = voiceSayPlayer(voice, (id, error) =>
      ended.push([id, error]),
    );
    await player.speak({ id: 1, text: "One." });
    voice.end();
    await flush();
    await player.speak({ id: 2, text: "Two." });
    await player.stopSpeaking({});
    await flush();
    await player.speak({ id: 3, text: "Three." });
    // Cut short by something else (another text): failed, so the gateway goes on.
    void voice.voiceSay("Other words");
    await flush();
    // Another utterance's stop leaves it be.
    await player.speak({ id: 4, text: "Four." });
    await player.stopSpeaking({ id: 9 });
    expect(voice.saying).toBe("Four.");
    await expect(
      player.playAudio({
        id: 5,
        seq: 0,
        pcm: "",
        sampleRate: 24000,
        last: true,
      }),
    ).rejects.toThrow();
    expect(ended).toEqual([
      [1, undefined],
      [3, "Cut short"],
    ]);
  });
});

describe("the voice dock on a remote hub and on this computer's", () => {
  let unmount: (() => Promise<void>) | undefined;
  afterEach(async () => {
    await unmount?.();
    unmount = undefined;
    delete (globalThis.navigator as any).mediaDevices;
    vi.unstubAllGlobals();
  });

  /** The dock as App mounts it, with `host` as `window.twr` and its `rpc`, a microphone that
   * hears what `utterance` feeds it, and recognition through the host's `voiceTranscribe`. */
  async function dockOn(host: DesktopAPI) {
    const document = installFakeDOM();
    (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
    const contexts: {
      node: { onaudioprocess: ((e: unknown) => void) | null };
    }[] = [];
    class FakeContext {
      sampleRate = 16000;
      destination = {};
      node = {
        onaudioprocess: null as ((event: unknown) => void) | null,
        connect() {},
        disconnect() {},
      };
      source = { connect() {}, disconnect() {} };
      close = async () => {};
      createMediaStreamSource = () => this.source;
      createScriptProcessor = () => this.node;
      constructor() {
        contexts.push(this);
      }
    }
    vi.stubGlobal("AudioContext", FakeContext);
    Object.defineProperty(globalThis.navigator, "mediaDevices", {
      configurable: true,
      value: {
        enumerateDevices: async () => [],
        getUserMedia: async () => ({ getTracks: () => [{ stop() {} }] }),
        addEventListener() {},
        removeEventListener() {},
      },
    });
    const submitted: string[] = [];
    const drafted: string[] = [];
    const { act, createElement } = await import("react");
    const { createRoot } = await import("react-dom/client");
    const { VoiceDock } = await import("../shared/VoiceDock");
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container as unknown as Element);
    const settle = () =>
      act(async () => {
        for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
      });
    await act(async () =>
      root.render(
        createElement(VoiceDock, {
          host,
          context: "default:orchestrator",
          workspace: "default",
          rpc: (method: string, params?: Json) => host.rpc(method, params),
          connected: true,
          allowed: true,
          conversationAllowed: true,
          submit: async (text: string) => {
            submitted.push(text);
            return { action: "sent" };
          },
          draft: (text: string) => drafted.push(text),
          hint: [],
          spoken: () => [],
          edit: () => {},
          onError: () => {},
          openSettings: () => {},
        } as any),
      ),
    );
    await settle();
    unmount = () => act(async () => root.unmount());
    const find = (selector: string) =>
      container.querySelector(selector) as FakeElement | null;
    const click = async (node: FakeElement) => {
      await act(async () => {
        node.dispatchEvent(
          new FakeEvent("click", {
            bubbles: true,
            cancelable: true,
            detail: 0,
          }),
        );
      });
      await settle();
    };
    const wave = (ms: number, amplitude: number) =>
      Float32Array.from({ length: ms * 16 }, (_, i) =>
        i % 20 < 10 ? amplitude : -amplitude,
      );
    /** Speech, then the silence that ends it (longer than the status's 500 ms pause). */
    const utterance = async () => {
      await act(async () => {
        const node = contexts[contexts.length - 1].node;
        for (const samples of [wave(600, 0.2), wave(600, 0.001)])
          node.onaudioprocess?.({
            inputBuffer: { getChannelData: () => samples },
          });
      });
      await settle();
    };
    return { find, click, utterance, settle, act, submitted, drafted };
  }

  it("on a remote hub, reads hands-free replies here and doesn't listen while they play", async () => {
    const log: string[] = [];
    const hub = remoteHub(log);
    const local = localHost(log, "how is api");
    const host = remoteHubApi(hub.host, local.host, hub.gateway);
    const dock = await dockOn(host);
    // The row is there, with its microphone and Hands-free.
    expect(dock.find(".voice-dock")).not.toBeNull();
    expect(dock.find("[data-voice-push]")).not.toBeNull();
    // Dictation: recorded and recognized here, drafted into the message box.
    await dock.click(dock.find("[data-voice-push]")!);
    await dock.utterance();
    await dock.click(dock.find("[data-voice-push]")!);
    expect(dock.drafted).toEqual(["how is api"]);
    expect(log).toContain("local.voiceTranscribe");
    // Hands-free: this app's speaker of the hub's gateway starts, and live reading is turned
    // on for it alone, never for the hub machine's speaker nor through this computer's.
    await dock.click(dock.find("[data-voice-hands-free]")!);
    await dock.settle();
    expect(gatewayCalls(log)).toContain(
      'gateway voice-speaker {"keep_live":true,"kind":"desktop","op":"start"}',
    );
    expect(
      hub.delivered.filter((d) => d.params.op === "live").map((d) => d.speaker),
    ).toEqual(["dev-omarchy"]);
    expect(hub.state.live).toBe(true);
    expect(log.some((l) => l.startsWith("local.voiceSpeaker"))).toBe(false);
    await dock.utterance();
    expect(dock.submitted).toEqual(["how is api"]);
    // A reply is read here: while it plays, hands-free doesn't hear (no echo of it is sent).
    await dock.act(async () => {
      hub.speaker({ playing: true, queued: 1 });
      hub.say(1, "The api is fine.");
    });
    await dock.settle();
    expect(local.voice.saying).toBe("The api is fine.");
    await dock.utterance();
    expect(dock.submitted).toEqual(["how is api"]);
    // Said: the gateway hears it, the speaker falls silent, and after the echo tail
    // hands-free hears again.
    local.voice.end();
    await dock.act(async () => hub.speaker({ playing: false, queued: 0 }));
    await dock.settle();
    expect(gatewayCalls(log)).toContain(
      'gateway voice-speaker {"op":"said","id":1}',
    );
    await new Promise((r) => setTimeout(r, 900));
    await dock.utterance();
    expect(dock.submitted).toEqual(["how is api", "how is api"]);
    // Nothing went to this computer's hub.
    expect(log.some((l) => l.startsWith("local.rpc"))).toBe(false);
  });

  it("is unchanged on this computer's hub: its own speaker reads hands-free replies", async () => {
    const log: string[] = [];
    let live = false;
    const local = localHost(log, "how is api");
    const host = {
      ...local.host,
      rpc: async (method: string, params: Json = {}) => {
        log.push(`local.rpc ${method}`);
        if (method === "speech.status")
          return { speakers: [{ device: "computer", live }] } as Json;
        if (method === "speech.control" && params.op === "live")
          live = params.value;
        return {} as Json;
      },
    } as DesktopAPI;
    const dock = await dockOn(host);
    expect(dock.find(".voice-dock")).not.toBeNull();
    await dock.click(dock.find("[data-voice-hands-free]")!);
    await dock.utterance();
    await dock.settle();
    expect(dock.submitted).toEqual(["how is api"]);
    expect(log).toContain("local.voiceSpeaker start");
    expect(log).toContain("local.voiceTranscribe");
    expect(live).toBe(true);
    // This computer's hub reads to its speakers as it always did: the play button names none.
    await readMessageAloud(host, "T", 5);
    expect(log.at(-1)).toBe("local.rpc speech.request");
  });
});

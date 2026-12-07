import { afterEach, describe, expect, it, vi } from "vitest";
import { remoteHubApi } from "../desktop/remote-hub-api";
import type { DesktopAPI, DesktopEvent, Json } from "../shared/types";
import { FakeEvent, installFakeDOM, type FakeElement } from "./fake-dom";

/* The desktop app showing a remote hub (desktop/renderer.tsx): the page's host is the remote
 * hub's API with this computer's voice kept (desktop/remote-hub-api.ts). Before, the remote
 * API replaced the local one whole, so the voice dock had no capture and rendered nothing. */

type Listener = (event: DesktopEvent) => void;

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
  const readAloudVoices = { list: async () => ({}) };
  return fakeHost("local", log, {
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
    voiceSay: async (text: string) => {
      log.push(`local.voiceSay ${text}`);
      return "completed";
    },
    voiceSayStop: async () => {},
    screenReader: async () => false,
    readAloudVoices,
  });
}

/** A remote hub's API (shared/remote.ts `RemoteHost.api()`): no voice of its own. */
function remoteHost(
  log: string[],
  rpc?: (method: string, params: Json) => Json,
) {
  return fakeHost("remote", log, {
    rpc: async (method: string, params: Json = {}) => {
      log.push(`remote.rpc ${method}`);
      return rpc?.(method, params) ?? ({} as Json);
    },
  });
}

describe("a remote hub's host", () => {
  it("keeps this computer's voice and sends everything else to the remote hub", async () => {
    const log: string[] = [];
    const local = localHost(log);
    const remote = remoteHost(log);
    const api = remoteHubApi(remote.host, local.host);
    // Recording, recognition, one-off speech and the read-aloud voice: this computer's.
    expect(api.voiceStatus).toBe(local.host.voiceStatus);
    expect(api.voiceSetup).toBe(local.host.voiceSetup);
    expect(api.voiceArm).toBe(local.host.voiceArm);
    expect(api.voiceTranscribe).toBe(local.host.voiceTranscribe);
    expect(api.voiceSay).toBe(local.host.voiceSay);
    expect(api.voiceSayStop).toBe(local.host.voiceSayStop);
    expect(api.readAloudVoices).toBe(local.host.readAloudVoices);
    expect(api.screenReader).toBe(local.host.screenReader);
    // This computer's `twr speak` registers with its own hubs: not offered for a remote one.
    expect(api.voiceSpeaker).toBeUndefined();
    // The hub-facing calls are the remote hub's.
    expect(api.rpc).toBe(remote.host.rpc);
    expect(api.connect).toBe(remote.host.connect);
    await api.rpc("voice.session", {});
    await api.rpc("briefing", {});
    expect(log).toEqual(["remote.rpc voice.session", "remote.rpc briefing"]);
  });

  it("writes Listen while speaking to this computer's config, the rest to the hub's", async () => {
    const log: string[] = [];
    const api = remoteHubApi(remoteHost(log).host, localHost(log).host);
    await api.configSet(["voice"], "listen_while_speaking", true);
    await api.configSet(["voice"], "model", "small");
    await api.configSet(["speech"], "read", "live");
    expect(log).toEqual([
      'local.configSet [["voice"],"listen_while_speaking",true]',
      'remote.configSet [["voice"],"model","small"]',
      'remote.configSet [["speech"],"read","live"]',
    ]);
  });

  it("passes on the remote hub's events and only this computer's app-wide ones", () => {
    const log: string[] = [];
    const local = localHost(log);
    const remote = remoteHost(log);
    const api = remoteHubApi(remote.host, local.host);
    const seen: string[] = [];
    const off = api.onEvent((event) => seen.push(event.type));
    remote.emit({ type: "state" });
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
    expect(seen).toEqual([
      "state",
      "menu-hands-free",
      "menu-catch-up",
      "screen-reader",
      "voice-install",
      "voice-preview",
    ]);
    off();
    expect(local.listeners.size).toBe(0);
    expect(remote.listeners.size).toBe(0);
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
    return { find, click, utterance, settle, submitted, drafted, contexts };
  }

  it("renders on a remote hub, dictates and talks hands-free with this computer's recognizer", async () => {
    const log: string[] = [];
    const remote = remoteHost(log);
    const host = remoteHubApi(remote.host, localHost(log, "how is api").host);
    const dock = await dockOn(host);
    // The row is there, with its microphone and Hands-free.
    expect(dock.find(".voice-dock")).not.toBeNull();
    expect(dock.find("[data-voice-push]")).not.toBeNull();
    expect(dock.find("[data-voice-hands-free]")).not.toBeNull();
    // Dictation: recorded and recognized here, drafted into the message box.
    await dock.click(dock.find("[data-voice-push]")!);
    await dock.utterance();
    await dock.click(dock.find("[data-voice-push]")!);
    expect(dock.drafted).toEqual(["how is api"]);
    expect(log).toContain("local.voiceTranscribe");
    expect(log).toContain("local.voiceArm true");
    // Hands-free: what is said goes to the hub shown (the page's `submit`, over its `rpc`).
    await dock.click(dock.find("[data-voice-hands-free]")!);
    await dock.utterance();
    await dock.settle();
    expect(dock.submitted).toEqual(["how is api"]);
    // No speaker of this computer is started, and none is looked for on the remote hub.
    expect(log.some((l) => l.startsWith("local.voiceSpeaker"))).toBe(false);
    expect(log.filter((l) => /speech\.(status|control)/.test(l))).toEqual([]);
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
  });
});

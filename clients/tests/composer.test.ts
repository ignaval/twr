import {
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  onTestFinished,
  vi,
} from "vitest";
import type {
  DesktopEvent,
  EngineHub,
  HubEvent,
  InboxSource,
  Json,
  Thread,
} from "../shared/types";
import type { NativeVoiceEvent, VoiceCaptureStatus } from "../shared/voice";
import { SUGGEST_SETTLE_MS } from "../shared/assistance";
import {
  FakeEvent,
  installFakeDOM,
  press,
  replaceValue,
  typeInto,
  FakeDocument,
  type FakeElement,
  type FakeTextArea,
} from "./fake-dom";

/* The whole App on a fake host and a stand-in DOM (fake-dom.ts), driven through its
 * message box as a person would: typing, Enter, the sidebar, Take back. */

// `workspaceEntries` runs once in every render of App's body, and the conversation calls
// `useVirtualizer` in every render of its own: counting the calls counts the renders.
const renders = vi.hoisted(() => ({ app: 0, conversation: 0 }));
vi.mock("../shared/workspaceTree", async (importOriginal) => {
  const real = await importOriginal<typeof import("../shared/workspaceTree")>();
  return {
    ...real,
    workspaceEntries: (...args: Parameters<typeof real.workspaceEntries>) => {
      renders.app++;
      return real.workspaceEntries(...args);
    },
  };
});
vi.mock("@tanstack/react-virtual", async (importOriginal) => {
  const real = await importOriginal<typeof import("@tanstack/react-virtual")>();
  return {
    ...real,
    useVirtualizer: ((...args: Parameters<typeof real.useVirtualizer>) => {
      renders.conversation++;
      return real.useVirtualizer(...args);
    }) as typeof real.useVirtualizer,
  };
});

const thread = (fields: Partial<Thread>): Thread => ({
  runtime: "fake",
  box_name: "local",
  mode: "default",
  status: "idle",
  accent: "#3366ff",
  is_orchestrator: false,
  ...fields,
  id: fields.id!,
  name: fields.name!,
});
const views: Record<string, Thread[]> = {
  default: [
    thread({ id: "orch", name: "orchestrator", is_orchestrator: true }),
    thread({ id: "w1", name: "builder" }),
    thread({ id: "w2", name: "tester" }),
  ],
  other: [thread({ id: "orch2", name: "orchestrator", is_orchestrator: true })],
};

/** What a test changes in the fake host: everything else answers as an idle hub. */
type HostOptions = {
  /** Answers a method before the defaults do; `undefined` falls through to them. */
  rpc?: (method: string, params: Json) => Promise<Json> | undefined;
  /** The configuration's settings (`configRead`). */
  settings?: Json;
  /** Every conversation's transcript. */
  events?: Json[];
  /** The device's encrypted storage at start. */
  secure?: Record<string, string>;
  /** The connection takes uploads. */
  uploads?: boolean;
  voice?: boolean;
  /** This computer's speaker bridge, which shows the header's read-aloud control. */
  speaker?: boolean;
  voiceStatus?: () => Promise<VoiceCaptureStatus>;
  voiceSetup?: () => Promise<VoiceCaptureStatus>;
  inboxSources?: InboxSource[];
  /**
   * How `connect` answers (default: it connects): a function of the workspace asked for, or
   * what it answers (`desktop.paths` and how the hub's engine compares).
   */
  connect?:
    Json | ((workspace: string, options?: { byId?: boolean }) => Promise<Json>);
  /** What `twr ws list --json` lists (default: the views' workspaces). */
  listing?: Json[];
  /** What the bootstrap says of the workspace (default: `default`, an id). */
  boot?: { workspace: string; typed?: boolean };
  /** No live view arrives at start (the first connection failed). */
  noLive?: boolean;
  /** The running workspaces' hubs on another engine (`engineHubs`). */
  engineHubs?: EngineHub[];
  /** The CLI's commands (`catalog`). */
  catalog?: Json[];
  /** A phone: the mobile app at 390 points (its speaker, too, says what it reads). */
  phone?: boolean;
  /** The phone's background voice, headset buttons, haptics and Live Activity. */
  nativePhone?: Json;
  /** The phone's own words (`NativeVoice.say`): a read-back, a briefing. */
  nativeSay?: (text: string) => Promise<"completed" | "stopped">;
};

function fakeHost(options: HostOptions = {}) {
  const listeners = new Set<(event: DesktopEvent) => void>();
  const secure = new Map<string, string>(Object.entries(options.secure || {}));
  const sent: { method: string; params: Json }[] = [];
  const voiceListeners = new Set<(event: NativeVoiceEvent) => void>();
  const voiceOps: string[] = [];
  const nativeVoice = {
    status:
      options.voiceStatus || (async () => ({ available: true, local: true })),
    start: async ({ mode }: { mode: string }) => {
      voiceOps.push("start:" + mode);
      if (mode === "push")
        voiceListeners.forEach((listener) => listener({ type: "speechStart" }));
    },
    stop: async () => {
      voiceOps.push("stop");
    },
    cancel: async () => {
      voiceOps.push("cancel");
    },
    onEvent: (callback: (event: NativeVoiceEvent) => void) => {
      voiceListeners.add(callback);
      return () => {
        voiceListeners.delete(callback);
      };
    },
    // The phone's speaker (the gateway's, said on the phone): its controls are recorded.
    ...(options.phone
      ? {
          speaker: async (op: string) => {
            voiceOps.push("speaker:" + op);
            return { running: true, playing: false, paused: false, queued: 0 };
          },
        }
      : {}),
    ...(options.nativePhone ? { phone: options.nativePhone } : {}),
    ...(options.nativeSay
      ? { say: options.nativeSay, stopSaying: async () => {} }
      : {}),
  };
  const host = {
    sent,
    nativeVoice: options.voice ? nativeVoice : undefined,
    voiceSpeaker: options.speaker
      ? async () => ({
          device: "computer",
          running: true,
          active: false,
          name: "desktop",
          playing: false,
          paused: false,
          queued: 0,
        })
      : undefined,
    voiceSetup: options.voiceSetup,
    voiceOps,
    voiceEvent: (event: NativeVoiceEvent) =>
      voiceListeners.forEach((listener) => listener(event)),
    secure,
    /** What `thread.queue` lists, by thread. */
    queues: {} as Record<string, Json[]>,
    emit: (event: DesktopEvent) =>
      listeners.forEach((listener) => listener(event)),
    secureRead: async (key: string) => secure.get(key) ?? null,
    secureWrite: async (key: string, value: string) =>
      void secure.set(key, value),
    secureDelete: async (key: string) => void secure.delete(key),
    bootstrap: async () => ({
      workspace: "default",
      ...options.boot,
      hostId: "composer-test",
      platform: "linux",
      home: "/home/test",
      version: "0.0.0",
      theme: null,
      terminals: [],
    }),
    connect:
      typeof options.connect === "function"
        ? options.connect
        : async () => options.connect || {},
    /** The CLI commands run, joined. */
    cliCalls: [] as string[],
    engineHubs: options.engineHubs
      ? async () => options.engineHubs || []
      : undefined,
    /** How many times the app read every workspace's requests. */
    inboxReads: 0,
    inboxSources: async () => {
      host.inboxReads++;
      return options.inboxSources || [];
    },
    rpc: async (method: string, params: Json = {}) => {
      const answer = options.rpc?.(method, params);
      if (answer !== undefined) return answer;
      if (method === "thread.transcript")
        return { events: options.events || [], more: false };
      if (method === "desktop.slash_commands")
        return [
          { id: "jobs", title: "Jobs" },
          { id: "usage", title: "Usage" },
        ];
      if (method === "thread.queue") return host.queues[params.thread] || [];
      if (method === "message.withdraw") {
        const queue = host.queues[params.thread] || [];
        const message = queue.find((m) => m.ref === params.ref);
        host.queues[params.thread] = queue.filter((m) => m !== message);
        return { withdrawn: true, prompt: message?.prompt };
      }
      if (method === "say" || method === "thread.send") {
        sent.push({ method, params });
        return { action: "sent" };
      }
      return {};
    },
    cli: async (args: string[]) => {
      host.cliCalls.push(args.join(" "));
      return args.join(" ") === "ws list --json"
        ? {
            stdout: JSON.stringify(options.listing || Object.keys(views)),
            stderr: "",
            code: 0,
          }
        : { stdout: "", stderr: "", code: 0 };
    },
    catalog: async () => options.catalog || [],
    configRead: async () => ({
      content: "",
      hash: "",
      path: "",
      settings: options.settings || {},
    }),
    configSave: async () => {},
    configSet: async () => {},
    onEvent: (callback: (event: DesktopEvent) => void) => {
      listeners.add(callback);
      return () => listeners.delete(callback);
    },
    quit: async () => {},
    copyText: async () => {},
    openExternal: async () => {},
    reveal: async () => {},
    exportText: async () => {},
    pickDirectory: async () => null,
    terminalOpen: async () => ({}),
    terminalFocus() {},
    terminalAck() {},
    terminalWrite() {},
    terminalResize() {},
    terminalClose: async () => {},
    terminalRead: async () => ({ data: "", sequence: 0 }),
    uploadFile: options.uploads
      ? async (file: { name: string }, thread: string) => ({
          path: "/w/.twr-uploads/u/" + file.name,
          thread,
        })
      : undefined,
    /** Delivers a message from the device's outbox; unset, the app never uses one. */
    sendMessage: undefined as ((message: Json) => Promise<Json>) | undefined,
  };
  return host;
}

type Mounted = Awaited<ReturnType<typeof mount>>;
async function mount(
  options: HostOptions & {
    /** This device's localStorage at start. */
    local?: Record<string, string>;
    /** The paired hub's id, as the mobile app marks it on the page. */
    hub?: string;
    mobile?: boolean;
    /** A foldable's posture, as the phone's layout marks it on the page. */
    fold?: string;
  } = {},
) {
  const document = installFakeDOM() as FakeDocument;
  (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
  for (const [key, value] of Object.entries(options.local || {}))
    localStorage.setItem(key, value);
  if (options.hub) document.documentElement.dataset.hub = options.hub;
  if (options.mobile || options.phone)
    document.documentElement.dataset.mobile = "true";
  // A phone's width: every `max-width` of 390 points or more matches.
  if (options.phone)
    (globalThis as any).window.matchMedia = (query: string) => ({
      matches: Number(/max-width:\s*(\d+)px/.exec(query)?.[1] || 0) >= 390,
      media: query,
      addEventListener() {},
      removeEventListener() {},
      addListener() {},
      removeListener() {},
    });
  if (options.fold) document.documentElement.dataset.fold = options.fold;
  const host = fakeHost(options);
  (window as any).twr = host;
  // react-dom looks for a DOM as it loads: import it once the stand-in is in place.
  const { act, createElement } = await import("react");
  const { createRoot } = await import("react-dom/client");
  const App = (await import("../shared/App")).default;
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container as unknown as Element);
  const settle = () =>
    act(async () => {
      for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
    });
  /** Lets `ms` of real time pass, then what it set off. */
  const wait = async (ms: number) => {
    await act(() => new Promise<void>((r) => setTimeout(r, ms)));
    await settle();
  };
  /** Delivers a workspace's live view, as the hub does once it is connected. */
  const live = async (
    workspace: string,
    threads = views[workspace],
    attention: Json[] = [],
  ) => {
    await act(async () => {
      host.emit({ type: "connection", connected: true } as DesktopEvent);
      host.emit({
        type: "state",
        state: {
          threads,
          attention,
          decisions: [],
          decisions_seen: 0,
          head: 1,
        },
      } as DesktopEvent);
    });
    await settle();
  };
  await act(async () => root.render(createElement(App)));
  await settle();
  if (!options.noLive) await live("default");
  const all = (selector: string) => document.querySelectorAll(selector);
  const find = (selector: string, text?: string) => {
    const node = all(selector).find(
      (node) => text === undefined || node.textContent.includes(text),
    );
    if (!node) throw new Error(`Nothing matches ${selector} ${text ?? ""}`);
    return node as FakeElement;
  };
  const click = async (node: FakeElement, init: Record<string, any> = {}) => {
    await act(async () => {
      node.dispatchEvent(
        new FakeEvent("click", {
          bubbles: true,
          cancelable: true,
          button: 0,
          detail: 1,
          ...init,
        }),
      );
    });
    await settle();
  };
  const box = () => find(".composer textarea") as FakeTextArea;
  return {
    document,
    host,
    act,
    settle,
    wait,
    live,
    all,
    find,
    click,
    box,
    type: (text: string) => act(async () => typeInto(box(), text)),
    /** Replaces the whole text, as a paste over a selection does. */
    replace: (text: string) => act(async () => replaceValue(box(), text)),
    /** Loses or regains the hub. */
    connection: async (connected: boolean) => {
      await act(async () =>
        host.emit({ type: "connection", connected } as DesktopEvent),
      );
      await settle();
    },
    press: async (key: string, init?: Record<string, unknown>) => {
      await act(async () => void press(box(), key, init));
      await settle();
    },
    unmount: () => act(async () => root.unmount()),
    /** Opens the sidebar drawer from the header (it starts closed). */
    drawer: async () => {
      await click(find('.topbar [aria-label="Show sidebar"]'));
    },
    /** Opens a worker's conversation with one click on its card in the sidebar drawer. */
    talkTo: async (name: string) => {
      await click(find('.topbar [aria-label="Show sidebar"]'));
      await click(find(".sidebar .thread-card", name));
    },
    /** Switches to another workspace's orchestrator from the sidebar drawer. */
    switchTo: async (workspace: string) => {
      await click(find('.topbar [aria-label="Show sidebar"]'));
      await click(
        find(`[data-workspace=${workspace}] .workspace-orchestrator`),
      );
      await live(workspace);
    },
  };
}

let mounted: Mounted;
const app = () => mounted;

describe("a workspace that cannot be opened at start", () => {
  it("still lists the workspaces, so another can be picked", async () => {
    const app = await mount({
      connect: async () => {
        throw new Error(
          "Workspace does not exist; create it before connecting",
        );
      },
      listing: [{ id: "a", name: "acme", default: false, hub: "stopped" }],
    });
    expect(app.host.cliCalls).toContain("ws list --json");
    // In the header's workspace menu, and in the sidebar drawer.
    expect(
      app.find(".workspace-menu .actions-menu-items button", "acme"),
    ).toBeTruthy();
    expect(app.find("[data-workspace=a]").textContent).toContain("acme");
    await app.unmount();
    // (The file's first mount loads the whole app: more than the default 5 s under load.)
  }, 30_000);
});

describe("a switch to another workspace", () => {
  it("leaves the drawer open when you opened it again before the switch ended", async () => {
    let finish = () => {};
    const app = await mount({
      connect: (workspace: string) =>
        workspace === "other"
          ? new Promise((resolve) => (finish = () => resolve({})))
          : Promise.resolve({}),
    });
    // The hub's live view arrives while the switch still reads the rest: it says connected.
    await app.switchTo("other");
    expect(app.find(".app").className).toContain("sidebar-hidden");
    await app.drawer();
    await app.act(async () => finish());
    await app.settle();
    expect(app.find(".app").className).not.toContain("sidebar-hidden");
    expect(app.box().getAttribute("aria-label")).toBe("Message orchestrator");
    await app.unmount();
  });
});

describe("a confirmation open as the workspace changes", () => {
  it("closes: a request's id is in both, and the other workspace's must stay", async () => {
    const dropped: Json[] = [];
    const app = await mount({
      rpc: (method, params) => {
        if (method === "request.list")
          return Promise.resolve({
            requests: [
              {
                id: "r1",
                title: "Add rate limits",
                state: "open",
                threads: [],
              },
            ],
          });
        if (method === "request.drop") dropped.push(params);
        return undefined;
      },
    });
    await app.click(app.find(".request-list button", "Add rate limits"));
    await app.click(app.find(".request-menu button", "Drop request…"));
    expect(app.find("[role=dialog]").textContent).toContain(
      "Drop “Add rate limits”?",
    );
    // A notification of another workspace is opened meanwhile.
    await app.act(async () => {
      window.dispatchEvent(
        new FakeEvent("twr:open-attention", {
          detail: { workspace: "b" },
        }) as unknown as Event,
      );
    });
    await app.settle();
    await app.live("b", []);
    expect(
      app.all("[role=dialog]").some((n) => n.textContent.includes("Drop “")),
    ).toBe(false);
    expect(dropped).toEqual([]);
    await app.unmount();
  }, 30_000);
});

describe("a workspace the app holds the id of", () => {
  it("is connected by that id alone: the bootstrap's, and a listed one's", async () => {
    const calls: [string, { byId?: boolean } | undefined][] = [];
    const app = await mount({
      connect: async (workspace: string, options?: { byId?: boolean }) => {
        calls.push([workspace, options]);
        return { workspace };
      },
      listing: [
        { id: "default", name: "default", default: true, hub: "running" },
        { id: "b", name: "acme", default: false, hub: "stopped" },
      ],
    });
    // Picked in the header's workspace menu.
    await app.click(
      app.find(".workspace-menu .actions-menu-items button", "acme"),
    );
    expect(calls).toEqual([
      ["default", { byId: true }],
      ["b", { byId: true }],
    ]);
    await app.unmount();
  }, 30_000);
});

describe("a workspace given by name", () => {
  it("is asked for by name again on Reconnect, once its first connection failed", async () => {
    const calls: [string, { byId?: boolean } | undefined][] = [];
    const app = await mount({
      // The desktop app started with `TWR_WORKSPACE=acme`, `client-x`'s new name.
      boot: { workspace: "acme", typed: true },
      noLive: true,
      connect: async (workspace: string, options?: { byId?: boolean }) => {
        calls.push([workspace, options]);
        if (calls.length === 1) throw new Error("config.toml: invalid TOML");
        return { workspace };
      },
      listing: [
        { id: "client-x", name: "acme", default: true, hub: "stopped" },
      ],
    });
    await app.click(app.find("button", "Reconnect"));
    expect(calls).toEqual([
      ["acme", { byId: false }],
      ["client-x", { byId: false }],
    ]);
    await app.unmount();
  }, 30_000);
});

describe("the latest user message above conversation history", () => {
  afterEach(async () => {
    await mounted.unmount();
  });
  const start = async (options: HostOptions = {}) => {
    vi.resetModules();
    mounted = await mount(options);
  };
  const prompt = (
    turn: number,
    text: string,
    from = "user",
    thread = "orch",
  ): HubEvent => ({
    id: `${thread}:${turn}`,
    thread,
    seq: turn * 10,
    turn,
    ts: "2026-11-17T12:00:00Z",
    kind: "turn.started",
    data: { from, prompt: text },
  });
  const preview = () => app().find(".latest-user-preview").textContent;
  const deferredPage = () => {
    let resolve!: (page: Json) => void;
    let reject!: (error: Error) => void;
    const promise = new Promise<Json>((yes, no) => {
      resolve = yes;
      reject = no;
    });
    return { promise, resolve, reject };
  };

  it("shows only the latest user's first line and ignores drafts and automatic turns", async () => {
    await start({
      events: [
        prompt(1, "Older request"),
        prompt(2, "Latest request\r\nA second line"),
        prompt(3, "Automatic prompt", "orchestrator"),
      ],
    });
    expect(preview()).toBe("Latest request");
    expect(
      app().find(".latest-user-message button").getAttribute("aria-label"),
    ).toBe("Jump to your previous message: Latest request");
    expect(app().all(".conversation-scroll .latest-user-message")).toHaveLength(
      0,
    );
    await app().type("Unsent draft");
    expect(preview()).toBe("Latest request");
    await app().connection(false);
    expect(preview()).toBe("Latest request");
  });

  it("updates on a live user message, but keeps it through agent replies and prepended history", async () => {
    let subscription = "";
    await start({
      rpc: (method, params) => {
        if (method === "desktop.subscribe") subscription = params.subscription;
        if (method === "thread.transcript")
          return Promise.resolve({
            events: [
              prompt(
                params.turn || 2,
                "Request " + (params.turn || 2) + "x".repeat(3000),
              ),
            ],
            turn: params.turn || 2,
            more: false,
          });
      },
    });
    await app().click(app().find(".load-earlier"));
    expect(preview()).toContain("Request 2");
    await app().act(async () => {
      app().host.emit({
        type: "thread",
        subscription,
        event: prompt(3, "New request\nDetails"),
      });
    });
    await app().wait(60);
    expect(preview()).toBe("New request");
    await app().act(async () => {
      app().host.emit({
        type: "thread",
        subscription,
        event: {
          ...prompt(4, ""),
          kind: "agent.text",
          data: { text: "Reply", delta: true },
        },
      });
    });
    await app().wait(60);
    expect(preview()).toBe("New request");
  });

  it("loads beyond three automatic turns and all pages to find the latest user", async () => {
    const turns: number[] = [];
    await start({
      rpc: (method, params) => {
        if (method !== "thread.transcript") return;
        const turn = params.turn || 8;
        turns.push(turn);
        const paged = turn === 4 && !params.since_seq;
        return Promise.resolve({
          events: params.since_seq
            ? []
            : [
                prompt(
                  turn,
                  turn === 3
                    ? "Actual latest request\nDetails"
                    : "x".repeat(3100),
                  turn === 3 ? "user" : "orchestrator",
                ),
              ],
          turn,
          more: paged,
          next: turn * 10,
        });
      },
    });
    expect(turns).toEqual([8, 7, 6, 5, 4, 4, 3]);
    expect(preview()).toBe("Actual latest request");
  });

  it("subscribes and accepts live messages while an automatic worker's older history is pending", async () => {
    const older = deferredPage();
    const calls: string[] = [];
    let subscription = "";
    await start({
      rpc: (method, params) => {
        if (method === "desktop.subscribe") {
          calls.push("subscribe");
          subscription = params.subscription;
        }
        if (method !== "thread.transcript") return;
        calls.push(String(params.turn || "recent"));
        return params.turn
          ? older.promise
          : Promise.resolve({
              events: [
                prompt(100, "Automatic " + "x".repeat(3100), "orchestrator"),
              ],
              turn: 100,
              more: false,
              next: 1000,
            });
      },
    });
    expect(calls).toEqual(["recent", "subscribe", "99"]);
    expect(app().all(".transcript-loading")).toHaveLength(0);
    expect(
      app().find(".conversation-scroll").getAttribute("aria-busy"),
    ).toBeNull();
    expect(app().find(".latest-user-empty").textContent).toBe(
      "Loading your previous message…",
    );
    await app().act(async () =>
      app().host.emit({
        type: "thread",
        subscription,
        event: prompt(101, "Live user request"),
      }),
    );
    await app().wait(60);
    expect(preview()).toBe("Live user request");
    await app().act(async () =>
      older.resolve({
        events: [prompt(99, "Older automatic task", "orchestrator")],
        more: false,
      }),
    );
    await app().settle();
    expect(preview()).toBe("Live user request");
    expect(calls).toEqual(["recent", "subscribe", "99"]);
  });

  it("retains recent history and live delivery when an older page fails, and allows retry", async () => {
    let failOlder = true;
    let subscription = "";
    const turns: number[] = [];
    await start({
      rpc: (method, params) => {
        if (method === "desktop.subscribe") subscription = params.subscription;
        if (method !== "thread.transcript") return;
        const turn = params.turn || 100;
        turns.push(turn);
        if (!params.turn)
          return Promise.resolve({
            events: [prompt(100, "Recent user request")],
            turn: 100,
            more: false,
          });
        if (params.since_seq && failOlder)
          return Promise.reject(new Error("Older page unavailable"));
        return Promise.resolve({
          events: params.since_seq
            ? []
            : [prompt(99, "x".repeat(3100), "orchestrator")],
          more: !params.since_seq,
          next: 990,
        });
      },
    });
    expect(turns).toEqual([100, 99, 99]);
    expect(preview()).toBe("Recent user request");
    expect(
      app().find(".conversation-scroll .error-banner").textContent,
    ).toContain("Older page unavailable");
    expect(app().all(".transcript-loading")).toHaveLength(0);
    await app().act(async () =>
      app().host.emit({
        type: "thread",
        subscription,
        event: prompt(101, "Live request after failure"),
      }),
    );
    await app().wait(60);
    expect(preview()).toBe("Live request after failure");
    expect(turns).toEqual([100, 99, 99]); // No automatic retry loop on live updates.
    failOlder = false;
    await app().click(app().find(".load-earlier"));
    expect(turns).toEqual([100, 99, 99, 99, 99]);
    expect(app().all(".conversation-scroll .error-banner")).toHaveLength(0);
    expect(preview()).toBe("Live request after failure");
  });

  it.each(["page", "error"])(
    "ignores an old conversation's delayed %s without disturbing the new lookup",
    async (result) => {
      const oldPage = deferredPage();
      const workerPage = deferredPage();
      const calls: string[] = [];
      await start({
        rpc: (method, params) => {
          if (method !== "thread.transcript") return;
          calls.push(
            `${params.thread}:${params.turn || "recent"}:${params.since_seq || 0}`,
          );
          if (params.turn)
            return params.thread === "orch"
              ? oldPage.promise
              : workerPage.promise;
          const turn = params.thread === "orch" ? 100 : 10;
          return Promise.resolve({
            events: [
              prompt(turn, "x".repeat(3100), "orchestrator", params.thread),
            ],
            turn,
            more: false,
          });
        },
      });
      await app().talkTo("builder");
      expect(calls).toEqual([
        "orch:recent:0",
        "orch:99:0",
        "w1:recent:0",
        "w1:9:0",
      ]);
      await app().act(async () => {
        if (result === "error")
          oldPage.reject(new Error("Stale history error"));
        else
          oldPage.resolve({
            events: [prompt(99, "Stale user request")],
            more: true,
            next: 991,
          });
      });
      await app().settle();
      expect(calls).toHaveLength(4); // No next page or duplicate worker request.
      expect(app().all(".latest-user-preview")).toHaveLength(0);
      expect(app().all(".conversation-scroll .error-banner")).toHaveLength(0);
      expect(app().find(".load-earlier").disabled).toBe(true);
      await app().act(async () =>
        workerPage.resolve({
          events: [prompt(9, "Worker's latest request", "user", "w1")],
          more: false,
        }),
      );
      await app().settle();
      expect(preview()).toBe("Worker's latest request");
      expect(app().find(".load-earlier").disabled).toBe(false);
    },
  );

  it("keeps short-conversation context bounded to three turns after subscribing", async () => {
    const calls: string[] = [];
    await start({
      rpc: (method, params) => {
        if (method === "desktop.subscribe") calls.push("subscribe");
        if (method !== "thread.transcript") return;
        const turn = params.turn || 8;
        calls.push(String(turn));
        return Promise.resolve({
          events: [
            prompt(turn, "Short context", turn === 8 ? "user" : "orchestrator"),
          ],
          turn,
          more: false,
        });
      },
    });
    expect(calls).toEqual(["8", "subscribe", "7", "6", "5"]);
  });

  it("clears the previous conversation's line while a thread deep dive loads", async () => {
    let finish: (value: Json) => void = () => {};
    await start({
      rpc: (method, params) => {
        if (method !== "thread.transcript") return;
        return params.thread === "orch"
          ? Promise.resolve({
              events: [prompt(1, "Orchestrator request")],
              more: false,
            })
          : new Promise((resolve) => {
              finish = resolve;
            });
      },
    });
    expect(preview()).toBe("Orchestrator request");
    await app().talkTo("builder");
    expect(app().all(".latest-user-preview")).toHaveLength(0);
    expect(app().find(".latest-user-empty").textContent).toBe(
      "Loading your previous message…",
    );
    await app().act(async () =>
      finish({
        events: [prompt(1, "Worker request", "user", "w1")],
        more: false,
      }),
    );
    await app().settle();
    expect(preview()).toBe("Worker request");
  });

  it("shows no row over a complete history without a message from you", async () => {
    await start({ events: [prompt(1, "Automatic", "orchestrator")] });
    // It has a conversation: "No messages from you yet" over it would read as empty.
    expect(app().all(".latest-user-message")).toHaveLength(0);
  });

  it("keeps a message with a blank first line reachable", async () => {
    await start({ events: [prompt(1, "\nDetails on the next line")] });
    expect(preview()).toBe("Blank first line");
    expect(
      app().find(".latest-user-message button").getAttribute("title"),
    ).toBe("Blank first line");
  });
});

describe("dictation in the shared desktop and mobile composer", () => {
  afterEach(async () => {
    await mounted.unmount();
  });
  const start = async (options: Parameters<typeof mount>[0] = {}) => {
    vi.resetModules();
    mounted = await mount({ ...options, voice: true });
  };
  const voiceEvent = async (event: NativeVoiceEvent) => {
    await app().act(async () => app().host.voiceEvent(event));
    await app().settle();
  };
  const mic = () => app().find("[data-voice-push]");
  const dictate = async (text: string) => {
    // Keyboard activation exercises the same microphone button without pointer events.
    await app().click(mic(), { detail: 0 });
    await app().click(mic(), { detail: 0 });
    await voiceEvent({ type: "final", text });
  };
  const send = async () => {
    await app().act(async () => {
      app()
        .find("form.composer")
        .dispatchEvent(
          new FakeEvent("submit", { bubbles: true, cancelable: true }),
        );
    });
    await app().settle();
  };

  it.each([false, true])(
    "appends to the latest draft, focuses it, and sends only explicitly (mobile=%s)",
    async (mobile) => {
      await start({ mobile });
      await app().type("Typed first.");
      await app().click(mic(), { detail: 0 });
      await app().type(" Still typing.");
      await app().click(mic(), { detail: 0 });
      await voiceEvent({ type: "partial", text: "Spoken" });
      expect(app().box().value).toBe("Typed first. Still typing.");
      await voiceEvent({ type: "final", text: "Spoken last." });
      expect(app().host.sent).toEqual([]);
      expect(app().all(".voice-bar")).toHaveLength(0);
      expect(app().all("[role=dialog], [role=alertdialog]")).toHaveLength(0);
      expect(app().box().value).toBe("Typed first. Still typing. Spoken last.");
      expect(app().document.activeElement).toBe(app().box());
      await app().type(" Edited.");
      await send();
      expect(app().host.sent).toEqual([
        {
          method: "say",
          params: {
            message: "Typed first. Still typing. Spoken last. Edited.",
            seen_gseq: 1,
            to: "orchestrator",
            voice: true,
          },
        },
      ]);
      expect(app().box().value).toBe("");
    },
  );
  it.each([false, true])(
    "keeps active and error feedback inline and removes it after completion or dismissal (mobile=%s)",
    async (mobile) => {
      await start({ mobile });
      expect(app().all(".voice-bar")).toHaveLength(0);
      // The voice dock is in the message box, idle: push to talk right before Send, its
      // tools beside Upload, and no state row until something goes on.
      expect(app().find(".voice-dock").getAttribute("data-state")).toBe("idle");
      expect(app().all("form.composer .voice-dock.in-composer")).toHaveLength(
        1,
      );
      expect(app().all("form.composer .voice-dock-row")).toHaveLength(0);
      const actions = app().find("form.composer .composer-actions");
      const order = actions
        .querySelectorAll("button")
        .map((node: FakeElement) =>
          node.hasAttribute("data-voice-push")
            ? "talk"
            : node.className.includes("send-button")
              ? "send"
              : "other",
        );
      expect(order.slice(-2)).toEqual(["talk", "send"]);
      if (!mobile)
        expect(
          app().all(
            "form.composer .composer-voice-tools [data-voice-hands-free]",
          ),
        ).toHaveLength(1);
      await app().click(mic(), { detail: 0 });
      expect(app().all("form.composer .voice-dock-row")).toHaveLength(1);
      // On a computer, in the box's top line, so the box neither grows nor moves while voice
      // works; a touch layout keeps it at the box's foot, for its 44-point buttons.
      expect(
        app().all(
          'form.composer .composer-label .voice-dock-status[data-state="listening"] .voice-dock-row',
        ),
      ).toHaveLength(mobile ? 0 : 1);
      expect(
        app().all("form.composer .composer-voice .voice-dock-row"),
      ).toHaveLength(mobile ? 1 : 0);
      expect(app().find(".voice-dock").getAttribute("data-state")).toBe(
        "listening",
      );
      expect(app().find(".voice-dock-text").textContent).toContain("Listening");
      expect(app().all(".voice-bar")).toHaveLength(0);
      expect(app().all("[role=dialog], [role=alertdialog]")).toHaveLength(0);
      await app().click(mic(), { detail: 0 });
      expect(app().find(".voice-dock-text").textContent).toContain(
        "Transcribing",
      );
      await voiceEvent({ type: "final", text: "Editable words" });
      expect(app().all(".voice-bar")).toHaveLength(0);
      expect(app().find(".voice-dock").getAttribute("data-state")).toBe("idle");
      expect(app().find("form.composer").textContent).not.toMatch(
        /voice (?:is )?ready/i,
      );
      await app().click(mic(), { detail: 0 });
      await voiceEvent({ type: "error", message: "Microphone unavailable" });
      expect(app().find(".voice-dock .voice-bar").textContent).toContain(
        "Microphone unavailable",
      );
      expect(app().box().value).toBe("Editable words");
      await app().click(app().find(".voice-bar button", "Dismiss"));
      expect(app().all(".voice-bar")).toHaveLength(0);
      expect(app().box().value).toBe("Editable words");
    },
  );
  it("puts the dock back in the message box once after another page", async () => {
    await start();
    const grid = () =>
      app().click(
        app().find(
          ".conversation-menu .actions-menu-items button",
          "Thread grid",
        ),
      );
    for (let round = 0; round < 2; round++) {
      await grid();
      expect(app().all(".voice-dock")).toHaveLength(0);
      expect(app().all("[data-voice-push]")).toHaveLength(0);
      await app().switchTo("default");
      // One dock, one push to talk, one set of tools: in the new box, none left behind.
      expect(app().all(".voice-dock")).toHaveLength(1);
      expect(app().all("form.composer .voice-dock.in-composer")).toHaveLength(
        1,
      );
      expect(app().all("[data-voice-push]")).toHaveLength(1);
      expect(
        app().all("form.composer .composer-actions [data-voice-push]"),
      ).toHaveLength(1);
      expect(app().all("[data-voice-hands-free]")).toHaveLength(1);
      expect(app().all(".voice-dock-menu")).toHaveLength(1);
    }
  });
  it("removes model setup feedback after download without a ready dialog or acknowledgement", async () => {
    let finish!: (status: VoiceCaptureStatus) => void;
    await start({
      voiceStatus: async () => ({
        available: false,
        local: true,
        setup: true,
        problem: "No model",
      }),
      voiceSetup: () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    });
    await app().click(mic(), { detail: 0 });
    expect(app().find(".voice-dock .voice-bar").textContent).toContain(
      "Voice needs a speech model",
    );
    await app().click(app().find(".voice-bar button", "Download model"));
    expect(app().find(".voice-bar").textContent).toContain(
      "Downloading the speech model",
    );
    await app().act(async () => finish({ available: true, local: true }));
    await app().settle();
    expect(app().all(".voice-bar")).toHaveLength(0);
    expect(app().all("[role=dialog], [role=alertdialog]")).toHaveLength(0);
    expect(app().find("form.composer").textContent).not.toMatch(
      /voice (?:is )?ready/i,
    );
    expect(app().host.sent).toEqual([]);
  });
  it("keeps failed model setup inline with retry and dismiss actions", async () => {
    await start({
      voiceStatus: async () => ({
        available: false,
        local: true,
        setup: true,
        problem: "No model",
      }),
      voiceSetup: async () => {
        throw new Error("Download failed");
      },
    });
    await app().click(mic(), { detail: 0 });
    await app().click(app().find(".voice-bar button", "Download model"));
    expect(app().find(".voice-dock .voice-bar").textContent).toContain(
      "Download failed",
    );
    expect(app().all("[role=dialog], [role=alertdialog]")).toHaveLength(0);
    expect(app().find(".voice-bar button", "Download model")).toBeDefined();
    await app().click(app().find(".voice-bar button", "Dismiss"));
    expect(app().all(".voice-bar")).toHaveLength(0);
  });
  it("supports hold-to-talk, the keyboard shortcut, and an end-of-draft caret", async () => {
    await start();
    await app().type("Typed");
    const pointer = async (type: string) => {
      await app().act(async () => {
        mic().dispatchEvent(
          new FakeEvent(type, { bubbles: true, pointerId: 1, button: 0 }),
        );
      });
      await app().settle();
    };
    await pointer("pointerdown");
    await app().wait(360);
    await pointer("pointerup");
    expect(app().host.voiceOps).toContain("stop");
    await voiceEvent({ type: "final", text: "by holding" });
    expect(app().box().value).toBe("Typed by holding");
    expect(app().box().selectionStart).toBe(app().box().value.length);
    const shortcut = async () => {
      await app().act(async () => {
        window.dispatchEvent(
          new FakeEvent("keydown", {
            code: "Space",
            ctrlKey: true,
            shiftKey: true,
            bubbles: true,
            cancelable: true,
          }) as unknown as Event,
        );
      });
      await app().settle();
    };
    await shortcut();
    await shortcut();
    await voiceEvent({ type: "final", text: "by shortcut" });
    expect(app().box().value).toBe("Typed by holding by shortcut");
    expect(app().host.sent).toEqual([]);
  });
  it("guards slash suggestions and Run as loop against unreviewed dictation", async () => {
    const methods: string[] = [];
    await start({
      rpc: (method) => {
        methods.push(method);
        return undefined;
      },
    });
    await dictate("/job");
    methods.length = 0;
    await app().press("ArrowDown");
    await app().press("Enter");
    expect(methods).not.toContain("desktop.parse_slash");
    expect(app().find(".dialog").textContent).toContain(
      "Confirm spoken message",
    );
    await app().click(app().find(".dialog button", "Cancel"));
    await app().talkTo("builder");
    await dictate("Implement a task");
    await app().click(app().find('[role="switch"]', "Run as loop"));
    await app().press("Enter");
    expect(methods).not.toContain("thread.implement");
    expect(methods).not.toContain("loop.request");
    expect(app().find(".dialog").textContent).toContain(
      "Confirm spoken message",
    );
  });
  it("keeps dictation at the selected worker; hands-free still sends to the orchestrator", async () => {
    await start();
    await app().talkTo("builder");
    await dictate("Check the tests");
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message builder directly",
    );
    expect(app().host.sent).toEqual([]);
    await send();
    expect(app().host.sent).toEqual([
      {
        method: "thread.send",
        params: { thread: "w1", prompt: "Check the tests" },
      },
    ]);
    await app().type("Keep this worker draft");
    await app().click(app().find("[data-voice-hands-free]"));
    await voiceEvent({ type: "speechStart" });
    await voiceEvent({ type: "final", text: "How is the workspace?" });
    expect(app().host.sent.at(-1)).toMatchObject({
      method: "say",
      params: {
        to: "orchestrator",
        voice: true,
        message: "How is the workspace?",
      },
    });
    expect(app().box().value).toBe("Keep this worker draft");
    // The message was sent: the dock says so until the reply starts.
    expect(app().find(".voice-dock").getAttribute("data-state")).toBe(
      "thinking",
    );
    expect(app().find(".voice-dock-text").textContent).toContain(
      "Sent “How is the workspace?”",
    );
  });
  it("retains spoken provenance through edits and encrypted draft reload, then requires explicit review of approvals", async () => {
    const calls: Json[] = [];
    const rpc: HostOptions["rpc"] = (method, params) => {
      if (method === "say") {
        calls.push(params);
        return Promise.resolve(
          params.voice ? { action: "confirm" } : { action: "sent" },
        );
      }
    };
    await start({ rpc });
    await dictate("allow it");
    await app().replace("@builder yes");
    await app().wait(400);
    const secure = Object.fromEntries(app().host.secure);
    await app().unmount();
    await start({ rpc, secure });
    expect(app().box().value).toBe("@builder yes");
    await send();
    expect(calls).toHaveLength(1);
    expect(calls[0].voice).toBe(true);
    expect(app().find(".dialog").textContent).toContain(
      "Confirm spoken message",
    );
    await app().click(app().find(".dialog button", "Review in message box"));
    expect(calls).toHaveLength(1);
    expect(app().box().value).toBe("@builder yes");
    await send();
    expect(calls).toHaveLength(2);
    expect(calls[1].voice).toBeUndefined();
    expect(app().box().value).toBe("");
  });
  it.each(["/jobs", "!echo hello"])(
    "holds dictated composer commands for review: %s",
    async (command) => {
      const methods: string[] = [];
      await start({
        rpc: (method) => {
          methods.push(method);
          return undefined;
        },
      });
      await dictate(command);
      methods.length = 0;
      await send();
      expect(methods).not.toContain("desktop.parse_slash");
      expect(methods).not.toContain("shell.run");
      expect(app().find(".dialog").textContent).toContain(
        "Confirm spoken message",
      );
      expect(app().box().value).toBe(command);
    },
  );
  it("drops late results on conversation switches, cancellation, disconnect and errors", async () => {
    await start();
    await app().type("Keep orchestrator draft");
    await dictate("");
    expect(app().box().value).toBe("Keep orchestrator draft");
    await app().click(mic(), { detail: 0 });
    await app().talkTo("builder");
    await voiceEvent({ type: "final", text: "old conversation" });
    expect(app().box().value).toBe("");
    await app().type("Keep worker draft");
    await app().click(mic(), { detail: 0 });
    await app().click(app().find("button", "Cancel dictation"));
    await voiceEvent({ type: "final", text: "cancelled" });
    expect(app().box().value).toBe("Keep worker draft");
    await app().click(mic(), { detail: 0 });
    await voiceEvent({ type: "error", message: "Recognition failed" });
    await voiceEvent({ type: "final", text: "late after error" });
    expect(app().box().value).toBe("Keep worker draft");
    await app().click(mic(), { detail: 0 });
    await app().connection(false);
    await voiceEvent({ type: "final", text: "disconnected" });
    expect(app().box().value).toBe("Keep worker draft");
    expect(app().host.sent).toEqual([]);
  });
  it("keeps dictated text out of the offline delivery queue", async () => {
    await start();
    const deliver = vi.fn(async () => ({ ok: true }));
    app().host.sendMessage = deliver;
    await dictate("Check the tests");
    await app().connection(false);
    await send();
    expect(deliver).not.toHaveBeenCalled();
    expect(app().box().value).toBe("Check the tests");
    await app().live("default");
    await send();
    expect(deliver).not.toHaveBeenCalled();
    expect(app().host.sent[0]).toMatchObject({
      method: "say",
      params: { voice: true },
    });
  });
});

describe("the orchestrator-first shell", () => {
  beforeEach(async () => {
    vi.resetModules();
    mounted = await mount();
  });
  afterEach(async () => {
    await mounted.unmount();
  });
  const request = (fields: Partial<Json>): Json => ({
    revision: 1,
    reason: "permission",
    summary: "Run npm test",
    options: ["allow", "deny"],
    ...fields,
  });
  const keydown = (key: string, init: Record<string, unknown> = {}) =>
    app().act(async () => {
      press(app().document.body as unknown as FakeElement, key, init);
    });

  it("shows the actual screen-only reason and the full input on permission cards", async () => {
    await app().live("default", views.default, [
      request({
        attn_id: "req",
        thread: "w1",
        screen_only: "it asks for settings beyond the command",
        context: { input: "npm test -- --coverage", cwd: "/repo" },
      }),
    ]);
    expect(app().find(".grant-warning").textContent).toContain(
      "settings beyond the command",
    );
    expect(app().find(".request-cwd").textContent).toContain("/repo");
    expect(app().find(".full-request").textContent).toContain(
      "npm test -- --coverage",
    );
  });

  it("starts with the sidebar closed and opens it as a drawer: ≡, Ctrl B and Esc", async () => {
    const shell = app().find(".app");
    const toggle = app().find('.topbar [aria-label="Show sidebar"]');
    expect(shell.className).toContain("sidebar-hidden");
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(toggle.getAttribute("aria-controls")).toBe("twr-sidebar");
    // (A click focuses the button in a browser; the stand-in DOM is told to.)
    await app().act(async () => toggle.focus());
    await app().click(toggle);
    expect(app().find(".app").className).not.toContain("sidebar-hidden");
    const drawer = app().find("#twr-sidebar");
    expect(drawer.getAttribute("role")).toBe("dialog");
    expect(drawer.getAttribute("aria-modal")).toBe("true");
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    // Focus goes into it (the orchestrator it shows), and back to ≡ as Esc closes it.
    expect(
      drawer.contains(app().document.activeElement as any),
      "focus in the drawer",
    ).toBe(true);
    await keydown("Escape");
    await app().settle();
    expect(app().find(".app").className).toContain("sidebar-hidden");
    expect(app().document.activeElement === toggle, "focus back on ≡").toBe(
      true,
    );
    // Ctrl B opens it, and closes it again from inside it.
    await keydown("b", { ctrlKey: true });
    await app().settle();
    expect(app().find("#twr-sidebar").getAttribute("role")).toBe("dialog");
    await keydown("b", { ctrlKey: true });
    await app().settle();
    expect(app().find(".app").className).toContain("sidebar-hidden");
    // Neither Needs you nor the grid nor a per-workspace New thread is in it any more.
    const sidebar = app().find("#twr-sidebar").textContent;
    expect(sidebar).not.toContain("Needs you");
    expect(sidebar).not.toContain("Thread grid");
    expect(app().all('.sidebar [aria-label="New thread"]')).toHaveLength(0);
  });

  it("has one header: workspace, orchestrator, ⌘K and ⋯ with New thread", async () => {
    expect(app().all(".topbar")).toHaveLength(1);
    expect(app().all(".conversation-heading")).toHaveLength(0);
    expect(app().find(".topbar h1").textContent).toBe("Orchestrator");
    expect(
      app().find(".workspace-menu summary").getAttribute("aria-label"),
    ).toBe("Workspace default: switch workspace");
    // New thread is no button of the bar's: the ⋯ menu (and ⌘K) has it.
    expect(
      app()
        .all(".topbar button")
        .filter((b) => b.textContent.includes("New thread"))
        .every((b) => b.closest(".actions-menu-items")),
    ).toBe(true);
    const menu = app().find(
      ".conversation-menu .actions-menu-items",
    ).textContent;
    for (const item of [
      "New thread",
      "Search conversations",
      "Thread grid",
      "Open shell",
      "Show tool calls",
    ])
      expect(menu).toContain(item);
    await app().click(app().find('.topbar [aria-label="Commands"]'));
    expect(app().find("[role=dialog]").textContent).toContain("Thread grid");
  });

  it("counts every workspace's requests on the workspace menu", async () => {
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1" }),
      request({ attn_id: "a2", thread: "hub", reason: "question" }),
    ]);
    const summary = app().find(".workspace-menu summary");
    expect(summary.getAttribute("aria-label")).toBe(
      "Workspace default, 2 waiting on you: switch workspace",
    );
    expect(summary.textContent).toContain("2");
    expect(
      app().find(".workspace-menu .actions-menu-items button", "default")
        .textContent,
    ).toContain("2 waiting on you");
  });

  it("shows the crew: a chip per worker, waiting first, that opens its details", async () => {
    await app().live(
      "default",
      [
        ...views.default,
        thread({ id: "w3", name: "runner", status: "running" }),
      ],
      [request({ attn_id: "a1", thread: "w2" })],
    );
    const chips = app()
      .all(".crew .crew-chip")
      .filter((chip) => !chip.className.includes("crew-more"));
    expect(chips.map((chip) => chip.getAttribute("aria-label"))).toEqual([
      "tester, needs you: permission",
      "runner, working",
      "builder, idle",
    ]);
    expect(app().find(".crew").textContent).not.toContain("orchestrator");
    await app().click(chips[0]);
    expect(app().find("#twr-inspector").getAttribute("aria-label")).toBe(
      "Thread details: tester",
    );
    expect(
      app().find(".crew .crew-chip", "tester").getAttribute("aria-expanded"),
    ).toBe("true");
    // The conversation stays the orchestrator's.
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
    await app().click(app().find(".crew .crew-chip", "tester"));
    expect(app().all("#twr-inspector")).toHaveLength(0);
  });

  it("docks every request in the workspace, not only the open conversation's", async () => {
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1", summary: "Run npm test" }),
      request({
        attn_id: "a2",
        thread: "hub",
        reason: "question",
        summary: "Which branch?",
        options: [],
      }),
    ]);
    await app().talkTo("tester");
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message tester directly",
    );
    const dock = () => app().find(".attention-dock");
    expect(dock().textContent).toContain("1 of 2");
    expect(dock().textContent).toContain("builder");
    expect(dock().textContent).toContain("Run npm test");
    await app().click(
      app().find('.attention-dock [aria-label="Next request"]'),
    );
    expect(dock().textContent).toContain("2 of 2");
    expect(dock().textContent).toContain("Which branch?");
    // Expanded, it is Needs you: every request as a card; Esc folds it back.
    await app().click(app().find(".attention-dock-expand"));
    expect(app().all(".attention-dock.expanded .needs-inbox")).toHaveLength(1);
    expect(app().all(".attention-dock.expanded .attention-card")).toHaveLength(
      2,
    );
    await keydown("Escape");
    await app().settle();
    expect(app().all(".attention-dock.expanded")).toHaveLength(0);
    // Nothing waiting: no dock.
    await app().live("default", views.default, []);
    expect(app().all(".attention-dock")).toHaveLength(0);
  });

  it("tints a worker's header with the way back, and drops the reports list", async () => {
    await app().live(
      "default",
      views.default.map((t) =>
        t.id === "w1"
          ? { ...t, status: "done", last_report: { summary: "Built it" } }
          : t,
      ),
    );
    expect(app().all(".reports")).toHaveLength(0);
    expect(app().document.body.textContent).not.toContain(
      "Latest thread reports",
    );
    await app().talkTo("builder");
    const header = app().find(".topbar");
    expect(header.className).toContain("diving");
    expect(app().find(".topbar h1").textContent).toBe("builder");
    expect(
      app()
        .find('.topbar [aria-label="Back to orchestrator"]')
        .getAttribute("aria-keyshortcuts"),
    ).toBe("Escape");
    await keydown("Escape");
    await app().settle();
    expect(app().find(".topbar").className).not.toContain("diving");
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
  });

  it("keeps the page behind the open drawer inert, all but its scrim", async () => {
    const main = app().find(".main-shell") as any;
    expect(main.inert).toBeFalsy();
    await app().drawer();
    expect(main.inert).toBe(true);
    expect((app().find(".sidebar-backdrop") as any).inert).toBeFalsy();
    expect((app().find("#twr-sidebar") as any).inert).toBeFalsy();
    await app().click(app().find(".sidebar-backdrop"));
    expect(app().find(".app").className).toContain("sidebar-hidden");
    expect(main.inert).toBe(false);
  });

  it("closes the drawer as you go somewhere from it, at any width", async () => {
    // A wide window: the thread whose details are open, its card selected in the drawer.
    expect(window.innerWidth).toBeGreaterThan(800);
    await app().click(app().find(".crew .crew-chip", "builder"));
    await app().drawer();
    const card = app().find(".sidebar .thread-card", "builder");
    expect(card.className).toContain("selected");
    // Enter on it opens its conversation (no click reaches the drawer) and closes it.
    await app().act(async () => {
      press(card, "Enter");
    });
    await app().settle();
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message builder directly",
    );
    expect(app().find(".app").className).toContain("sidebar-hidden");
    // The orchestrator from it, too.
    await app().drawer();
    await app().click(
      app().find("[data-workspace=default] .workspace-orchestrator"),
    );
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
    expect(app().find(".app").className).toContain("sidebar-hidden");
  });

  it("opens Needs you from the ⋯ menu with nothing waiting here, and folds it as you go elsewhere", async () => {
    const needsYou = () =>
      app().find(".conversation-menu .actions-menu-items button", "Needs you");
    // No request here: no dock to expand, but the menu opens Needs you all the same.
    expect(app().all(".attention-dock")).toHaveLength(0);
    await app().click(needsYou());
    expect(app().all(".attention-dock.expanded .needs-inbox")).toHaveLength(1);
    expect(needsYou().getAttribute("aria-pressed")).toBe("true");
    await app().click(needsYou());
    expect(app().all(".attention-dock.expanded")).toHaveLength(0);
    // Open over a worker's conversation: back to the orchestrator folds it.
    await app().talkTo("builder");
    await app().click(needsYou());
    expect(app().all(".attention-dock.expanded")).toHaveLength(1);
    await app().click(
      app().find('.topbar [aria-label="Back to orchestrator"]'),
    );
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
    expect(app().all(".attention-dock.expanded")).toHaveLength(0);
    // Opening again the worker already open folds it.
    await app().talkTo("builder");
    await app().click(needsYou());
    await app().talkTo("builder");
    expect(app().all(".attention-dock.expanded")).toHaveLength(0);
    // So does the sidebar's Orchestrator, and a switch to another workspace.
    await app().click(needsYou());
    await app().drawer();
    await app().click(
      app().find("[data-workspace=default] .workspace-orchestrator"),
    );
    expect(app().all(".attention-dock.expanded")).toHaveLength(0);
    await app().click(needsYou());
    await app().switchTo("other");
    expect(app().all(".attention-dock.expanded")).toHaveLength(0);
  });

  it("names the page a worker's way back goes to", async () => {
    await app().talkTo("builder");
    expect(
      app().all('.topbar [aria-label="Back to orchestrator"]'),
    ).toHaveLength(1);
    // The grid, opened over the worker's conversation, goes back to it.
    await app().click(
      app().find(
        ".conversation-menu .actions-menu-items button",
        "Thread grid",
      ),
    );
    const back = app().find('.topbar [aria-label="Back to builder"]');
    expect(back.textContent).toContain("builder");
    await app().click(back);
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message builder directly",
    );
  });

  it("keeps one header menu open at a time, and closes them as the drawer opens", async () => {
    const workspaceMenu = app().find(".workspace-menu");
    const moreMenu = app().find(".conversation-menu");
    workspaceMenu.setAttribute("open", "");
    // A press in the other menu closes the first.
    await app().act(async () => {
      moreMenu
        .querySelector("summary")!
        .dispatchEvent(new FakeEvent("pointerdown", { bubbles: true }));
    });
    expect(workspaceMenu.hasAttribute("open")).toBe(false);
    // Esc closes every one open.
    workspaceMenu.setAttribute("open", "");
    moreMenu.setAttribute("open", "");
    await keydown("Escape");
    expect(workspaceMenu.hasAttribute("open")).toBe(false);
    expect(moreMenu.hasAttribute("open")).toBe(false);
    // Ctrl B opens the drawer over the page: a menu open on it closes.
    moreMenu.setAttribute("open", "");
    await keydown("b", { ctrlKey: true });
    await app().settle();
    expect(app().find("#twr-sidebar").getAttribute("role")).toBe("dialog");
    expect(moreMenu.hasAttribute("open")).toBe(false);
  });

  it("points to requests waiting in other workspaces and hubs from the header", async () => {
    await mounted.unmount();
    mounted = await mount({
      inboxSources: [
        {
          hubId: "composer-test",
          hubName: "Test hub",
          workspace: "other",
          threads: views.other,
          attention: [request({ attn_id: "x1", thread: "hub" })] as any,
        },
        {
          hubId: "laptop",
          hubName: "Laptop",
          workspace: "default",
          threads: [],
          attention: [
            request({ attn_id: "y1", thread: "hub" }),
            request({ attn_id: "y2", thread: "hub" }),
          ] as any,
        },
      ],
    });
    expect(app().all(".topbar-needs-you")).toHaveLength(0);
    // The desktop's beat reads every workspace's requests.
    await app().act(async () =>
      app().host.emit({ type: "inbox-poll" } as DesktopEvent),
    );
    await app().settle();
    const button = app().find(".topbar-needs-you");
    expect(button.getAttribute("aria-label")).toBe(
      "Needs you: 3 waiting in other workspaces and hubs",
    );
    await app().click(button);
    expect(app().all(".attention-dock.expanded .needs-inbox")).toHaveLength(1);
    expect(app().all(".topbar-needs-you")).toHaveLength(0);
  });

  it("reads the other workspaces while a foldable's left pane shows the sidebar", async () => {
    await mounted.unmount();
    mounted = await mount({ mobile: true, fold: "vertical" });
    // Never opened as a drawer, yet on screen: it keeps every workspace current.
    expect(app().find(".app").className).toContain("sidebar-hidden");
    expect(app().host.inboxReads).toBeGreaterThan(0);
    expect(app().find("#twr-sidebar").getAttribute("role")).toBeNull();
  });

  it("opens a phone's Needs you from the header's badge, as the dock's expanded view", async () => {
    await mounted.unmount();
    mounted = await mount({ phone: true });
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1" }),
    ]);
    const badge = () => app().find(".topbar-badge");
    expect(badge().getAttribute("aria-label")).toBe("Needs you: 1 waiting");
    expect(badge().getAttribute("aria-pressed")).toBe("false");
    await app().click(badge());
    expect(badge().getAttribute("aria-pressed")).toBe("true");
    expect(app().all(".attention-dock.expanded .needs-inbox")).toHaveLength(1);
    await app().click(badge());
    expect(app().all(".attention-dock.expanded")).toHaveLength(0);
    expect(app().all(".attention-dock")).toHaveLength(1);
  });
});

describe("the worker drawer", () => {
  const at = "2026-11-17T12:00:00Z";
  const transcripts: Record<string, Json[]> = {
    // The orchestrator's conversation: a hub update about tester, in tester's box.
    orch: [
      {
        id: "o1",
        thread: "orch",
        seq: 3,
        turn: 1,
        ts: at,
        kind: "conversation.update",
        data: { about_thread: "w2", text: "tester finished the suite" },
      },
    ],
    w1: [
      {
        id: "b1",
        thread: "w1",
        seq: 5,
        turn: 1,
        ts: at,
        kind: "turn.started",
        data: {
          from: "user",
          prompt:
            "Match this layout\nUploaded file: mock.png\n/w/.twr-uploads/u1/mock.png",
        },
      },
    ],
    w2: [
      {
        id: "t1",
        thread: "w2",
        seq: 5,
        turn: 1,
        ts: at,
        kind: "turn.started",
        data: { from: "orchestrator", prompt: "Run the suite" },
      },
      {
        id: "t2",
        thread: "w2",
        seq: 6,
        turn: 1,
        ts: at,
        kind: "agent.text",
        data: { text: "All 12 tests pass." },
      },
    ],
  };
  beforeEach(async () => {
    vi.resetModules();
    mounted = await mount({
      rpc: (method, params) =>
        method === "thread.transcript"
          ? Promise.resolve({
              events: (transcripts[params.thread] || []).filter(
                (event) => event.seq > (params.since_seq ?? -1),
              ),
              turn: 1,
              more: false,
              next: 10,
            })
          : undefined,
    });
  });
  afterEach(async () => {
    await mounted.unmount();
  });
  const drawer = () => app().find("#twr-inspector");
  const escape = (from: FakeElement) =>
    app().act(async () => void press(from, "Escape"));

  it("opens from a crew chip on what the worker says, and gives focus back to the chip", async () => {
    const chip = app().find(".crew .crew-chip", "tester");
    await app().click(chip);
    expect(drawer().getAttribute("aria-label")).toBe("Thread details: tester");
    // Its header: name, state, ⤢ and ✕.
    expect(app().find("#twr-inspector h2").textContent).toBe("tester");
    expect(app().find("#twr-inspector .worker-status").textContent).toMatch(
      /idle/,
    );
    app().find(
      '#twr-inspector [aria-label="Open tester\'s whole conversation"]',
    );
    // On the transcript, its live tail, focused.
    const tabs = app().all('#twr-inspector [role="tab"]');
    expect(tabs.map((tab) => tab.textContent)).toEqual([
      "Transcript",
      "Details & loops",
    ]);
    expect(tabs[0].getAttribute("aria-selected")).toBe("true");
    expect(app().document.activeElement === tabs[0], "focus on the tab").toBe(
      true,
    );
    const tail = app().find("#twr-inspector .worker-tail").textContent;
    expect(tail).toContain("Run the suite");
    expect(tail).toContain("All 12 tests pass.");
    // Esc closes it, and focus is back on the chip.
    await escape(tabs[0]);
    await app().settle();
    expect(app().all("#twr-inspector")).toHaveLength(0);
    expect(
      app().document.activeElement === app().find(".crew .crew-chip", "tester"),
      "focus back on the chip",
    ).toBe(true);
    // ✕ does the same.
    await app().click(app().find(".crew .crew-chip", "tester"));
    await app().click(
      app().find('#twr-inspector [aria-label="Close thread details"]'),
    );
    expect(app().all("#twr-inspector")).toHaveLength(0);
    expect(
      app().document.activeElement === app().find(".crew .crew-chip", "tester"),
      "focus back on the chip after ✕",
    ).toBe(true);
  });

  it("keeps double clicks in preview until Talk to this thread is chosen", async () => {
    const chip = () => app().find(".crew .crew-chip", "tester");
    const doubleClick = async () => {
      // As a browser sends it: two clicks, counted, then the double click.
      await app().click(chip(), { detail: 1 });
      const drawers = app().all("#twr-inspector").length;
      // Its second click leaves the drawer as the first left it.
      await app().click(chip(), { detail: 2 });
      expect(app().all("#twr-inspector")).toHaveLength(drawers);
      await app().act(async () => {
        chip().dispatchEvent(
          new FakeEvent("dblclick", {
            bubbles: true,
            cancelable: true,
            button: 0,
            detail: 2,
          }),
        );
      });
      await app().settle();
    };
    await doubleClick();
    expect(app().all("#twr-inspector")).toHaveLength(1);
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
    await app().click(app().find('#twr-inspector [role="tab"]', "Details"));
    await app().click(
      app().find("#twr-inspector button", "Talk to this thread"),
    );
    expect(app().all("#twr-inspector")).toHaveLength(0);
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message tester directly",
    );
    expect(chip().getAttribute("aria-current")).toBe("location");
  });

  it("keeps a double click on a preview sheet from redirecting the composer", async () => {
    await mounted.unmount();
    vi.resetModules();
    mounted = await mount({ phone: true });
    const chip = () => app().find(".crew .crew-chip", "tester");
    // Its first click opens the sheet, and the scrim now lies over the chip: the second
    // click and the double click land on the scrim.
    await app().click(chip(), { detail: 1 });
    expect(drawer().getAttribute("data-sheet")).toBe("true");
    const scrim = () => app().find(".worker-drawer-scrim");
    await app().click(scrim(), { detail: 2 });
    expect(app().all("#twr-inspector")).toHaveLength(1);
    await app().act(async () => {
      scrim().dispatchEvent(
        new FakeEvent("dblclick", {
          bubbles: true,
          cancelable: true,
          button: 0,
          detail: 2,
        }),
      );
    });
    await app().settle();
    expect(app().all("#twr-inspector")).toHaveLength(1);
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
    await app().click(scrim(), { detail: 1 });
    expect(app().all("#twr-inspector")).toHaveLength(0);
  });

  it("resizes from its edge's keys, saves the width, and resets it on a double click", async () => {
    await app().click(app().find(".crew .crew-chip", "tester"));
    const edge = () =>
      app().find('#twr-inspector [role="separator"]') as FakeElement;
    expect(edge().getAttribute("aria-label")).toBe("Resize thread panel");
    const saved = () =>
      JSON.parse(localStorage.getItem("twr.layout.v1") || "{}").inspector;
    const key = (name: string, init: Record<string, any> = {}) =>
      app().act(async () => void press(edge(), name, init));
    // This stand-in DOM lays nothing out: each step starts from the drawn 320 px.
    await key("ArrowLeft");
    expect(saved()).toBe(330);
    await key("ArrowLeft", { shiftKey: true });
    expect(saved()).toBe(370);
    await key("Home");
    expect(saved()).toBe(280);
    // A 1200 px window: as wide as leaves the conversation 360 px.
    await key("End");
    expect(saved()).toBe(1200 - 360);
    expect(edge().getAttribute("aria-valuemax")).toBe(String(1200 - 360));
    await app().act(async () => {
      edge().dispatchEvent(
        new FakeEvent("dblclick", { bubbles: true, cancelable: true }),
      );
    });
    expect(saved()).toBe(320);
  });

  it("names the files a prompt carries in the transcript, never their paths", async () => {
    await app().click(app().find(".crew .crew-chip", "builder"));
    const prompt = app().find("#twr-inspector .worker-tail-prompt");
    expect(prompt.textContent).toContain("Match this layout");
    expect(prompt.textContent).toContain("mock.png");
    expect(prompt.textContent).not.toContain(".twr-uploads");
    expect(prompt.textContent).not.toContain("Uploaded file:");
  });

  it("switches to Details & loops, and sends a direct message as the composer does", async () => {
    await app().click(app().find(".crew .crew-chip", "tester"));
    await app().click(app().find('#twr-inspector [role="tab"]', "Details"));
    expect(
      app()
        .find('#twr-inspector [role="tab"]', "Details")
        .getAttribute("aria-selected"),
    ).toBe("true");
    expect(app().all("#twr-inspector .worker-tail")).toHaveLength(0);
    await app().click(app().find('#twr-inspector [role="tab"]', "Transcript"));
    expect(app().all("#twr-inspector textarea")).toHaveLength(0);
    await app().click(app().find("#twr-inspector button", "Open full"));
    const reply = app().box();
    await app().act(async () => typeInto(reply, "Run it again"));
    await app().act(async () => void press(reply, "Enter"));
    await app().settle();
    expect(app().host.sent).toContainEqual({
      method: "thread.send",
      params: expect.objectContaining({ thread: "w2", prompt: "Run it again" }),
    });
    expect(reply.value).toBe("");
    await app().press("Escape");
    expect(app().box().value).toBe("");
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
  });
});

describe("reading aloud away from the conversation", () => {
  afterEach(async () => {
    await mounted.unmount();
  });

  it("puts a speaker-only computer's read-aloud control in the message box, with no push to talk", async () => {
    vi.resetModules();
    mounted = await mount({ speaker: true });
    await app().settle();
    expect(app().all("form.composer .voice-dock.in-composer")).toHaveLength(1);
    expect(
      app().all(
        'form.composer .composer-voice-tools [aria-label="Automatically read orchestrator replies aloud on this computer"]',
      ),
    ).toHaveLength(1);
    // Nothing to listen with: no orb beside Send, no hands-free.
    expect(app().all(".voice-orb")).toHaveLength(0);
    expect(app().all("[data-voice-push]")).toHaveLength(0);
    expect(app().all("[data-voice-hands-free]")).toHaveLength(0);
  });

  it("offers Quiet in the header while this computer reads, on a page without the dock", async () => {
    vi.resetModules();
    mounted = await mount({ speaker: true });
    const ops: string[] = [];
    const host = app().host as any;
    const real = host.voiceSpeaker;
    host.voiceSpeaker = async (op: string) => {
      ops.push(op);
      return real(op);
    };
    const speaking = (playing: boolean) =>
      app().act(async () =>
        app().host.emit({
          type: "voice-speaker",
          speaker: {
            running: true,
            active: true,
            device: "computer",
            name: "desktop",
            playing,
            paused: false,
            queued: 0,
          },
        } as DesktopEvent),
      );
    // In the conversation, the dock is Quiet: nothing in the header.
    await speaking(true);
    await app().settle();
    expect(
      app().all("form.composer .voice-dock-status button.voice-quiet"),
    ).toHaveLength(1);
    expect(app().all(".topbar .speaking-indicator")).toHaveLength(0);
    // The grid: no dock, and the reading goes on: Quiet is in the header.
    const grid = () =>
      app().click(
        app().find(
          ".conversation-menu .actions-menu-items button",
          "Thread grid",
        ),
      );
    await grid();
    await app().settle();
    expect(app().all(".thread-grid")).toHaveLength(1);
    expect(app().all(".voice-dock")).toHaveLength(0);
    expect(
      app()
        .find(".topbar .speaking-indicator")
        .querySelector("svg.lucide-square"),
    ).toBeTruthy();
    await app().click(app().find(".topbar .speaking-indicator"));
    expect(ops).toContain("silence");
    await speaking(false);
    await app().settle();
    expect(app().all(".topbar .speaking-indicator")).toHaveLength(0);
    // Back in the conversation, the dock knows it stopped (and knew it read before).
    await grid();
    await app().settle();
    expect(app().find(".voice-dock").getAttribute("data-state")).not.toBe(
      "speaking",
    );
  });
});

describe("the worker drawer, at its edges", () => {
  const at = "2026-11-17T12:00:00Z";
  const turn = [
    {
      id: "t1",
      thread: "w2",
      seq: 5,
      turn: 1,
      ts: at,
      kind: "turn.started",
      data: { from: "orchestrator", prompt: "Run the suite" },
    },
    {
      id: "t2",
      thread: "w2",
      seq: 6,
      turn: 1,
      ts: at,
      kind: "agent.text",
      data: { text: "All 12 tests pass.", final: true },
    },
  ];
  /** What a test answers before the drawer's defaults: `undefined` falls through. */
  let answer: ((method: string, params: Json) => unknown) | undefined;
  /** Every call the app made, in order. */
  let calls: { method: string; params: Json }[] = [];
  const start = async (options: Parameters<typeof mount>[0] = {}) => {
    vi.resetModules();
    calls = [];
    mounted = await mount({
      ...options,
      rpc: (method, params) => {
        calls.push({ method, params });
        const own = answer?.(method, params);
        if (own !== undefined) return Promise.resolve(own as Json);
        if (method === "thread.transcript")
          return Promise.resolve({
            events: params.thread === "w2" ? turn : [],
            turn: 1,
            more: false,
            next: params.thread === "w2" ? 6 : 0,
          });
        if (method === "thread.events")
          return Promise.resolve({
            events: [],
            more: false,
            next: params.since_seq,
          });
        return undefined;
      },
    });
  };
  afterEach(async () => {
    answer = undefined;
    await mounted.unmount();
  });
  const drawer = () => app().find("#twr-inspector");
  const open = (name = "tester") =>
    app().click(app().find(".crew .crew-chip", name));
  const reply = () => app().box();
  const messageWorker = async () => {
    await open();
    expect(app().all("#twr-inspector textarea")).toHaveLength(0);
    await app().click(app().find("#twr-inspector button", "Open full"));
  };
  const write = async (text: string) => {
    await app().act(async () => typeInto(reply(), text));
  };
  const enter = async (init: Record<string, unknown> = {}) => {
    await app().act(async () => void press(reply(), "Enter", init));
    await app().settle();
  };
  const sends = () => calls.filter((c) => c.method === "thread.send");
  const of = (method: string) => calls.filter((c) => c.method === method);

  it("preserves attachments when previewing and returning to the worker", async () => {
    await start({ uploads: true });
    await app().talkTo("tester");
    const input = app().find(".attachment-button input") as FakeElement & {
      files: unknown[];
    };
    input.files = [
      {
        name: "notes.txt",
        size: 5,
        type: "text/plain",
        slice: () => ({ text: async () => "hello" }),
      },
    ];
    await app().act(async () => {
      input.dispatchEvent(new FakeEvent("change", { bubbles: true }));
    });
    await app().wait(50);
    // Back to the orchestrator, then tester's drawer.
    await app().press("Escape");
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
    await messageWorker();
    expect(sends()).toEqual([]);
    expect(
      app()
        .all(".composer-attachments li")
        .map((li) => li.textContent)
        .join(),
    ).toContain("notes.txt");
  });

  it("preview never redirects a draft or executes its commands", async () => {
    await start();
    await write("!echo example");
    await open();
    expect(app().all("#twr-inspector textarea")).toHaveLength(0);
    expect(of("shell.run")).toEqual([]);
    expect(sends()).toEqual([]);
    expect(reply().value).toBe("!echo example");
  });

  it("sends on Enter as the message box does: not while an input method composes", async () => {
    await start();
    await messageWorker();
    await write("Run it again");
    await enter({ keyCode: 229 });
    expect(sends()).toEqual([]);
    await enter({ shiftKey: true });
    expect(sends()).toEqual([]);
    await enter();
    expect(sends()).toHaveLength(1);
  });

  it("makes a new line of Enter on a phone, as the message box does", async () => {
    await start({ mobile: true });
    await messageWorker();
    await write("Run it again");
    await enter();
    expect(sends()).toEqual([]);
    expect(reply().value).toBe("Run it again");
  });

  it("previews queued replies and takes them back only in the worker conversation", async () => {
    await start();
    answer = (method, params) => {
      if (method !== "thread.send") return undefined;
      app().host.queues.w2 = [{ ref: 7, prompt: params.prompt, mine: true }];
      return { thread: "w2", queued: 7, ref: 7, turn: null, pending: 1 };
    };
    await messageWorker();
    await write("Run it again");
    await enter();
    expect(reply().value).toBe("");
    await app().press("Escape");
    await open();
    const queue = app().find("#twr-inspector .queue");
    expect(queue.textContent).toContain("Run it again");
    expect(app().all("#twr-inspector .queue button")).toHaveLength(0);
    expect(app().box().value).toBe("");
    await app().click(app().find("#twr-inspector button", "Open full"));
    await app().settle();
    await app().click(app().find(".queue button", "Take back"));
    expect(of("message.withdraw").at(-1)!.params).toEqual({
      thread: "w2",
      ref: 7,
    });
    expect(reply().value).toBe("Run it again");
  });

  it("reads on past what it read, the text as it is written, and at once when the worker starts", async () => {
    await start();
    const pages: Json[] = [
      {
        events: [
          {
            id: "d1",
            thread: "w2",
            seq: 9,
            turn: 2,
            ts: at,
            kind: "agent.text",
            data: { text: "Rerunning ", delta: true },
          },
        ],
        more: true,
        next: 9,
      },
      {
        events: [
          {
            id: "d2",
            thread: "w2",
            seq: 11,
            turn: 2,
            ts: at,
            kind: "agent.text",
            data: { text: "the suite", delta: true },
          },
        ],
        more: false,
        next: 11,
      },
    ];
    answer = (method) =>
      method === "thread.events" ? pages.shift() : undefined;
    await open();
    expect(drawer().textContent).toContain("All 12 tests pass.");
    expect(of("thread.events")).toEqual([]);
    // It starts working: read now, not ten seconds later; a page with more after it is
    // followed at once.
    await app().live(
      "default",
      views.default.map((t) =>
        t.id === "w2" ? { ...t, status: "running" } : { ...t },
      ),
    );
    expect(of("thread.events").map((c) => c.params.since_seq)).toEqual([6, 9]);
    expect(app().find("#twr-inspector .worker-tail").textContent).toContain(
      "Rerunning the suite",
    );
  });

  it("tries a failed first read again, never from the thread's first turn", async () => {
    await start();
    let failures = 1;
    answer = (method) => {
      if (method === "thread.transcript" && failures > 0) {
        failures--;
        return Promise.reject(new Error("hub busy"));
      }
      return undefined;
    };
    await open();
    expect(app().find("#twr-inspector .worker-tail").textContent).toContain(
      "hub busy",
    );
    await app().wait(1600);
    expect(app().find("#twr-inspector .worker-tail").textContent).toContain(
      "All 12 tests pass.",
    );
    expect(of("thread.events")).toEqual([]);
    expect(
      of("thread.transcript").filter((c) => c.params.since_seq === 0),
    ).toEqual([]);
  });

  it("reads nothing while the page is hidden, and reads at once as it shows", async () => {
    await start();
    await open();
    app().document.hidden = true;
    await app().live(
      "default",
      views.default.map((t) =>
        t.id === "w2" ? { ...t, status: "running" } : { ...t },
      ),
    );
    expect(of("thread.events")).toEqual([]);
    app().document.hidden = false;
    await app().act(async () => {
      app().document.dispatchEvent(new FakeEvent("visibilitychange"));
    });
    await app().settle();
    expect(of("thread.events")).toHaveLength(1);
  });

  it("gives focus back to what opened it on Esc from outside the drawer too", async () => {
    await start();
    await open();
    // Focus in the orchestrator's message box, beside the open drawer.
    app().box().focus();
    await app().press("Escape");
    expect(app().all("#twr-inspector")).toHaveLength(0);
    expect(
      app().document.activeElement === app().find(".crew .crew-chip", "tester"),
      "focus back on the chip",
    ).toBe(true);
  });

  it("lands focus on its close button when it has no tabs (the worker's own conversation)", async () => {
    await start();
    await app().talkTo("tester");
    await app().click(app().find('[aria-label="Show thread details"]'));
    expect(app().all('#twr-inspector [role="tab"]')).toHaveLength(0);
    expect(
      app().document.activeElement ===
        app().find('#twr-inspector [aria-label="Close thread details"]'),
      "focus on ✕",
    ).toBe(true);
  });
});

describe("thread navigation", () => {
  beforeEach(async () => {
    vi.resetModules();
    mounted = await mount();
  });
  afterEach(async () => {
    await mounted.unmount();
  });

  it("opens a sidebar conversation on one click and toggles its details without changing the draft", async () => {
    expect(app().all('[aria-label="Show thread details"]')).toHaveLength(0);
    await app().talkTo("builder");
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message builder directly",
    );
    expect(app().all("#twr-inspector")).toHaveLength(0);
    expect(
      app()
        .find(".sidebar .thread-card", "builder")
        .getAttribute("aria-current"),
    ).toBe("location");
    await app().type("keep these words");
    const toggle = app().find('[aria-label="Show thread details"]');
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(toggle.getAttribute("aria-controls")).toBe("twr-inspector");
    await app().click(toggle);
    expect(app().find("#twr-inspector").getAttribute("aria-label")).toBe(
      "Thread details: builder",
    );
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    await app().click(app().find('[aria-label="Hide thread details"]'));
    expect(app().all("#twr-inspector")).toHaveLength(0);
    expect(app().box().value).toBe("keep these words");
    await app().click(toggle);
    await app().click(app().find('[aria-label="Close thread details"]'));
    expect(app().document.activeElement).toBe(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await app().click(toggle);
    await app().talkTo("tester");
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message tester directly",
    );
    expect(app().all("#twr-inspector")).toHaveLength(0);
    await app().click(app().find('[aria-label="Show thread details"]'));
    expect(app().find("#twr-inspector").getAttribute("aria-label")).toBe(
      "Thread details: tester",
    );
  });

  it("opens a conversation from the Threads grid on one click", async () => {
    // The grid is the ⋯ menu's (and ⌘G's and the palette's), not the sidebar's any more.
    await app().click(
      app().find(
        ".conversation-menu .actions-menu-items button",
        "Thread grid",
      ),
    );
    await app().click(app().find(".thread-grid .thread-card", "builder"));
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message builder directly",
    );
    expect(app().all(".thread-grid")).toHaveLength(0);
    expect(app().all("#twr-inspector")).toHaveLength(0);
  });

  it("keeps loop chip clicks on loop progress without changing the conversation", async () => {
    await app().live(
      "default",
      views.default.map((t) =>
        t.id === "w1" ? { ...t, loop_line: "Round 1" } : t,
      ),
    );
    await app().drawer();
    await app().click(app().find(".sidebar .loop-chip"));
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
    expect(app().find("#twr-inspector").getAttribute("aria-label")).toBe(
      "Thread details: builder",
    );
    await app().talkTo("tester");
    await app().drawer();
    await app().click(app().find(".sidebar .loop-chip"));
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message tester directly",
    );
    await app().click(app().find('[aria-label="Show thread details"]'));
    expect(app().find("#twr-inspector").getAttribute("aria-label")).toBe(
      "Thread details: tester",
    );
  });

  it("opens another workspace's thread conversation with one click", async () => {
    await mounted.unmount();
    const remote = thread({ id: "remote", name: "remote-builder" });
    mounted = await mount({
      inboxSources: [
        {
          hubId: "composer-test",
          hubName: "Test hub",
          workspace: "other",
          threads: [remote],
          attention: [],
        },
      ],
    });
    // The drawer reads the other workspaces as it opens.
    await app().drawer();
    await app().click(
      app().find("[data-workspace=other] .workspace-thread", "remote-builder"),
    );
    await app().live("other", [...views.other, remote]);
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message remote-builder directly",
    );
    expect(app().all("#twr-inspector")).toHaveLength(0);
  });

  it("preserves mobile's details-first navigation and Enter to talk", async () => {
    await mounted.unmount();
    mounted = await mount({ mobile: true });
    await app().drawer();
    await app().click(app().find(".sidebar .thread-card", "builder"));
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
    expect(app().find("#twr-inspector").getAttribute("aria-label")).toBe(
      "Thread details: builder",
    );
    const card = app().find(".sidebar .thread-card", "builder");
    expect(card.getAttribute("aria-describedby")).toBe("twr-thread-open-hint");
    await app().act(async () => {
      press(card, "Enter");
    });
    await app().settle();
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message builder directly",
    );
    expect(app().all('[aria-label="Show thread details"]')).toHaveLength(0);
  });
});

describe("the message box", () => {
  beforeEach(async () => {
    vi.resetModules();
    renders.app = 0;
    renders.conversation = 0;
    mounted = await mount();
  });
  afterEach(async () => {
    await mounted.unmount();
  });

  it("types without re-rendering the rest of the app", async () => {
    const box = app().box();
    expect(box.disabled).toBe(false);
    expect(renders.conversation).toBeGreaterThan(0);
    // The first character turns the empty box into a draft: App renders for that, to stop
    // asking for a reply suggestion (and once more as that clears the suggestion, which
    // React renders before it sees the state is unchanged).
    const before = renders.app;
    await app().type("h");
    expect(renders.app - before).toBeLessThanOrEqual(2);
    const app0 = renders.app;
    const conversation0 = renders.conversation;
    const text = "ello, orchestrator: please build the thing";
    await app().type(text);
    expect(box.value).toBe("h" + text);
    expect(renders.app - app0).toBe(0);
    expect(renders.conversation - conversation0).toBe(0);
    // `/` and `@` suggestions are the composer's own: still no App render.
    await app().type(" @bu");
    expect(app().find("#twr-mentions").textContent).toContain("@builder");
    expect(renders.app - app0).toBe(0);
  });

  it("redraws only the worker boxes, not the conversation, as a worker's status changes", async () => {
    await app().settle();
    const before = renders.conversation;
    const worked = (status: string, at: string) =>
      views.default.map((t) =>
        t.id === "w1" ? { ...t, status, worked_at: at } : { ...t },
      );
    await app().live("default", worked("running", "2026-11-17T12:00:00Z"));
    await app().live("default", worked("idle", "2026-11-17T12:01:00Z"));
    expect(renders.conversation - before).toBe(0);
    // A rename is drawn: the conversation takes it.
    await app().live(
      "default",
      views.default.map((t) =>
        t.id === "w1" ? { ...t, name: "maker" } : { ...t },
      ),
    );
    expect(renders.conversation - before).toBeGreaterThan(0);
  });

  it("keeps a draft for each thread when you switch between them", async () => {
    await app().type("for the orchestrator");
    await app().talkTo("builder");
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message builder directly",
    );
    expect(app().box().value).toBe("");
    await app().type("for the builder");
    await app().talkTo("tester");
    expect(app().box().value).toBe("");
    await app().click(app().find('[aria-label="Back to orchestrator"]'));
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
    expect(app().box().value).toBe("for the orchestrator");
    await app().talkTo("builder");
    expect(app().box().value).toBe("for the builder");
  });

  it("keeps each workspace's draft when you switch workspaces", async () => {
    await app().type("PRESERVE_DURING_SWITCH");
    await app().switchTo("other");
    expect(app().box().value).toBe("");
    await app().type("in the other workspace");
    await app().switchTo("default");
    expect(app().box().value).toBe("PRESERVE_DURING_SWITCH");
    await app().switchTo("other");
    expect(app().box().value).toBe("in the other workspace");
  });

  it("keeps one of each header and voice dock control across workspace switches", async () => {
    await mounted.unmount();
    mounted = await mount({ speaker: true });
    // Live reading's switch is in the voice dock's tools in the message box, Usage limits in
    // the header.
    const count = (label: string) =>
      app().all(
        `.topbar-actions [aria-label="${label}"], .composer-voice-tools [aria-label="${label}"], .voice-dock [aria-label="${label}"]`,
      ).length;
    const readAloud =
      "Automatically read orchestrator replies aloud on this computer";
    const before = [count(readAloud), count("Usage limits")];
    await app().switchTo("other");
    await app().switchTo("default");
    await app().switchTo("other");
    expect([count(readAloud), count("Usage limits")]).toEqual(before);
    expect(before).toEqual([1, 1]);
  });

  it("closes the /usage panel when you switch workspaces", async () => {
    await app().type("/usage");
    await app().press("Enter");
    expect(app().all(".usage-panel")).toHaveLength(1);
    await app().switchTo("other");
    expect(app().all(".usage-panel")).toHaveLength(0);
  });

  it("clears only the sent destination's draft", async () => {
    await app().talkTo("builder");
    await app().type("kept for the builder");
    await app().click(app().find('[aria-label="Back to orchestrator"]'));
    await app().type("Build the login page");
    await app().press("Enter");
    expect(app().host.sent).toEqual([
      {
        method: "say",
        params: expect.objectContaining({
          message: "Build the login page",
          to: "orchestrator",
          suggested: false,
        }),
      },
    ]);
    expect(app().box().value).toBe("");
    await app().talkTo("builder");
    expect(app().box().value).toBe("kept for the builder");
    await app().press("Enter");
    expect(app().host.sent[1]).toEqual({
      method: "thread.send",
      params: { thread: "w1", prompt: "kept for the builder" },
    });
    expect(app().box().value).toBe("");
  });

  it("puts a message taken back from the queue into the box", async () => {
    app().host.queues.w1 = [{ ref: 7, prompt: "queued words", mine: true }];
    await app().talkTo("builder");
    await app().type("already here");
    await app().click(app().find(".queued-message button", "Take back"));
    expect(app().box().value).toBe("already here\n\nqueued words");
  });

  it("saves the drafts on this device after typing stops", async () => {
    await app().type("save me");
    await app().act(() => new Promise((r) => setTimeout(r, 450)));
    await app().settle();
    const saved = [...app().host.secure.values()].join("\n");
    expect(saved).toContain("save me");
    expect(saved).toContain("default:orchestrator");
  });
});

/* Every other reader and writer of a draft, as it behaved while App held the drafts in its
 * own state: each of these passes on the code before the composer moved out too. */
describe("the message box, at its edges", () => {
  afterEach(async () => {
    await mounted.unmount();
  });
  const start = async (options?: Parameters<typeof mount>[0]) => {
    vi.resetModules();
    mounted = await mount(options);
  };
  /** The drafts saved on the device. */
  const saved = (): Record<string, string> | undefined => {
    const raw = app().host.secure.get("offline-pending:composer-test");
    return raw ? JSON.parse(raw).drafts : undefined;
  };
  /** A hub that suggests a reply to the orchestrator's finished turn. */
  const suggesting = {
    settings: {
      tui: { suggest: true, suggest_model: { "claude-code": "haiku" } },
    },
    events: [
      {
        seq: 1,
        id: "1",
        kind: "turn.started",
        turn: 1,
        data: { from: "user" },
      },
      { seq: 2, id: "2", kind: "turn.ended", turn: 1, data: { result: "ok" } },
    ],
    local: {
      "twr.assistance.notice": JSON.stringify({ "claude-code": "haiku" }),
    },
    rpc: (method: string) =>
      method === "suggest.next"
        ? Promise.resolve({ suggestion: "Run the tests" })
        : undefined,
  };
  /** Waits for the suggestion to show, and for as long as Tab needs it shown. */
  const suggested = async () => {
    for (let i = 0; i < 40; i++) {
      if (app().box().getAttribute("placeholder") === "Run the tests") break;
      await app().wait(100);
    }
    expect(app().box().getAttribute("placeholder")).toBe("Run the tests");
    await app().wait(SUGGEST_SETTLE_MS + 50);
  };

  it("takes the suggestion with Tab and says it was sent as suggested", async () => {
    await start(suggesting);
    await suggested();
    await app().press("Tab");
    expect(app().box().value).toBe("Run the tests");
    await app().press("Enter");
    expect(app().host.sent[0].params).toMatchObject({
      message: "Run the tests",
      suggested: true,
    });
    expect(app().box().value).toBe("");
  });

  it("takes a suggestion that starts with / as a message, escaped", async () => {
    await start({
      ...suggesting,
      rpc: (method: string) =>
        method === "suggest.next"
          ? Promise.resolve({ suggestion: "/usage is what I'd check" })
          : undefined,
    });
    for (let i = 0; i < 40; i++) {
      if (app().box().getAttribute("placeholder")?.startsWith("/usage")) break;
      await app().wait(100);
    }
    await app().wait(SUGGEST_SETTLE_MS + 50);
    await app().press("Tab");
    expect(app().box().value).toBe("//usage is what I'd check");
    await app().press("Enter");
    expect(app().all(".usage-panel")).toHaveLength(0);
    expect(app().host.sent[0].params).toMatchObject({
      message: "/usage is what I'd check",
      suggested: true,
    });
  });

  it("forgets a taken suggestion once it is edited, even back to the same words", async () => {
    await start(suggesting);
    await suggested();
    await app().press("ArrowRight");
    expect(app().box().value).toBe("Run the tests");
    await app().type("!");
    await app().replace("Run the tests");
    await app().press("Enter");
    expect(app().host.sent[0].params.suggested).toBe(false);
  });

  it("shows the suggestion again when the box is emptied", async () => {
    await start(suggesting);
    await suggested();
    await app().type("x");
    expect(app().box().getAttribute("placeholder")).not.toBe("Run the tests");
    await app().replace("");
    await suggested();
  });

  it("runs a command picked with the arrows, and clears the box", async () => {
    await start();
    await app().type("/jo");
    expect(app().find("#twr-slash-suggestions").textContent).toContain("/jobs");
    await app().press("ArrowDown");
    expect(app().box().getAttribute("aria-activedescendant")).toBe(
      "twr-slash-0",
    );
    await app().press("Enter");
    expect(app().all(".composer textarea")).toHaveLength(0);
    await app().switchTo("default");
    expect(app().box().value).toBe("");
  });

  it("keeps the command list closed with Escape while another section shows", async () => {
    await start();
    await app().type("/");
    expect(app().all("#twr-slash-suggestions")).toHaveLength(1);
    await app().press("Escape");
    expect(app().all("#twr-slash-suggestions")).toHaveLength(0);
    await app().click(
      app().find(
        ".conversation-menu .actions-menu-items button",
        "Thread grid",
      ),
    );
    expect(app().all(".composer textarea")).toHaveLength(0);
    await app().switchTo("default");
    expect(app().box().value).toBe("/");
    expect(app().all("#twr-slash-suggestions")).toHaveLength(0);
    await app().type("u");
    expect(app().all("#twr-slash-suggestions")).toHaveLength(1);
  });

  it("completes an @ mention chosen with the arrows, and Escape closes the list", async () => {
    await start();
    await app().type("ask @");
    expect(app().find("#twr-mentions").textContent).toContain("@builder");
    await app().press("ArrowDown");
    expect(app().box().getAttribute("aria-activedescendant")).toBe(
      "twr-mention-1",
    );
    await app().press("Enter");
    expect(app().box().value).toBe("ask @tester ");
    expect(app().host.sent).toHaveLength(0);
    await app().type("and @");
    await app().press("Escape");
    expect(app().all("#twr-mentions")).toHaveLength(0);
  });

  it("does not send on the Enter that ends an input method's composition", async () => {
    await start();
    await app().type("にほん");
    await app().press("Enter", { isComposing: true, keyCode: 229 });
    expect(app().host.sent).toHaveLength(0);
    expect(app().box().value).toBe("にほん");
    await app().press("Enter");
    expect(app().host.sent[0].params.message).toBe("にほん");
  });

  it("keeps what is typed while a message is sending", async () => {
    let release!: (value: Json) => void;
    await start({
      rpc: (method, params) => {
        if (method !== "say") return undefined;
        app().host.sent.push({ method, params });
        return new Promise((resolve) => (release = resolve));
      },
    });
    await app().type("first");
    await app().press("Enter");
    expect(app().host.sent).toHaveLength(1);
    await app().type(" and more");
    await app().act(async () => release({ action: "sent" }));
    await app().settle();
    expect(app().box().value).toBe("first and more");
  });

  it("clears the destination a message was sent to, after a switch mid-send", async () => {
    let release!: (value: Json) => void;
    await start({
      rpc: (method, params) => {
        if (method !== "thread.send") return undefined;
        app().host.sent.push({ method, params });
        return new Promise((resolve) => (release = resolve));
      },
    });
    await app().talkTo("builder");
    await app().type("for builder");
    await app().press("Enter");
    await app().talkTo("tester");
    await app().type("for tester");
    await app().act(async () => release({ action: "sent" }));
    await app().settle();
    expect(app().box().value).toBe("for tester");
    await app().talkTo("builder");
    expect(app().box().value).toBe("");
  });

  it("keeps the text of a message the hub holds for a waiting request", async () => {
    await start({
      rpc: (method) =>
        method === "say" ? Promise.resolve({ action: "pending" }) : undefined,
    });
    await app().type("held words");
    await app().press("Enter");
    // Needs you opens: the attention dock's expanded view, above the message box, which
    // keeps the words.
    expect(app().all(".attention-dock.expanded")).toHaveLength(1);
    expect(
      app().find(".attention-dock-expand").getAttribute("aria-expanded"),
    ).toBe("true");
    expect(app().box().value).toBe("held words");
    await app().switchTo("default");
    expect(app().box().value).toBe("held words");
  });

  it("keeps the text of a message that fails to send", async () => {
    await start({
      rpc: (method) =>
        method === "say" ? Promise.reject(new Error("refused")) : undefined,
    });
    await app().type("try this");
    await app().press("Enter");
    expect(app().box().value).toBe("try this");
  });

  it("keeps the drafts over a reconnect", async () => {
    await start();
    await app().type("over reconnect");
    await app().connection(false);
    await app().live("default");
    expect(app().box().value).toBe("over reconnect");
  });

  it("goes back to the orchestrator's draft when the open thread is deleted", async () => {
    await start();
    await app().type("orchestrator words");
    await app().talkTo("builder");
    await app().type("builder words");
    await app().live(
      "default",
      views.default.filter((thread) => thread.id !== "w1"),
    );
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
    expect(app().box().value).toBe("orchestrator words");
  });

  it("shows the drafts saved on the device when it starts again", async () => {
    await start();
    await app().type("survive restart");
    await app().wait(450);
    const secure = Object.fromEntries(app().host.secure);
    await app().unmount();
    await start({ secure });
    expect(app().box().value).toBe("survive restart");
  });

  it("moves the old mobile app's drafts into encrypted storage", async () => {
    await start({
      hub: "h1",
      local: {
        "twr.mobile.drafts.h1": JSON.stringify({
          "default:orchestrator": "old mobile words",
        }),
      },
    });
    expect(app().box().value).toBe("old mobile words");
    expect(localStorage.getItem("twr.mobile.drafts.h1")).toBe(null);
    expect(saved()?.["default:orchestrator"]).toBe("old mobile words");
  });

  it("empties the box when offline storage is reset, and saves nothing older", async () => {
    await start();
    await app().type("to be reset");
    await app().act(async () => {
      window.dispatchEvent(
        new FakeEvent("twr:offline-reset", {
          detail: { hostId: "composer-test" },
        }) as unknown as Event,
      );
    });
    await app().settle();
    expect(app().box().value).toBe("");
    await app().wait(450);
    expect([...app().host.secure.values()].join("\n")).not.toContain(
      "to be reset",
    );
  });

  it("saves a message offline, clears its draft, and moves it back to the draft", async () => {
    await start();
    app().host.sendMessage = async () => ({ action: "sent" });
    await app().connection(false);
    await app().type("later please");
    await app().press("Enter");
    expect(app().host.sent).toHaveLength(0);
    expect(app().box().value).toBe("");
    expect(app().find(".outbox-message").textContent).toContain("later please");
    await app().wait(450);
    expect(saved()?.["default:orchestrator"]).toBe("");
    await app().type("new words");
    await app().click(
      app().find(".outbox-message button", "Move to original draft"),
    );
    expect(app().box().value).toBe("new words\n\nlater please");
    expect(app().all(".outbox-message")).toHaveLength(0);
    await app().wait(450);
    expect(saved()?.["default:orchestrator"]).toBe("new words\n\nlater please");
  });

  it("keeps, on screen and on the device, what is typed while the outbox saves", async () => {
    await start();
    app().host.sendMessage = async () => ({ action: "sent" });
    await app().connection(false);
    await app().wait(450);
    // Holds the write that puts the message in the outbox.
    const write = app().host.secureWrite;
    let release!: () => void;
    let held = false;
    app().host.secureWrite = async (key: string, value: string) => {
      if (!held && JSON.parse(value).outbox?.length) {
        held = true;
        await new Promise<void>((resolve) => (release = resolve));
      }
      return write(key, value);
    };
    await app().type("queued");
    await app().press("Enter");
    expect(held).toBe(true);
    await app().type(" and more");
    // The drafts wait for the outbox, then save what the box holds.
    await app().wait(450);
    await app().act(async () => release());
    await app().settle();
    expect(app().box().value).toBe("queued and more");
    await app().wait(450);
    expect(saved()?.["default:orchestrator"]).toBe("queued and more");
  });
});

/* Attached files (docs/attachments.md): they show inside the message box, never as paths, and
 * a message names them (`Uploaded file: <name>` and the path) only as it is sent. */
describe("attached files", () => {
  afterEach(async () => {
    await mounted.unmount();
  });
  const start = async (options: Parameters<typeof mount>[0] = {}) => {
    vi.resetModules();
    mounted = await mount({ uploads: true, ...options });
  };
  /** Picks a file with the paperclip, and lets its upload finish. */
  const attach = async (name = "notes.txt", type = "text/plain") => {
    const input = app().find(".attachment-button input") as FakeElement & {
      files: unknown[];
    };
    input.files = [
      {
        name,
        size: 5,
        type,
        slice: () => ({ text: async () => "hello" }),
      },
    ];
    await app().act(async () => {
      input.dispatchEvent(new FakeEvent("change", { bubbles: true }));
    });
    await app().wait(50);
  };
  const chips = () =>
    app()
      .all(".composer-attachments li")
      .map((li) => li.textContent);
  /** Every text and attribute of the message box: where a path must never show. */
  const shown = () =>
    app()
      .all("form.composer, form.composer *")
      .flatMap((node) => [
        ...node.attributes
          .filter((a) => a.name !== "value")
          .map((a) => a.value),
      ])
      .concat(app().find("form.composer").textContent, app().box().value)
      .join("\n");
  const sendButton = () => app().find(".send-button");
  /** What the device saved of drafts and the outbox. */
  const pending = () =>
    JSON.parse(app().host.secure.get("offline-pending:composer-test") || "{}");
  /** Quits and starts again on this device's saved storage. */
  const restart = async (options: Parameters<typeof mount>[0] = {}) => {
    const secure = Object.fromEntries(app().host.secure);
    await app().unmount();
    await start({ secure, ...options });
  };
  const submit = async () => {
    await app().act(async () => {
      app()
        .find("form.composer")
        .dispatchEvent(
          new FakeEvent("submit", { bubbles: true, cancelable: true }),
        );
    });
    await app().settle();
  };

  it("shows a file inside the box, without its path, and keeps it out of the draft", async () => {
    await start();
    await app().type("see");
    await attach();
    expect(app().box().value).toBe("see");
    expect(chips()).toHaveLength(1);
    expect(chips()[0]).toContain("notes.txt");
    expect(shown()).not.toContain(".twr-uploads");
    // The old full-width bar is gone.
    expect(app().all(".attachment-manager, .attachment-item")).toHaveLength(0);
    // The draft saved on the device is the text alone; the file is saved beside it.
    await app().wait(450);
    expect(pending().drafts).toEqual({ "default:orchestrator": "see" });
    expect(pending().draftFiles).toEqual({
      "default:orchestrator": [
        { name: "notes.txt", path: "/w/.twr-uploads/u/notes.txt" },
      ],
    });
  });

  it("names the files after the text it sends, then clears them", async () => {
    await start();
    await app().type("see");
    await attach();
    await app().press("Enter");
    expect(app().host.sent).toEqual([
      {
        method: "say",
        params: expect.objectContaining({
          message: "see\nUploaded file: notes.txt\n/w/.twr-uploads/u/notes.txt",
        }),
      },
    ]);
    expect(app().box().value).toBe("");
    expect(chips()).toHaveLength(0);
  });

  it("sends files with no text, to the conversation they belong to", async () => {
    await start();
    await app().talkTo("builder");
    await attach("a.txt");
    expect(sendButton().disabled).toBe(false);
    await app().talkTo("tester");
    expect(chips()).toHaveLength(0);
    await app().talkTo("builder");
    expect(chips()).toHaveLength(1);
    await submit();
    expect(app().host.sent).toEqual([
      {
        method: "thread.send",
        params: {
          thread: "w1",
          prompt: "Uploaded file: a.txt\n/w/.twr-uploads/u/a.txt",
        },
      },
    ]);
    expect(chips()).toHaveLength(0);
  });

  it("waits, with Send disabled and saying why, while a file uploads", async () => {
    await start();
    let finish!: () => void;
    app().host.uploadFile = (async (file: { name: string }) => {
      await new Promise<void>((resolve) => (finish = resolve));
      return { path: "/w/.twr-uploads/u/" + file.name };
    }) as any;
    await app().type("soon");
    await attach();
    expect(sendButton().disabled).toBe(true);
    expect(sendButton().getAttribute("aria-describedby")).toBe(
      "twr-attachment-wait",
    );
    expect(app().find("#twr-attachment-wait").textContent).toContain(
      "finish uploading",
    );
    await app().press("Enter");
    expect(app().host.sent).toEqual([]);
    expect(app().box().value).toBe("soon");
    await app().act(async () => finish());
    await app().wait(50);
    expect(sendButton().disabled).toBe(false);
    await app().press("Enter");
    expect(app().host.sent[0].params.message).toBe(
      "soon\nUploaded file: notes.txt\n/w/.twr-uploads/u/notes.txt",
    );
  });

  it("attaches nothing to a composer command or a shell line", async () => {
    await start();
    await attach();
    await app().type("!ls");
    await app().press("Enter");
    expect(app().host.sent).toEqual([]);
    expect(chips()).toHaveLength(1);
    await app().replace("now");
    await app().press("Enter");
    expect(app().host.sent[0].params.message).toBe(
      "now\nUploaded file: notes.txt\n/w/.twr-uploads/u/notes.txt",
    );
  });

  it("saves the paths with a message kept for later, and shows only the names", async () => {
    await start();
    app().host.sendMessage = async () => ({ action: "sent" });
    await attach();
    await app().connection(false);
    await app().type("later");
    await app().press("Enter");
    expect(app().host.sent).toHaveLength(0);
    expect(chips()).toHaveLength(0);
    const outbox = app().find(".outbox-message");
    expect(outbox.textContent).toContain("later");
    expect(outbox.textContent).toContain("notes.txt");
    expect(outbox.textContent).not.toContain(".twr-uploads");
    await app().wait(450);
    expect([...app().host.secure.values()].join("\n")).toContain(
      "later\\nUploaded file: notes.txt\\n/w/.twr-uploads/u/notes.txt",
    );
    // Moved back to the draft: the text to the box, the file to the box's files.
    await app().click(
      app().find(".outbox-message button", "Move to original draft"),
    );
    expect(app().box().value).toBe("later");
    expect(chips()).toHaveLength(1);
    expect(shown()).not.toContain(".twr-uploads");
  });

  it("puts a queued message's files back on Take back, and shows them by name", async () => {
    await start();
    app().host.queues.w1 = [
      {
        ref: 7,
        prompt: "queued words\nUploaded file: a.png\n/w/.twr-uploads/q/a.png",
        mine: true,
      },
    ];
    await app().talkTo("builder");
    const queued = app().find(".queued-message");
    expect(queued.textContent).toContain("a.png");
    expect(queued.textContent).not.toContain("/w/.twr-uploads/q/a.png");
    await app().click(app().find(".queued-message button", "Take back"));
    expect(app().box().value).toBe("queued words");
    expect(chips()).toEqual([expect.stringContaining("a.png")]);
    await app().press("Enter");
    expect(app().host.sent.at(-1)).toEqual({
      method: "thread.send",
      params: {
        thread: "w1",
        prompt: "queued words\nUploaded file: a.png\n/w/.twr-uploads/q/a.png",
      },
    });
  });

  it("saves a taken-back / message with its file offline, as the message it is", async () => {
    await start();
    app().host.sendMessage = async () => ({ action: "sent" });
    app().host.queues.w1 = [
      {
        ref: 7,
        prompt:
          "/etc is the folder\nUploaded file: a.txt\n/w/.twr-uploads/q/a.txt",
        mine: true,
      },
    ];
    await app().talkTo("builder");
    await app().click(app().find(".queued-message button", "Take back"));
    expect(app().box().value).toBe("//etc is the folder");
    expect(chips()).toEqual([expect.stringContaining("a.txt")]);
    await app().connection(false);
    // Escaped, it is a message, not a command: it can be saved for later, its file with it.
    expect(sendButton().disabled).toBe(false);
    await app().press("Enter");
    expect(app().host.sent).toHaveLength(0);
    expect(app().box().value).toBe("");
    expect(chips()).toHaveLength(0);
    const outbox = app().find(".outbox-message");
    expect(outbox.textContent).toContain("/etc is the folder");
    expect(outbox.textContent).toContain("a.txt");
    await app().wait(450);
    expect([...app().host.secure.values()].join("\n")).toContain(
      "/etc is the folder\\nUploaded file: a.txt\\n/w/.twr-uploads/q/a.txt",
    );
    // A command itself still can't be saved offline.
    await app().type("/usage");
    expect(sendButton().disabled).toBe(true);
  });

  it("sends the orchestrator's files with a hands-free message", async () => {
    await start({ voice: true });
    await attach();
    await app().click(app().find("[data-voice-hands-free]"));
    await app().act(async () => app().host.voiceEvent({ type: "speechStart" }));
    await app().act(async () =>
      app().host.voiceEvent({ type: "final", text: "What is in it?" }),
    );
    await app().settle();
    expect(app().host.sent.at(-1)).toMatchObject({
      method: "say",
      params: {
        voice: true,
        message:
          "What is in it?\nUploaded file: notes.txt\n/w/.twr-uploads/u/notes.txt",
      },
    });
    expect(chips()).toHaveLength(0);
  });

  it("makes the files part of an implementation loop's task", async () => {
    const asked: Json[] = [];
    await start({
      rpc: (method, params) => {
        if (method === "loop.request") {
          asked.push(params);
          return Promise.resolve({ status: "started", loop: { line: "x" } });
        }
        if (method === "loop.get")
          return Promise.resolve({ started: null, id: "l1" });
        return undefined;
      },
    });
    await app().talkTo("builder");
    await attach("spec.md");
    await app().type("build this");
    // Run as loop on, Send (Enter: this test DOM submits no form on a click) starts it.
    await app().click(app().find('[role="switch"]', "Run as loop"));
    await app().press("Enter");
    expect(asked).toEqual([
      {
        thread: "w1",
        kind: "implement",
        task: "build this\nUploaded file: spec.md\n/w/.twr-uploads/u/spec.md",
      },
    ]);
    expect(chips()).toHaveLength(0);
  });

  it("keeps saving drafts after a message of files alone goes to the outbox", async () => {
    await start();
    app().host.sendMessage = async () => ({ action: "sent" });
    await attach();
    await app().connection(false);
    await submit();
    expect(app().find(".outbox-message").textContent).toContain("notes.txt");
    expect(chips()).toHaveLength(0);
    await app().talkTo("builder");
    await app().type("second draft");
    await app().wait(450);
    expect(pending().drafts["default:w1"]).toBe("second draft");
    expect(pending().draftFiles).toEqual({});
  });

  it("keeps a draft's files over a restart, with text and alone", async () => {
    await start();
    await app().type("See attached");
    await attach();
    await app().talkTo("builder");
    await attach("a.txt");
    await app().wait(450);
    await restart();
    expect(app().box().value).toBe("See attached");
    expect(chips()).toEqual([expect.stringContaining("notes.txt")]);
    await app().talkTo("builder");
    expect(app().box().value).toBe("");
    expect(chips()).toEqual([expect.stringContaining("a.txt")]);
    await submit();
    expect(app().host.sent.at(-1)).toEqual({
      method: "thread.send",
      params: {
        thread: "w1",
        prompt: "Uploaded file: a.txt\n/w/.twr-uploads/u/a.txt",
      },
    });
  });

  it("saves a file the moment it is uploaded or removed, without typing's delay", async () => {
    await start();
    await attach();
    // Quit at once, well within the 350 ms the drafts wait after typing stops.
    await restart();
    expect(chips()).toEqual([expect.stringContaining("notes.txt")]);
    await app().click(app().find(".attachment-remove"));
    expect(chips()).toEqual([]);
    await restart();
    expect(chips()).toEqual([]);
  });

  it("saves what waits for its delay as the app goes away, or the page unloads", async () => {
    await start();
    await app().type("quick words");
    await attach();
    await app().type(" and a file");
    // The desktop window closing, or the phone app going to the background.
    const { saveNow } = await import("../shared/save-now");
    await app().act(() => saveNow());
    await restart();
    expect(app().box().value).toBe("quick words and a file");
    expect(chips()).toEqual([expect.stringContaining("notes.txt")]);
    await app().type(", then more");
    await app().act(async () => {
      window.dispatchEvent(new FakeEvent("pagehide") as unknown as Event);
    });
    await app().settle();
    await restart();
    expect(app().box().value).toBe("quick words and a file, then more");
  });

  it("writes nothing as the page unloads when every draft is saved already", async () => {
    await start();
    await app().type("saved words");
    await app().wait(450);
    // Written whole from memory, a needless save would undo what was stored since (an
    // outbox message another writer added, say).
    const write = app().host.secureWrite!;
    let writes = 0;
    app().host.secureWrite = async (key: string, value: string) => {
      writes += 1;
      return write(key, value);
    };
    await app().act(async () => {
      window.dispatchEvent(new FakeEvent("pagehide") as unknown as Event);
    });
    await app().settle();
    expect(writes).toBe(0);
    await app().type(" and more");
    await app().act(async () => {
      window.dispatchEvent(new FakeEvent("pagehide") as unknown as Event);
    });
    await app().settle();
    expect(writes).toBeGreaterThan(0);
  });

  it("keeps a file attached just before a send the outbox refuses, over a restart", async () => {
    await start();
    app().host.sendMessage = async () => ({ action: "sent" });
    await app().connection(false);
    await app().type("later");
    await app().wait(450);
    // The outbox refuses the message (it is full); every other save goes through.
    const write = app().host.secureWrite;
    app().host.secureWrite = async (key: string, value: string) => {
      if (JSON.parse(value).outbox?.length)
        throw new Error("Outbox is full (100 messages)");
      return write(key, value);
    };
    // Sent before the file's own save (350 ms after it uploaded) comes.
    await attach();
    await app().press("Enter");
    expect(app().all(".outbox-message")).toHaveLength(0);
    expect(app().box().value).toBe("later");
    expect(chips()).toEqual([expect.stringContaining("notes.txt")]);
    expect(pending().draftFiles).toEqual({
      "default:orchestrator": [
        { name: "notes.txt", path: "/w/.twr-uploads/u/notes.txt" },
      ],
    });
    app().host.secureWrite = write;
    await restart();
    expect(app().box().value).toBe("later");
    expect(chips()).toEqual([expect.stringContaining("notes.txt")]);
  });

  it("moves an older app's file lines out of a saved draft, into the box's files", async () => {
    await start();
    await app().type("x");
    await app().wait(450);
    // The previous composer wrote each uploaded file's pair into the draft itself.
    const record = pending();
    record.drafts["default:orchestrator"] =
      "See\nUploaded file: old.txt \n/w/.twr-uploads/9/old.txt \nmore\n```\nUploaded file: mock.txt\n/w/.twr-uploads/1/mock.txt\n```";
    app().host.secure.set(
      "offline-pending:composer-test",
      JSON.stringify(record),
    );
    await restart();
    expect(app().box().value).toBe(
      "See\nmore\n```\nUploaded file: mock.txt\n/w/.twr-uploads/1/mock.txt\n```",
    );
    expect(chips()).toEqual([expect.stringContaining("old.txt")]);
    expect(shown()).not.toContain("/w/.twr-uploads/9");
    await app().wait(450);
    expect(pending().draftFiles["default:orchestrator"]).toEqual([
      { name: "old.txt ", path: "/w/.twr-uploads/9/old.txt " },
    ]);
    // Sent, the file goes with the message as it was uploaded: its path exactly.
    await submit();
    expect(app().host.sent.at(-1)?.params.message).toBe(
      "See\nmore\n```\nUploaded file: mock.txt\n/w/.twr-uploads/1/mock.txt\n```\nUploaded file: old.txt\n/w/.twr-uploads/9/old.txt ",
    );
  });

  it("moves the old mobile app's file lines into the box's files", async () => {
    await start({
      hub: "h1",
      local: {
        "twr.mobile.drafts.h1": JSON.stringify({
          "default:orchestrator":
            "old words\nUploaded file: a.png\n/w/.twr-uploads/3/a.png",
        }),
      },
    });
    expect(app().box().value).toBe("old words");
    expect(chips()).toEqual([expect.stringContaining("a.png")]);
    expect(pending().drafts["default:orchestrator"]).toBe("old words");
    expect(pending().draftFiles["default:orchestrator"]).toEqual([
      { name: "a.png", path: "/w/.twr-uploads/3/a.png" },
    ]);
  });

  it("empties the box's files when offline storage is reset, and saves none of them", async () => {
    await start();
    await app().type("See attached");
    await attach();
    expect(chips()).toHaveLength(1);
    // As Settings' reset does: the storage is emptied (the file was saved as it uploaded),
    // then the app is told.
    app().host.secure.clear();
    await app().act(async () => {
      window.dispatchEvent(
        new FakeEvent("twr:offline-reset", {
          detail: { hostId: "composer-test" },
        }) as unknown as Event,
      );
    });
    await app().settle();
    expect(chips()).toEqual([]);
    await app().wait(450);
    const stored = [...app().host.secure.values()].join("\n");
    expect(stored).not.toContain("notes.txt");
    expect(stored).not.toContain("/w/.twr-uploads/u/");
  });

  it("keeps a taken-back message's files over a restart", async () => {
    await start();
    app().host.queues.w1 = [
      {
        ref: 7,
        prompt: "See attached\nUploaded file: a.png\n/w/.twr-uploads/q/a.png",
        mine: true,
      },
    ];
    await app().talkTo("builder");
    await app().click(app().find(".queued-message button", "Take back"));
    await app().wait(450);
    await restart();
    await app().talkTo("builder");
    expect(app().box().value).toBe("See attached");
    expect(chips()).toEqual([expect.stringContaining("a.png")]);
  });

  it("keeps a message's files over a restart once it is moved back from the outbox", async () => {
    await start();
    app().host.sendMessage = async () => ({ action: "sent" });
    await attach();
    await app().connection(false);
    await app().type("later");
    await app().press("Enter");
    await app().click(
      app().find(".outbox-message button", "Move to original draft"),
    );
    // Saved split at once, before the drafts' own save: a restart now loses nothing.
    expect(pending().drafts["default:orchestrator"]).toBe("later");
    expect(pending().draftFiles["default:orchestrator"]).toEqual([
      { name: "notes.txt", path: "/w/.twr-uploads/u/notes.txt" },
    ]);
    await restart();
    expect(app().box().value).toBe("later");
    expect(chips()).toEqual([expect.stringContaining("notes.txt")]);
  });

  it("keeps the orchestrator's files when a switch gives it a new thread", async () => {
    await start();
    const uploadedTo: string[] = [];
    let finish!: () => void;
    app().host.uploadFile = (async (file: { name: string }, thread: string) => {
      uploadedTo.push(thread);
      if (file.name === "late.txt")
        await new Promise<void>((resolve) => (finish = resolve));
      return { path: "/w/.twr-uploads/u/" + file.name };
    }) as any;
    await attach();
    await attach("late.txt");
    await app().type("draft");
    const switched = [
      thread({ id: "orch-new", name: "orchestrator", is_orchestrator: true }),
      ...views.default.filter((t) => !t.is_orchestrator),
    ];
    await app().live("default", switched);
    expect(app().box().value).toBe("draft");
    expect(chips()).toHaveLength(2);
    // The transfer that began goes on to the thread its receipt names.
    await app().act(async () => finish());
    await app().wait(50);
    expect(uploadedTo).toEqual(["orch", "orch"]);
    await app().press("Enter");
    expect(app().host.sent.at(-1)?.params.message).toBe(
      "draft\nUploaded file: notes.txt\n/w/.twr-uploads/u/notes.txt\nUploaded file: late.txt\n/w/.twr-uploads/u/late.txt",
    );
    expect(chips()).toHaveLength(0);
  });

  it("names a file in one message when hands-free speech and Send go at once", async () => {
    let deliver!: () => void;
    await start({
      voice: true,
      rpc: (method, params) => {
        if (method !== "say" || params.voice) return undefined;
        app().host.sent.push({ method, params });
        return new Promise((resolve) => {
          deliver = () => resolve({ action: "sent" });
        });
      },
    });
    await attach();
    await app().type("typed");
    await app().press("Enter");
    await app().click(app().find("[data-voice-hands-free]"));
    await app().act(async () => app().host.voiceEvent({ type: "speechStart" }));
    await app().act(async () =>
      app().host.voiceEvent({ type: "final", text: "spoken" }),
    );
    await app().settle();
    await app().act(async () => deliver());
    await app().settle();
    const messages = app().host.sent.map((sent) => sent.params.message);
    expect(messages).toEqual([
      "typed\nUploaded file: notes.txt\n/w/.twr-uploads/u/notes.txt",
      "spoken",
    ]);
    expect(chips()).toHaveLength(0);
  });
});

/* Usage limits (docs/desktop.md › Usage limits): `/usage` opens them above the message box,
 * the header's gauge in a popover; both read `usage.get` when they open and when the hub's
 * live view says an account's usage changed. */
describe("usage limits", () => {
  let reads = 0;
  const usage = {
    now: "2026-11-20T12:00:00Z",
    runtimes: [
      {
        runtime: "claude-code",
        account: null,
        label: "Claude",
        plan: "max",
        age_secs: 5,
        stale: false,
        windows: [
          {
            window: "five_hour",
            label: "5h",
            used_pct: 80,
            remaining_pct: 20,
            minutes: 300,
          },
        ],
      },
    ],
  };
  beforeEach(async () => {
    vi.resetModules();
    reads = 0;
    mounted = await mount({
      rpc: (method) => {
        if (method === "usage.get") {
          reads++;
          return Promise.resolve(usage);
        }
        return undefined;
      },
    });
  });
  afterEach(async () => {
    await mounted.unmount();
  });

  it("opens with /usage above the message box, and closes", async () => {
    expect(reads).toBe(0);
    await app().type("/usage");
    await app().press("Enter");
    const panel = app().find(".usage-panel");
    expect(panel.textContent).toContain("Usage limits");
    expect(panel.textContent).toContain("Claude");
    expect(panel.textContent).toContain("20% left");
    expect(panel.querySelector(".usage-row")!.getAttribute("data-level")).toBe(
      "warn",
    );
    expect(app().box().value).toBe("");
    expect(app().host.sent).toEqual([]);
    expect(reads).toBe(1);
    await app().click(
      app().find('.usage-panel button[aria-label="Close usage limits"]'),
    );
    expect(app().all(".usage-panel")).toHaveLength(0);
  });

  it("closes with Esc from the empty message box, staying in the thread's conversation", async () => {
    await app().talkTo("builder");
    await app().type("/usage");
    await app().press("Enter");
    expect(app().all(".usage-panel")).toHaveLength(1);
    await app().press("Escape");
    expect(app().all(".usage-panel")).toHaveLength(0);
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message builder directly",
    );
  });

  it("closes with Esc while the message box holds a draft, keeping the draft", async () => {
    await app().type("/usage");
    await app().press("Enter");
    await app().type("half a thought");
    await app().press("Escape");
    expect(app().all(".usage-panel")).toHaveLength(0);
    expect(app().box().value).toBe("half a thought");
  });

  it("reads again when the hub's live view says usage changed", async () => {
    await app().type("/usage");
    await app().press("Enter");
    expect(reads).toBe(1);
    await app().act(async () => {
      app().host.emit({
        type: "state",
        state: {
          threads: views.default,
          attention: [],
          decisions: [],
          decisions_seen: 0,
          head: 2,
          usage: [{ runtime: "claude-code", windows: [] }],
        },
      } as DesktopEvent);
    });
    await app().wait(60);
    expect(reads).toBe(2);
  });

  it("opens from the header's gauge as a popover, with the way to the Activity page's usage", async () => {
    const gauge = app().find(
      '.topbar-actions button[aria-label="Usage limits"]',
    );
    expect(gauge.getAttribute("aria-expanded")).toBe("false");
    await app().click(gauge);
    expect(gauge.getAttribute("aria-expanded")).toBe("true");
    const popover = app().find(".usage-popover");
    expect(popover.getAttribute("role")).toBe("dialog");
    expect(popover.textContent).toContain("20% left");
    await app().click(app().find(".usage-popover .usage-page-link"));
    expect(app().all(".usage-popover")).toHaveLength(0);
    expect(app().find(".manager h1").textContent).toBe("Activity");
    expect(app().find(".usage-cards").textContent).toContain("20% left");
  });

  it("closes the popover with Esc from the gauge too", async () => {
    const gauge = app().find(
      '.topbar-actions button[aria-label="Usage limits"]',
    );
    await app().click(gauge);
    expect(app().all(".usage-popover")).toHaveLength(1);
    // Shift-Tab from the popover lands on the gauge, which the focus check leaves alone.
    await app().act(async () => void press(gauge, "Escape"));
    expect(app().all(".usage-popover")).toHaveLength(0);
    expect(gauge.getAttribute("aria-expanded")).toBe("false");
  });

  it("closes the popover when the focus moves outside it", async () => {
    const gauge = app().find(
      '.topbar-actions button[aria-label="Usage limits"]',
    );
    await app().click(gauge);
    expect(app().all(".usage-popover")).toHaveLength(1);
    // Tab past its last control, to the message box: closed, Esc would no longer reach it.
    await app().act(async () => {
      app().box().focus();
      app()
        .box()
        .dispatchEvent(new FakeEvent("focusin", { bubbles: true }));
    });
    expect(app().all(".usage-popover")).toHaveLength(0);
    expect(gauge.getAttribute("aria-expanded")).toBe("false");
  });
});

/* Run as loop and /implement (docs/design/loops.md › Desktop and mobile): the message box's
 * other way to send, while its destination is a thread. */
describe("implementation loops from the message box", () => {
  /** What the hub was asked for, by method. */
  const asked: { method: string; params: Json }[] = [];
  let answer: Json = { status: "started", loop: { line: "high · plan" } };
  const loopHost = async () =>
    mount({
      rpc: (method, params) => {
        if (method === "loop.request") {
          asked.push({ method, params });
          return answer instanceof Error
            ? Promise.reject(answer)
            : Promise.resolve(answer);
        }
        if (method === "loop.get")
          return Promise.resolve({ started: null, id: "l1" });
        if (method === "desktop.parse_slash") {
          const words = String(params.line).trim().split(/\s+/);
          if (words[0] === "/implement")
            return Promise.resolve({
              kind: "Implement",
              args: { words: words.slice(1), setup: false },
            });
          if (words[0] === "/loop")
            return Promise.reject(
              new Error(
                "/loop never starts a loop: use /implement <task> or /review",
              ),
            );
        }
        return undefined;
      },
    });
  beforeEach(async () => {
    vi.resetModules();
    asked.length = 0;
    answer = { status: "started", loop: { line: "high · plan" } };
    mounted = await loopHost();
  });
  afterEach(async () => {
    await mounted.unmount();
  });
  const toggle = () => app().find('[role="switch"]', "Run as loop");
  const sendAsLoop = async () => {
    await app().click(toggle());
    expect(toggle().getAttribute("aria-checked")).toBe("true");
    expect(app().find(".send-button").getAttribute("aria-label")).toBe(
      "Start implementation loop",
    );
    // Enter sends as Send does (this test DOM submits no form on a click).
    await app().press("Enter");
  };

  it("offers it only when the message goes to a thread", async () => {
    expect(app().all(".send-loop-toggle")).toHaveLength(0);
    await app().talkTo("builder");
    expect(toggle().getAttribute("aria-checked")).toBe("false");
    // It goes with the conversation it was turned on in.
    await app().click(toggle());
    await app().talkTo("tester");
    expect(toggle().getAttribute("aria-checked")).toBe("false");
  });

  it("sends the message as the task of a loop on that thread, live", async () => {
    await app().talkTo("builder");
    await app().type("add a CSV export");
    await sendAsLoop();
    expect(asked).toEqual([
      {
        method: "loop.request",
        params: { thread: "w1", kind: "implement", task: "add a CSV export" },
      },
    ]);
    // Never an ordinary message, never the outbox; the switch turns off once used.
    expect(app().host.sent).toEqual([]);
    expect(app().box().value).toBe("");
    expect(toggle().getAttribute("aria-checked")).toBe("false");
    expect(app().find(".notice-toast").textContent).toContain(
      "builder started an implementation loop: high · plan.",
    );
  });

  it("keeps the message while the loop's setup card holds it", async () => {
    answer = { status: "needs_setup", attn_id: "a1", revision: 1 };
    await app().talkTo("builder");
    await app().type("add a CSV export");
    await sendAsLoop();
    expect(asked).toHaveLength(1);
    expect(app().find(".notice-toast").textContent).toContain(
      "Choose builder's loop settings on its setup card: it holds your task",
    );
  });

  it("asks before starting on an empty message, whose task is the conversation's", async () => {
    await app().talkTo("builder");
    await sendAsLoop();
    expect(asked).toEqual([]);
    const dialog = app().find("[role=dialog]");
    expect(dialog.textContent).toContain(
      "Start an implementation loop on builder with no task?",
    );
    await app().click(app().find("[role=dialog] button", "Start loop"));
    expect(asked).toEqual([
      { method: "loop.request", params: { thread: "w1", kind: "implement" } },
    ]);
  });

  it("can't be chosen without a live connection, and says why", async () => {
    await app().talkTo("builder");
    await app().type("add a CSV export");
    await app().connection(false);
    expect(toggle().hasAttribute("disabled")).toBe(true);
    expect(
      app().find(`#${toggle().getAttribute("aria-describedby")}`).textContent,
    ).toContain("Loop actions need a live connection");
    expect(asked).toEqual([]);
    expect(app().box().value).toBe("add a CSV export");
  });

  it("stays on when the connection drops: Send waits, and nothing goes to the outbox", async () => {
    app().host.sendMessage = async () => ({ action: "sent" });
    await app().talkTo("builder");
    await app().type("add a CSV export");
    await app().click(toggle());
    await app().connection(false);
    // Still on, and still able to be turned off.
    expect(toggle().getAttribute("aria-checked")).toBe("true");
    expect(toggle().hasAttribute("disabled")).toBe(false);
    expect(
      app().find(`#${toggle().getAttribute("aria-describedby")}`).textContent,
    ).toContain("Send waits until a loop can start");
    const send = app().find(".send-button");
    expect(send.getAttribute("aria-label")).toBe("Start implementation loop");
    expect(send.hasAttribute("disabled")).toBe(true);
    expect(send.getAttribute("title")).toContain(
      "Turn off Run as loop to send it as a message.",
    );
    // Enter neither starts a loop nor saves the task as an ordinary message.
    await app().press("Enter");
    expect(asked).toEqual([]);
    expect(app().all(".outbox-message")).toHaveLength(0);
    expect(app().box().value).toBe("add a CSV export");
    // Back online, Send starts the loop: the task never reaches the thread as a message.
    await app().live("default");
    expect(toggle().getAttribute("aria-checked")).toBe("true");
    await app().press("Enter");
    expect(asked).toEqual([
      {
        method: "loop.request",
        params: { thread: "w1", kind: "implement", task: "add a CSV export" },
      },
    ]);
    expect(app().host.sent).toEqual([]);
    expect(toggle().getAttribute("aria-checked")).toBe("false");
  });

  it("stays on, with the task, when the loop doesn't start", async () => {
    answer = new Error("The hub refused the loop");
    await app().talkTo("builder");
    await app().type("add a CSV export");
    await sendAsLoop();
    expect(asked).toHaveLength(1);
    expect(app().box().value).toBe("add a CSV export");
    expect(toggle().getAttribute("aria-checked")).toBe("true");
    expect(app().host.sent).toEqual([]);
  });

  it("runs /implement in a thread's conversation with every word as the task", async () => {
    await app().talkTo("builder");
    await app().type("/implement tester pages faster");
    await app().press("Enter");
    expect(asked).toEqual([
      {
        method: "loop.request",
        params: {
          thread: "w1",
          kind: "implement",
          task: "tester pages faster",
        },
      },
    ]);
  });

  it("runs /implement elsewhere on the thread its first word names", async () => {
    await app().type("/implement tester pages faster");
    await app().press("Enter");
    expect(asked).toEqual([
      {
        method: "loop.request",
        params: { thread: "w2", kind: "implement", task: "pages faster" },
      },
    ]);
  });

  it("shows the core's message for /loop that does nothing", async () => {
    await app().type("/loop implement");
    await app().press("Enter");
    expect(asked).toEqual([]);
    expect(app().find("[role=alert]").textContent).toContain(
      "use /implement <task> or /review",
    );
  });
});

/* The palette's Switch orchestrator form: `[orchestrator] effort` applies to the first
 * orchestrator only, so with one running, an unset effort is the runtime's own and says so. */
describe("Switch orchestrator's effort", () => {
  beforeEach(async () => {
    vi.resetModules();
    mounted = await mount({
      rpc: (method, params) => {
        if (method === "orchestrator.show")
          return Promise.resolve({
            thread: "orch",
            models: { fake: { models: [{ id: "m1" }], efforts: ["low"] } },
          });
        if (method === "desktop.parse_slash" && params.line.trim() === "/orch")
          return Promise.resolve({ kind: "OrchPick" });
        return undefined;
      },
    });
    await app().wait(50);
  });
  afterEach(async () => {
    await mounted.unmount();
  });

  it("offers Runtime default, not As configured, while an orchestrator runs", async () => {
    await app().type("/orch");
    await app().press("Enter");
    const form = app().find("[role=dialog]", "Switch orchestrator");
    const options = form
      .querySelectorAll("option")
      .map((o: FakeElement) => o.textContent);
    expect(options).toContain("low");
    expect(options.join("|")).not.toContain("As configured");
    expect(options).toContain("Runtime default");
  });
});

/* Choosing the first orchestrator (a new workspace's): the form starts from the configured
 * one, its model and effort as well as its runtime, and once chosen it is final: the form
 * does not offer to switch again. */
describe("Choosing the first orchestrator", () => {
  const used: Json[] = [];
  const configured = {
    runtime: "fake",
    model: "m2",
    effort: "high",
    explicit: true,
  };
  beforeEach(async () => {
    vi.resetModules();
    used.length = 0;
    const info = {
      thread: null,
      runtime: "fake",
      model: "m2",
      effort: "high",
      runtimes: ["fake"],
      configured,
      models: {
        fake: {
          models: [{ id: "m1" }, { id: "m2" }],
          efforts: ["low", "high"],
        },
      },
    };
    mounted = await mount({
      rpc: (method, params) => {
        if (method === "hub.info")
          return Promise.resolve({ workspace: "default", orchestrator: info });
        if (method === "orchestrator.show") return Promise.resolve(info);
        if (method === "orchestrator.use") {
          used.push(params);
          return Promise.resolve({
            thread: "orch",
            runtime: params.runtime,
            model: params.model ?? null,
            effort: params.effort ?? null,
          });
        }
        if (method === "desktop.parse_slash" && params.line.trim() === "/orch")
          return Promise.resolve({ kind: "OrchPick" });
        return undefined;
      },
    });
    await app().wait(50);
  });
  afterEach(async () => {
    await mounted.unmount();
  });
  const form = () => app().find("[role=dialog]", "Switch orchestrator");
  const submit = async () => {
    await app().act(async () => {
      app()
        .find("[role=dialog] form", "Switch orchestrator")
        .dispatchEvent(
          new FakeEvent("submit", { bubbles: true, cancelable: true }),
        );
    });
    await app().settle();
  };

  it("starts from the configured runtime, model and effort", async () => {
    await app().type("/orch");
    await app().press("Enter");
    /** What a field holds: a select's chosen option, else its value. */
    const shown = (id: string) => {
      const field = form().querySelector(`#field-${id}`) as any;
      const picked = field
        ?.querySelectorAll?.("option")
        .find((o: any) => o.selected) as any;
      return picked?.value ?? field?.value;
    };
    expect(shown("runtime")).toBe("fake");
    expect(shown("model")).toBe("m2");
    expect(shown("effort")).toBe("high");
    await submit();
    expect(used).toHaveLength(1);
    expect(used[0]).toMatchObject({
      runtime: "fake",
      model: "m2",
      effort: "high",
    });
  });

  it("does not offer to switch again once one is chosen", async () => {
    await app().type("/orch");
    await app().press("Enter");
    const primary = () =>
      form().querySelector("footer button.primary") as FakeElement | null;
    expect(primary()?.textContent).toContain("Switch orchestrator");
    await submit();
    expect(used).toHaveLength(1);
    expect(primary()).toBeNull();
    expect(form().textContent).not.toContain("Switch orchestrator again");
    expect(form().querySelector("footer button")?.textContent).toBe("Close");
  });
});

/* `/access [limited|full]` (docs/orchestrator.md › Full access): the shared slash table's
 * command opens the palette's Orchestrator access form on the level named, and Full still
 * asks before anything reaches the hub. */
describe("/access in the message box", () => {
  const asked: { method: string; params: Json }[] = [];
  beforeEach(async () => {
    vi.resetModules();
    asked.length = 0;
    mounted = await mount({
      rpc: (method, params) => {
        if (method === "hub.info")
          return Promise.resolve({
            workspace: "default",
            orchestrator: { access: "limited" },
          });
        if (method === "orchestrator.access") {
          asked.push({ method, params });
          return Promise.resolve({
            access: params.access,
            previous: "limited",
            persisted: true,
            restart: "now",
          });
        }
        if (method === "desktop.parse_slash") {
          const words = String(params.line).trim().split(/\s+/);
          if (words[0] === "/access")
            return Promise.resolve({ kind: "Access", args: words[1] ?? null });
        }
        return undefined;
      },
    });
    // The app's next hub.info poll reads the level.
    await app().wait(50);
  });
  afterEach(async () => {
    await mounted.unmount();
  });
  /** Submits the open Orchestrator access form. */
  const submit = async () => {
    await app().act(async () => {
      app()
        .find("[role=dialog] form", "Orchestrator access")
        .dispatchEvent(
          new FakeEvent("submit", { bubbles: true, cancelable: true }),
        );
    });
    await app().settle();
  };

  it("opens the Orchestrator access form on the level named, without calling the hub", async () => {
    await app().type("/access full");
    await app().press("Enter");
    app().find("[role=dialog]", "Orchestrator access");
    expect(asked).toEqual([]);
    expect(app().host.sent).toEqual([]);
    // Submitting it asks first, as Full does: the form holds the level named.
    await submit();
    expect(
      app().find("[role=dialog]", "Give the orchestrator full access?"),
    ).toBeTruthy();
    expect(asked).toEqual([]);
  });

  it("runs /access limited from the form without asking", async () => {
    await app().type("/access limited");
    await app().press("Enter");
    await submit();
    expect(asked).toEqual([
      { method: "orchestrator.access", params: { access: "limited" } },
    ]);
  });
});

/* A thread action's form (docs/desktop.md › forms): opened from a thread (its inspector,
 * its ⋯ menu, a slash command naming it) it is for that thread and says so; from the
 * palette it asks which, the conversation's thread first. */
describe("a thread action's form", () => {
  beforeEach(async () => {
    vi.resetModules();
    mounted = await mount();
  });
  afterEach(async () => {
    await mounted.unmount();
  });
  const dialog = () => app().find("[role=dialog]");
  /** The option a select shows (react-dom marks it `selected`). */
  const chosen = (select: FakeElement) =>
    (select.querySelectorAll("option").find((o) => (o as any).selected) as any)
      ?.value;
  const fromPalette = async (title: string) => {
    await app().click(app().find('.topbar [aria-label="Commands"]'));
    await app().click(app().find(".palette-options [role=option]", title));
  };

  it("asks which thread from the palette, the conversation's first", async () => {
    await app().talkTo("builder");
    await fromPalette("Stop thread");
    const picker = dialog().querySelector("select#field-thread")!;
    expect(picker).toBeTruthy();
    expect(chosen(picker)).toBe("w1");
    expect(dialog().querySelector("header p")?.textContent ?? "").not.toMatch(
      /^For /,
    );
    await app().click(
      app().find("[role=dialog] button[aria-label='Close dialog']"),
    );
    // History search can still look through every thread.
    await fromPalette("Search saved conversations");
    const search = dialog().querySelector("select#field-thread")!;
    expect(chosen(search)).toBe("w1");
    expect(
      search.querySelectorAll("option").map((o) => o.textContent),
    ).toContain("Every thread");
  });

  it("is for the thread it was opened from, and says so", async () => {
    await app().talkTo("builder");
    await app().click(app().find("button[title='Show thread details']"));
    await app().click(app().find(".inspector-actions button", "Rename…"));
    expect(dialog().querySelector("select#field-thread")).toBeFalsy();
    const fixed = dialog().querySelector("input#field-thread") as any;
    expect(fixed?.type ?? fixed?.getAttribute("type")).toBe("hidden");
    expect(fixed?.value).toBe("w1");
    expect(dialog().querySelector("header p")?.textContent).toMatch(
      /^For builder\./,
    );
  });

  it("gives focus back to the More button an action was chosen from", async () => {
    await app().talkTo("builder");
    await app().click(app().find("button[title='Show thread details']"));
    const menu = app().find(".inspector-more");
    const more = menu.querySelector("summary")!;
    menu.setAttribute("open", "");
    const compact = app().find(".inspector-more button", "Compact…");
    compact.focus();
    await app().click(compact);
    // The menu closed with focus on its button, not on the action it hid.
    expect(menu.hasAttribute("open")).toBe(false);
    expect(dialog().querySelector("header p")?.textContent).toMatch(
      /^For builder\./,
    );
    await app().click(
      app().find("[role=dialog] button[aria-label='Close dialog']"),
    );
    expect(app().document.activeElement).toBe(more);
  });
});

describe("messages put back in the box stay messages", () => {
  afterEach(async () => {
    await mounted.unmount();
  });
  const start = async (options?: Parameters<typeof mount>[0]) => {
    vi.resetModules();
    mounted = await mount(options);
  };
  const sentMessages = () =>
    app().host.sent.map((s) => s.params.message ?? s.params.prompt);

  it("sends a leading ! with \\!, and a leading \\! with one more backslash", async () => {
    await start();
    await app().type("\\!ls is what I ran");
    await app().press("Enter");
    await app().type("\\\\!x");
    await app().press("Enter");
    await app().type("!!!wow");
    await app().press("Enter");
    expect(sentMessages()).toEqual(["!ls is what I ran", "\\!x", "!!!wow"]);
  });

  it("takes back a queued / or ! message escaped, and sends it as a message again", async () => {
    await start({
      rpc: (method) =>
        method === "shell.run" ? Promise.resolve({ job: "j1" }) : undefined,
    });
    app().host.queues.w1 = [
      { ref: 1, prompt: "/usage", mine: true },
      { ref: 2, prompt: "!ls", mine: true },
    ];
    await app().talkTo("builder");
    await app().click(app().find(".queued-message button", "Take back"));
    expect(app().box().value).toBe("//usage");
    await app().press("Enter");
    await app().click(app().find(".queued-message button", "Take back"));
    expect(app().box().value).toBe("\\!ls");
    await app().press("Enter");
    expect(app().all(".usage-panel")).toHaveLength(0);
    expect(app().host.sent.map((s) => s.method)).toEqual([
      "thread.send",
      "thread.send",
    ]);
    expect(sentMessages()).toEqual(["/usage", "!ls"]);
  });

  it("keeps a taken-back message when the box holds a command, sending both as text", async () => {
    await start();
    app().host.queues.w1 = [{ ref: 1, prompt: "taken back", mine: true }];
    await app().talkTo("builder");
    await app().type("/usage");
    await app().click(app().find(".queued-message button", "Take back"));
    expect(app().box().value).toBe("//usage\n\ntaken back");
    await app().press("Enter");
    expect(app().all(".usage-panel")).toHaveLength(0);
    expect(sentMessages()).toEqual(["/usage\n\ntaken back"]);
  });

  it("opens the orchestrator's main conversation for /open orchestrator, its picker changing it in place", async () => {
    const catalog = { fake: { models: [{ id: "m1" }], efforts: ["low"] } };
    const calls: { method: string; params: Json }[] = [];
    await start({
      rpc: (method, params) => {
        if (method === "desktop.parse_slash")
          return Promise.resolve({ kind: "Open", args: "orchestrator" });
        if (method === "orchestrator.show")
          return Promise.resolve({ models: catalog, thread: "orch" });
        if (method === "orchestrator.use" || method === "thread.set_model") {
          calls.push({ method, params });
          return Promise.resolve({ thread: "orch" });
        }
        return undefined;
      },
    });
    await app().talkTo("builder");
    await app().type("/open orchestrator");
    await app().press("Enter");
    // Its main conversation, not a thread's: no way back to it, sent with `say`.
    expect(app().all(".topbar.diving").length).toBe(0);
    expect(app().all('[aria-label="Back to orchestrator"]').length).toBe(0);
    await app().type("hello");
    await app().press("Enter");
    expect(app().host.sent.map((s) => s.method)).toEqual(["say"]);
    // Its picker changes the orchestrator's own thread, in place, with nothing to confirm.
    await app().click(app().find(".model-picker-trigger"));
    const search = app().find(".model-picker-search");
    await app().act(async () => void press(search, "Enter"));
    await app().click(
      app()
        .all(".model-picker-efforts [role=radio]")
        .find((n) => n.textContent.includes("Low"))! as FakeElement,
    );
    expect(
      app()
        .all("button")
        .some((b) => b.textContent === "Switch without summary"),
    ).toBe(false);
    expect(calls).toEqual([
      { method: "thread.set_model", params: { thread: "orch", effort: "low" } },
    ]);
  });

  it("opens the picker from the conversation's ⋯ menu and the inspector's Model, and /usage from the menu", async () => {
    const catalog = { fake: { models: [{ id: "m1" }], efforts: ["low"] } };
    await start({
      rpc: (method) => {
        if (method === "orchestrator.show")
          return Promise.resolve({ models: catalog, thread: "orch" });
        if (method === "usage.get") return Promise.resolve({ runtimes: [] });
        return undefined;
      },
    });
    const menuItem = (label: string) =>
      app().find(".conversation-menu .actions-menu-items button", label);
    // The one place for a model: the message box's picker, not a form.
    await app().click(menuItem("Model & runtime…"));
    expect(app().all(".model-picker-popup").length).toBe(1);
    expect(app().all("[role=dialog] form").length).toBe(0);
    const closePicker = () =>
      app().act(
        async () => void press(app().find(".model-picker-search"), "Escape"),
      );
    await closePicker();
    expect(app().all(".model-picker-popup").length).toBe(0);
    await app().talkTo("builder");
    await app().click(app().find("button[title='Show thread details']"));
    await app().click(
      app().find("button[aria-label='Change model of builder']"),
    );
    expect(app().all(".model-picker-popup").length).toBe(1);
    await closePicker();
    await app().click(menuItem("Usage limits"));
    expect(app().all(".usage-panel").length).toBe(1);
  });

  it("puts back what a switch dropped escaped, and says the new orchestrator can't start", async () => {
    const catalog = {
      fake: { models: [{ id: "m1" }], efforts: ["low"] },
      codex: { models: [{ id: "gpt-5" }], efforts: ["low"] },
    };
    const uses: Json[] = [];
    await start({
      rpc: (method, params) => {
        if (method === "orchestrator.show")
          return Promise.resolve({
            models: catalog,
            thread: "orch",
            account: "default",
            installed: { fake: true, codex: true },
          });
        if (method === "orchestrator.use") {
          uses.push(params);
          return Promise.resolve({
            thread: "orch",
            previous: {
              dropped_prompts: 2,
              dropped_messages: ["/usage", "!ls"],
            },
            warning:
              "fake is not on PATH: the new orchestrator cannot start until it is there (install it)",
          });
        }
        return undefined;
      },
    });
    // A switch to another runtime, confirmed without the summary.
    await app().click(app().find(".model-picker-trigger"));
    await app().click(
      app()
        .all(".model-picker-rail [role=option]")
        .find((n) => n.textContent.includes("codex"))! as FakeElement,
    );
    const search = app().find(".model-picker-search");
    await app().act(async () => void press(search, "Enter"));
    await app().click(
      app()
        .all(".model-picker-efforts [role=radio]")
        .find((n) => n.textContent.includes("Low"))! as FakeElement,
    );
    await app().click(app().find("button", "Switch without summary"));
    expect(uses).toEqual([{ runtime: "codex", effort: "low", summary: false }]);
    expect(app().find(".notice-toast").textContent).toContain(
      "fake is not on PATH: the new orchestrator cannot start until it is there (install it).",
    );
    await app().click(app().find("button", "Put back"));
    // Escaped only where it starts the box: after other text a / or ! is a message's.
    expect(app().box().value).toBe("//usage\n\n!ls");
    await app().press("Enter");
    expect(app().all(".usage-panel")).toHaveLength(0);
    expect(sentMessages()).toEqual(["/usage\n\n!ls"]);
  });
});

describe("the working cursor in the conversation", () => {
  afterEach(async () => {
    await mounted.unmount();
  });
  let subscription = "";
  let answerSay: ((value: Json) => void) | undefined;
  const start = async (options: HostOptions = {}) => {
    vi.resetModules();
    subscription = "";
    answerSay = undefined;
    mounted = await mount({
      ...options,
      rpc: (method, params) => {
        if (method === "desktop.subscribe") subscription = params.subscription;
        if (method === "thread.transcript")
          return Promise.resolve({
            events: [
              {
                id: "orch:1",
                thread: "orch",
                seq: 10,
                turn: 1,
                ts: "2026-11-23T12:00:00Z",
                kind: "turn.started",
                data: { from: "user", prompt: "Earlier" },
              },
              {
                id: "orch:1:end",
                thread: "orch",
                seq: 11,
                turn: 1,
                ts: "2026-11-23T12:00:01Z",
                kind: "turn.ended",
                data: { result: "ok" },
              },
            ],
            turn: 1,
            more: false,
          });
        if (method === "say")
          return new Promise<Json>((resolve) => (answerSay = resolve));
        return options.rpc?.(method, params);
      },
    });
  };
  const orchestrator = (status: string) =>
    views.default.map((t) => (t.id === "orch" ? { ...t, status } : t));
  const lineCursor = () => app().all(".working-line .working-cursor").length;
  const emit = async (event: Partial<HubEvent>) => {
    await app().act(async () => {
      app().host.emit({
        type: "thread",
        subscription,
        event: {
          id: "orch:" + event.seq,
          thread: "orch",
          turn: 2,
          ts: "2026-11-23T12:01:00Z",
          data: {},
          ...event,
        },
      } as DesktopEvent);
    });
    await app().wait(60);
  };

  it("shows from the send through the turn, and goes while the thread waits on you", async () => {
    await start();
    expect(lineCursor()).toBe(0);
    await app().type("Build the thing");
    await app().press("Enter");
    // In flight: the hub hasn't answered yet.
    expect(lineCursor()).toBe(1);
    await app().act(async () => answerSay!({ action: "sent" }));
    await app().settle();
    // Sent, the turn not running yet: still there.
    expect(lineCursor()).toBe(1);
    await app().live("default", orchestrator("running"));
    await emit({
      seq: 20,
      kind: "turn.started",
      data: { from: "user", prompt: "Build the thing" },
    });
    expect(lineCursor()).toBe(1);
    // A permission waits on you: no cursor, though the turn is open.
    await app().live("default", orchestrator("waiting"));
    expect(lineCursor()).toBe(0);
    await app().live("default", orchestrator("running"));
    expect(lineCursor()).toBe(1);
    // A reply streams in: the cursor leaves its own line for the reply's end (the
    // virtual rows, which this stand-in DOM never lays out: working.test.ts covers it).
    await emit({
      seq: 21,
      kind: "agent.text",
      data: { text: "On it", delta: true },
    });
    expect(lineCursor()).toBe(0);
    await emit({
      seq: 22,
      kind: "agent.text",
      data: { text: "On it", final: true },
    });
    // The reply is done, the thread still works (background tasks, a tool): its own line.
    expect(lineCursor()).toBe(1);
    await emit({ seq: 23, kind: "turn.ended", data: { result: "ok" } });
    await app().live("default", orchestrator("idle"));
    expect(lineCursor()).toBe(0);
  });

  it("stops being awaited when the turn ends before the status ever showed it running", async () => {
    await start();
    await app().type("Quick one");
    await app().press("Enter");
    await app().act(async () => answerSay!({ action: "sent" }));
    await app().settle();
    expect(lineCursor()).toBe(1);
    await emit({ seq: 30, kind: "turn.ended", data: { result: "ok" } });
    expect(lineCursor()).toBe(0);
  });

  it("only shows while the conversation is scrolled to its bottom", async () => {
    await start();
    await app().live("default", orchestrator("running"));
    expect(lineCursor()).toBe(1);
    const scroller = app().find(".conversation-scroll");
    const scrolled = async (place: Record<string, number>) => {
      Object.assign(scroller, place);
      await app().act(async () => {
        scroller.dispatchEvent(new FakeEvent("scroll"));
      });
      await app().settle();
    };
    // It opens at its end, as the app itself scrolls it there.
    await scrolled({ scrollHeight: 3000, clientHeight: 500, scrollTop: 2500 });
    expect(lineCursor()).toBe(1);
    await scrolled({ scrollTop: 200 });
    expect(lineCursor()).toBe(0);
    await scrolled({ scrollTop: 2500 });
    expect(lineCursor()).toBe(1);
    // Taller content under the same place is no scroll away from the end.
    await scrolled({ scrollHeight: 3400 });
    expect(lineCursor()).toBe(1);
    await scrolled({ scrollTop: 1000 });
    expect(lineCursor()).toBe(0);
  });

  it("keeps still with [tui] animate = false, and moves again once it is set back", async () => {
    let animate = false;
    await start({
      rpc: (method) =>
        method === "config.show"
          ? Promise.resolve({ preferences: { "tui.animate": animate } })
          : undefined,
    });
    await app().live("default", orchestrator("running"));
    expect(lineCursor()).toBe(1);
    const still = () =>
      app().find(".conversation-scroll").hasAttribute("data-still");
    expect(still()).toBe(true);
    // The orchestrator sets it at once: the conversation says so, the file says to what.
    animate = true;
    await emit({
      seq: 40,
      kind: "config.changed",
      data: { key: "tui.animate", value: true, before: false },
    });
    expect(still()).toBe(false);
  });
});

describe("the notice for a hub on another engine", () => {
  afterEach(async () => {
    await mounted.unmount();
  });
  const start = async (options: HostOptions = {}) => {
    vi.resetModules();
    mounted = await mount(options);
  };
  const notice = () => app().all('[data-notice="version"]');
  const buttons = () =>
    notice()[0]
      .querySelectorAll("button")
      .map((b: FakeElement) => b.textContent);
  const paths = {
    version: "0.6.0",
    build: "463a2ed0aaaaaaaa",
    hubVersion: "0.6.0",
    hubBuild: "85ab7b43eecbe2ec",
  };

  it("shows for a rebuild of the same version, in words about the build", async () => {
    await start({
      connect: { ...paths, engineDifference: "build", versionMismatch: true },
    });
    expect(notice()).toHaveLength(1);
    expect(notice()[0].textContent).toContain(
      "The app bundles a different build of twr 0.6.0 (463a2ed0) than this hub runs (85ab7b43).",
    );
    expect(buttons()).toEqual(["Stop hub…"]);
  });

  it("keeps the version words when the versions differ", async () => {
    await start({
      connect: {
        ...paths,
        hubVersion: "0.5.2",
        engineDifference: "version",
        versionMismatch: true,
      },
    });
    expect(notice()[0].textContent).toContain(
      "The app bundles twr 0.6.0; this hub still runs 0.5.2.",
    );
  });

  it("names the other workspaces whose hubs run another build, and stops them all", async () => {
    await start({
      connect: { ...paths, engineDifference: "build", versionMismatch: true },
      engineHubs: [
        {
          workspace: "default",
          difference: "build",
          version: "0.6.0",
          build: "85ab7b43eecbe2ec",
        },
        {
          workspace: "twr",
          difference: "build",
          version: "0.6.0",
          build: "85ab7b43eecbe2ec",
        },
      ],
      catalog: [
        {
          id: "cli:hub stop",
          title: "twr hub stop",
          group: "CLI · hub",
          cli: ["hub", "stop"],
          fields: [{ key: "all", label: "all", type: "boolean" }],
        },
      ],
    });
    expect(notice()[0].textContent).toContain(
      "The hub of workspace twr also runs a different build of twr than the app bundles. Stop them and reconnect",
    );
    expect(buttons()).toEqual(["Stop hub…", "Stop all hubs…"]);
    await app().click(app().find('[data-notice="version"] button', "Stop all"));
    expect(app().find(".dialog").textContent).toContain("twr hub stop");
  });

  it("shows for another workspace's hub while this one runs the app's engine", async () => {
    await start({
      connect: { ...paths, hubBuild: paths.build },
      engineHubs: [
        { workspace: "twr", difference: "version", version: "0.5.2" },
      ],
    });
    expect(notice()[0].textContent).toContain(
      "The hub of workspace twr runs a different twr version than the app bundles.",
    );
    expect(buttons()).toEqual(["Stop all hubs…"]);
  });

  it("does not show when every hub runs the app's engine", async () => {
    await start({
      connect: { ...paths, hubBuild: paths.build },
      engineHubs: [],
    });
    expect(notice()).toHaveLength(0);
  });
});

/* A phone (docs/mobile.md): one screen with no tab bar. The Talk button in the thumb zone
 * (tap: hands-free and its sheet; hold: dictation into the message box), ⌨ Type for the
 * box (kept per device), the header's badge and ⋯ for what the tabs held. */
describe("the phone's single screen", () => {
  beforeEach(() => {
    vi.resetModules();
  });
  afterEach(async () => {
    await mounted.unmount();
  });
  const request = (fields: Partial<Json>): Json => ({
    revision: 1,
    reason: "permission",
    summary: "Run npm test",
    options: ["allow", "deny"],
    ...fields,
  });
  const voiceEvent = async (event: NativeVoiceEvent) => {
    await app().act(async () => app().host.voiceEvent(event));
    await app().settle();
  };
  const talk = () => app().find("[data-voice-talk]");
  const sheet = () => app().all(".hands-free-sheet");
  /** A pointer event on `node`; the fake DOM's boxes are all at 0,0, so (0, 0) is over
   * the button and anything else is off it. */
  const pointer = async (
    node: FakeElement,
    type: string,
    init: Record<string, unknown> = {},
  ) => {
    await app().act(async () => {
      node.dispatchEvent(
        new FakeEvent(type, {
          bubbles: true,
          cancelable: true,
          pointerId: 1,
          button: 0,
          clientX: 0,
          clientY: 0,
          ...init,
        }),
      );
    });
    await app().settle();
  };
  /** The decision buttons count as on screen as soon as they are drawn (the fake DOM has no
   * layout to observe): the 600 ms guard counts from there. */
  const visibleButtons = () => {
    class Visible {
      constructor(
        private callback: (
          entries: { isIntersecting: boolean; target: unknown }[],
        ) => void,
      ) {}
      observe(target: unknown) {
        this.callback([{ isIntersecting: true, target }]);
      }
      disconnect() {}
      unobserve() {}
      takeRecords() {
        return [];
      }
    }
    const before = (window as any).IntersectionObserver;
    (window as any).IntersectionObserver = Visible;
    (globalThis as any).IntersectionObserver = Visible;
    onTestFinished(() => {
      (window as any).IntersectionObserver = before;
      (globalThis as any).IntersectionObserver = before;
    });
  };
  const speaking = (playing: boolean) =>
    voiceEvent({
      type: "speaker",
      speaker: {
        running: true,
        playing,
        paused: false,
        queued: playing ? 1 : 0,
      },
    } as NativeVoiceEvent);

  it("has no tab bar: the Talk row takes the message box's place", async () => {
    mounted = await mount({ phone: true, voice: true });
    expect(app().all(".mobile-tabs")).toHaveLength(0);
    expect(
      app()
        .all("nav")
        .map((nav) => nav.getAttribute("aria-label")),
    ).not.toContain("Main navigation");
    const shell = app().find(".app");
    expect(shell.className).toContain("phone");
    expect(shell.getAttribute("data-input")).toBe("voice");
    // The box stays in the page (its draft, its focus) but hidden until ⌨ Type.
    expect(shell.getAttribute("data-composer")).toBe("hidden");
    expect(app().all("form.composer")).toHaveLength(1);
    expect(talk().getAttribute("aria-label")).toBe(
      "Talk: tap for hands-free, hold to dictate",
    );
    expect(app().find(".phone-voice-hint").textContent).toBe(
      "Hold to talk · tap for hands-free",
    );
    // Catch me up takes the row's left place; Dictate, dictation by a plain tap for whoever
    // can't hold Talk, stays for a keyboard or a screen reader (shown once focused).
    expect(
      app()
        .all(".phone-voice button")
        .map((button) => button.textContent),
    ).toEqual(["Catch me up", "", "Type", "Dictate"]);
    expect(app().find(".phone-voice-dictate").className).toContain(
      "sr-only-focusable",
    );
    expect(app().find(".phone-voice-dictate").getAttribute("aria-label")).toBe(
      "Dictate a draft",
    );
    expect(app().find(".phone-voice", "Type")).toBeTruthy();
    // The header: ⋯ opens the sheet (the phone's stylesheet hides the ≡).
    expect(app().all(".topbar .conversation-menu")).toHaveLength(0);
    expect(app().find(".topbar-more").getAttribute("aria-controls")).toBe(
      "twr-sidebar",
    );
  });

  it("starts hands-free at a tap of Talk, in a full-screen sheet that ✕ leaves", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().click(talk());
    expect(app().host.voiceOps).toContain("start:hands-free");
    const [dialog] = sheet();
    expect(dialog.getAttribute("role")).toBe("dialog");
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    const title = app().document.getElementById(
      dialog.getAttribute("aria-labelledby")!,
    );
    expect(title?.textContent).toBe("Hands-free · default");
    // The app behind is inert; focus is in the sheet, on ✕.
    expect((app().find(".app").parentElement as any)?.inert).toBe(true);
    expect(app().document.activeElement?.getAttribute("aria-label")).toBe(
      "Stop hands-free voice",
    );
    // Listening: what you say so far, in large type.
    await voiceEvent({ type: "speechStart" });
    await voiceEvent({ type: "partial", text: "how is the build" });
    expect(dialog.getAttribute("data-state")).toBe("listening");
    expect(app().find(".hands-free-say").textContent).toBe("how is the build");
    await app().click(app().find(".hands-free-close"));
    expect(sheet()).toHaveLength(0);
    expect(app().find(".phone-voice").getAttribute("data-state")).toBe("idle");
  });

  it("makes the whole sheet Quiet while it speaks, but not its buttons", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1" }),
    ]);
    await app().click(talk());
    await speaking(true);
    expect(sheet()[0].getAttribute("data-state")).toBe("speaking");
    expect(app().find(".hands-free-quiet").textContent).toBe(
      "Tap anywhere: Quiet",
    );
    const quiets = () =>
      app().host.voiceOps.filter((op) => op === "speaker:silence").length;
    // The request, one large card with its buttons (no note: it walks).
    const card = app().find(".hands-free-card .attention-card");
    expect(card.textContent).toContain("Run npm test");
    // A tap on its Allow is the card's (its 600 ms guard holds it), never Quiet.
    await app().click(
      app().find(".hands-free-card .attention-options button", "Allow"),
    );
    expect(quiets()).toBe(0);
    expect(app().host.sent).toEqual([]);
    // A tap anywhere else is.
    await app().click(app().find(".hands-free-orb"));
    expect(quiets()).toBe(1);
    await app().click(app().find(".hands-free-quiet"));
    expect(quiets()).toBe(2);
    // Not while it listens: a stray tap does nothing.
    await speaking(false);
    await app().click(app().find(".hands-free-orb"));
    expect(quiets()).toBe(2);
  });

  it("keeps the dock's card from answering while the sheet covers it", async () => {
    mounted = await mount({ phone: true, voice: true });
    // The decision buttons are on screen as soon as they are drawn (the fake DOM has no
    // layout to observe): the guard counts from there.
    class Visible {
      constructor(
        private callback: (
          entries: { isIntersecting: boolean; target: unknown }[],
        ) => void,
      ) {}
      observe(target: unknown) {
        this.callback([{ isIntersecting: true, target }]);
      }
      disconnect() {}
      unobserve() {}
      takeRecords() {
        return [];
      }
    }
    const before = (window as any).IntersectionObserver;
    (window as any).IntersectionObserver = Visible;
    (globalThis as any).IntersectionObserver = Visible;
    onTestFinished(() => {
      (window as any).IntersectionObserver = before;
      (globalThis as any).IntersectionObserver = before;
    });
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1" }),
    ]);
    const armed = () =>
      app()
        .find(".attention-dock .attention-options")
        .getAttribute("data-armed");
    await app().wait(700);
    expect(armed()).toBe("true");
    // Behind the sheet it answers nothing, and its 600 ms start again once it goes.
    await app().click(talk());
    expect(armed()).toBe("false");
    await app().click(app().find(".hands-free-close"));
    expect(armed()).toBe("false");
    await app().wait(700);
    expect(armed()).toBe("true");
  });

  it("dictates at a hold of Talk: what was heard waits in the message box", async () => {
    mounted = await mount({ phone: true, voice: true });
    await pointer(talk(), "pointerdown");
    await app().wait(380);
    expect(app().host.voiceOps).toContain("start:push");
    expect(app().find(".phone-voice").getAttribute("data-state")).toBe(
      "listening",
    );
    await pointer(talk(), "pointerup");
    expect(app().host.voiceOps).toContain("stop");
    await voiceEvent({ type: "final", text: "Run the tests" });
    expect(sheet()).toHaveLength(0);
    // The box shows with the draft to edit and Send; the Talk row stays under it.
    expect(app().find(".app").getAttribute("data-composer")).toBeNull();
    expect(app().box().value).toBe("Run the tests");
    expect(app().host.sent).toEqual([]);
  });

  it("reveals and focuses the worker composer from a voice-first phone preview", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().live("default");
    await app().click(app().find(".crew-chip", "tester"));
    await app().click(app().find("#twr-inspector button", "Open full"));
    expect(app().find(".app").getAttribute("data-composer")).toBeNull();
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message tester directly",
    );
    expect(app().document.activeElement).toBe(app().box());
  });
  it("keeps the composer visible after selecting a recipient without a draft on a phone", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().live(
      "default",
      views.default.map((t) =>
        t.is_orchestrator ? t : { ...t, name: "same" },
      ),
    );
    await app().type("Keep this here");
    const picker = app().find('select[aria-label="Message recipient"]');
    expect(picker.textContent).toContain("same · w2");
    await app().act(async () => {
      Object.assign(picker, { value: "w2" });
      picker.dispatchEvent(new FakeEvent("change", { bubbles: true }));
    });
    expect(app().box().getAttribute("aria-label")).toBe(
      "Message same directly",
    );
    expect(app().box().value).toBe("");
    expect(app().find(".app").getAttribute("data-composer")).toBeNull();
    await app().press("Escape");
    expect(app().box().value).toBe("Keep this here");
  });

  it("shows the message box at ⌨ Type, and keeps that choice on this device", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().click(app().find(".phone-voice button", "Type"));
    const shell = app().find(".app");
    expect(shell.getAttribute("data-input")).toBe("type");
    expect(shell.getAttribute("data-composer")).toBeNull();
    expect(app().document.activeElement).toBe(app().box());
    expect(localStorage.getItem("twr.phone.input")).toBe("type");
    // The full dock is back above the box, with the way back to Talk.
    expect(app().all("[data-voice-talk]")).toHaveLength(0);
    expect(app().all("[data-voice-push]")).toHaveLength(1);
    await mounted.unmount();
    vi.resetModules();
    mounted = await mount({
      phone: true,
      voice: true,
      local: { "twr.phone.input": "type" },
    });
    expect(app().find(".app").getAttribute("data-input")).toBe("type");
    await app().click(app().find('[aria-label="Back to the Talk button"]'));
    expect(app().find(".app").getAttribute("data-input")).toBe("voice");
    expect(app().find(".app").getAttribute("data-composer")).toBe("hidden");
    expect(localStorage.getItem("twr.phone.input")).toBe("voice");
    expect(app().all("[data-voice-talk]")).toHaveLength(1);
  });

  it("keeps hands-free and the briefings in Voice settings while it types", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().click(app().find(".phone-voice button", "Type"));
    // Few buttons beside the message: the way back to Talk, read aloud, Voice settings.
    expect(app().all("form.composer [data-voice-hands-free]")).toHaveLength(0);
    expect(app().all("form.composer [data-voice-catch-up]")).toHaveLength(0);
    expect(app().all("form.composer [data-voice-needs-me]")).toHaveLength(0);
    const items = app()
      .all(
        "form.composer .composer-voice-tools .voice-dock-menu .actions-menu-items button",
      )
      .map((node: FakeElement) => node.textContent);
    for (const label of ["Hands-free", "Catch me up", "What needs me"])
      expect(items.some((text: string) => text.includes(label))).toBe(true);
    await app().click(
      app().find(
        "form.composer .voice-dock-menu .actions-menu-items button",
        "Hands-free",
      ),
    );
    expect(app().host.voiceOps.some((op) => op.startsWith("start:"))).toBe(
      true,
    );
  });

  it("reaches every place the tab bar did", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1" }),
    ]);
    // Chat: the conversation is the one screen.
    expect(app().all(".conversation-scroll")).toHaveLength(1);
    // Needs you: the attention dock's card, its expanded view and the header's badge.
    expect(app().all(".attention-dock .attention-card")).toHaveLength(1);
    await app().click(app().find(".topbar-badge"));
    expect(app().all(".attention-dock.expanded")).toHaveLength(1);
    await app().click(app().find(".topbar-badge"));
    expect(app().all(".attention-dock.expanded")).toHaveLength(0);
    // Threads: the crew strip opens a worker's peek…
    await app().click(app().find(".crew .crew-chip", "builder"));
    expect(app().find("#twr-inspector").getAttribute("aria-label")).toBe(
      "Thread details: builder",
    );
    // …and its scrim closes it.
    await app().click(app().find(".worker-drawer-scrim"));
    expect(app().all("#twr-inspector")).toHaveLength(0);
    // More: ⋯ opens the sidebar as a sheet, the header menu's actions first, then the
    // threads, Manage and Settings.
    const more = app().find(".topbar-more");
    await app().click(more);
    expect(more.getAttribute("aria-expanded")).toBe("true");
    const drawer = app().find("#twr-sidebar");
    expect(drawer.getAttribute("role")).toBe("dialog");
    const actions = app()
      .all("#twr-sidebar .sidebar-action")
      .map((node) => node.textContent);
    expect(actions).toEqual(
      expect.arrayContaining([
        "Show tool calls",
        "Usage limits",
        "New thread",
        "Needs you",
        "Search conversations",
        "Thread grid",
      ]),
    );
    expect(app().all("#twr-sidebar .thread-card")).toHaveLength(2);
    // Its Thread grid (the old Threads tab) closes the sheet and opens the grid.
    await app().click(
      app().find("#twr-sidebar .sidebar-action", "Thread grid"),
    );
    expect(app().find(".app").className).toContain("sidebar-hidden");
    expect(app().all(".thread-grid, .grid")).not.toHaveLength(0);
    await app().click(app().find(".topbar-more"));
    await app().click(app().find("#twr-sidebar .sidebar-action", "Needs you"));
    expect(app().all(".attention-dock.expanded")).toHaveLength(1);
    // Settings and Manage are the sheet's, as they were More's.
    await app().click(app().find(".topbar-more"));
    expect(
      app().find("#twr-sidebar .sidebar-footer button", "Settings"),
    ).toBeTruthy();
    expect(app().find("#twr-sidebar .manage-nav summary").textContent).toBe(
      "Manage",
    );
  });

  it("opens the conversation for a notification's Brief me, Needs you for a tap", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1" }),
    ]);
    const open = (detail: Json) =>
      app().act(async () => {
        window.dispatchEvent(
          new FakeEvent("twr:open-attention", { detail }) as unknown as Event,
        );
      });
    await open({ workspace: "default" });
    await app().settle();
    expect(app().all(".attention-dock.expanded")).toHaveLength(1);
    // Brief me: the orchestrator's conversation (its briefing comes with step 4).
    await open({ workspace: "default", action: "brief" });
    await app().settle();
    expect(app().all(".attention-dock.expanded")).toHaveLength(0);
    expect(app().box().getAttribute("aria-label")).toBe("Message orchestrator");
  });

  it("silently recaps a changed workspace on return and keeps the draft", async () => {
    const said: string[] = [];
    const briefing = vi.fn(() =>
      Promise.resolve({
        workspace: "default",
        kind: "catch_up",
        generated_at: new Date().toISOString(),
        summary: "Builder is working.",
        lines: [
          {
            thread: "w1",
            thread_name: "builder",
            state: "working",
            text: "builder is working.",
          },
        ],
      }),
    );
    mounted = await mount({
      voice: true,
      nativeSay: async (text) => {
        said.push(text);
        return "completed";
      },
      rpc: (method) => (method === "briefing" ? briefing() : undefined),
    });
    await app().live("default");
    await app().type("Keep this draft");
    const visibility = async (state: "hidden" | "visible") =>
      app().act(async () => {
        app().document.visibilityState = state;
        app().document.dispatchEvent(new FakeEvent("visibilitychange"));
      });
    const hide = async () => {
      const clock = vi
        .spyOn(Date, "now")
        .mockReturnValue(Date.now() - 38 * 60000);
      try {
        await visibility("hidden");
      } finally {
        clock.mockRestore();
      }
    };
    await hide();
    await visibility("visible");
    expect(briefing).not.toHaveBeenCalled();
    await hide();
    await visibility("visible");
    // A suspended socket can deliver the first live update after the UI resumes.
    await app().live(
      "default",
      views.default.map((t) =>
        t.id === "w1" ? { ...t, status: "running" } : t,
      ),
    );

    await app().settle();
    expect(briefing).toHaveBeenCalledTimes(1);
    expect(app().find(".away-recap").textContent).toContain(
      "Builder is working.",
    );
    await app().click(app().find(".away-recap button", "Show details"));
    expect(app().find(".away-update").textContent).toContain("Peek");
    await app().click(app().find(".away-recap button", "Dismiss"));
    expect(app().all(".away-recap")).toHaveLength(0);
    expect(app().box().value).toBe("Keep this draft");
    expect(said).toEqual([]);
  });

  it("clears briefings when a reset or switch starts a new orchestrator conversation", async () => {
    const said: string[] = [];
    let briefings = 0;
    mounted = await mount({
      phone: true,
      voice: true,
      // Each line is still being said: the first briefing is mid-read at the reset.
      nativeSay: (text) => {
        said.push(text);
        return new Promise(() => {});
      },
      rpc: (method) => {
        if (method !== "briefing") return undefined;
        briefings++;
        return Promise.resolve({
          workspace: "default",
          kind: "catch_up",
          generated_at: `2026-12-04T10:0${briefings}:00Z`,
          summary: `Briefing ${briefings}.`,
          lines: [
            {
              thread: "w1",
              thread_name: "web",
              state: "working",
              text: "web is working.",
            },
          ],
          counts: { waiting: 0, working: 1, failed: 0, finished: 0, idle: 0 },
        });
      },
    });
    // The transcript's rows are drawn by a virtualizer this DOM gives no size, so the
    // conversation's rows show by its empty state: there while it has none.
    const empty = () =>
      app()
        .all(".content-column .empty")
        .some((n) => n.textContent.includes("What are we building?"));
    const reading = () =>
      app()
        .all(".phone-mini-voice")
        .map((n) => n.querySelector(".phone-mini-line")?.textContent);
    const catchUp = () =>
      app().click(app().find(".phone-voice-side", "Catch me up"));
    expect(empty()).toBe(true);
    await catchUp();
    // The briefing is the conversation's one row, and is being read.
    expect(empty()).toBe(false);
    expect(said).toEqual(["Briefing 1."]);
    expect(reading()).toEqual(["“Briefing 1.”"]);
    // A reset (`/clear`, `twr orchestrator reset`) or switch, here or from another client:
    // the orchestrator is a new thread, its conversation a new one.
    await app().live("default", [
      thread({ id: "orch-new", name: "orchestrator", is_orchestrator: true }),
      ...views.default.filter((t) => !t.is_orchestrator),
    ]);
    expect(empty()).toBe(true);
    // The one being read stopped, its bar gone, and nothing more of it said.
    expect(reading()).toEqual([]);
    expect(said).toEqual(["Briefing 1."]);
    // One asked in the new conversation shows and reads as before.
    await catchUp();
    expect(empty()).toBe(false);
    expect(said).toEqual(["Briefing 1.", "Briefing 2."]);
    expect(reading()).toEqual(["“Briefing 2.”"]);
    // Another update of the same orchestrator keeps it.
    await app().live("default", [
      thread({ id: "orch-new", name: "orchestrator", is_orchestrator: true }),
      ...views.default.filter((t) => !t.is_orchestrator),
    ]);
    expect(empty()).toBe(false);
    expect(reading()).toEqual(["“Briefing 2.”"]);
  });

  it("drops a briefing whose answer comes after the orchestrator conversation was reset", async () => {
    const said: string[] = [];
    let answer!: (value: Json) => void;
    mounted = await mount({
      phone: true,
      voice: true,
      nativeSay: (text) => {
        said.push(text);
        return new Promise(() => {});
      },
      rpc: (method) =>
        method === "briefing"
          ? new Promise<Json>((resolve) => (answer = resolve))
          : undefined,
    });
    const empty = () =>
      app()
        .all(".content-column .empty")
        .some((n) => n.textContent.includes("What are we building?"));
    await app().click(app().find(".phone-voice-side", "Catch me up"));
    // Asked: its block waits for the hub's answer.
    expect(empty()).toBe(false);
    await app().live("default", [
      thread({ id: "orch-new", name: "orchestrator", is_orchestrator: true }),
      ...views.default.filter((t) => !t.is_orchestrator),
    ]);
    expect(empty()).toBe(true);
    await app().act(async () =>
      answer({
        workspace: "default",
        kind: "catch_up",
        generated_at: "2026-12-04T10:01:00Z",
        summary: "Late.",
        lines: [],
        counts: { waiting: 0, working: 0, failed: 0, finished: 0, idle: 0 },
      }),
    );
    await app().settle();
    // Neither shown in the new conversation nor read.
    expect(empty()).toBe(true);
    expect(said).toEqual([]);
    expect(app().all(".phone-mini-voice")).toHaveLength(0);
  });

  it("starts hands-free only at a tap that stays on Talk", async () => {
    mounted = await mount({ phone: true, voice: true });
    const ops = () =>
      app().host.voiceOps.filter((op) => op.startsWith("start"));
    // Dragged off before the hold: no tap, no hold, and its click does nothing.
    await pointer(talk(), "pointerdown");
    await pointer(talk(), "pointermove", { clientX: 40, clientY: 0 });
    await pointer(talk(), "pointerup", { clientX: 40, clientY: 0 });
    await app().click(talk());
    await app().wait(400);
    expect(ops()).toEqual([]);
    expect(sheet()).toHaveLength(0);
    // A slow drag that wanders a few points at a time never becomes dictation either.
    await pointer(talk(), "pointerdown");
    await pointer(talk(), "pointermove", { clientX: 8, clientY: 0 });
    await pointer(talk(), "pointermove", { clientX: 16, clientY: 0 });
    await app().wait(400);
    await pointer(talk(), "pointerup", { clientX: 16, clientY: 0 });
    await app().click(talk());
    expect(ops()).toEqual([]);
    // Lifted where it came down: hands-free, once (its click is the same tap).
    await pointer(talk(), "pointerdown");
    await pointer(talk(), "pointerup");
    await app().click(talk());
    expect(ops()).toEqual(["start:hands-free"]);
    expect(sheet()).toHaveLength(1);
  });

  it("never starts hands-free from a touch that began while it spoke", async () => {
    mounted = await mount({ phone: true, voice: true });
    await speaking(true);
    await pointer(talk(), "pointerdown");
    // The reply ends before the finger lifts: the touch was a Quiet, now with nothing to quiet.
    await speaking(false);
    await pointer(talk(), "pointerup");
    await app().click(talk());
    await app().wait(400);
    expect(app().host.voiceOps.filter((op) => op.startsWith("start"))).toEqual(
      [],
    );
    expect(sheet()).toHaveLength(0);
    // While it speaks, a tap is Quiet.
    await speaking(true);
    await pointer(talk(), "pointerdown");
    await pointer(talk(), "pointerup");
    await app().click(talk());
    expect(app().host.voiceOps).toContain("speaker:silence");
    expect(sheet()).toHaveLength(0);
  });

  it("cancels a hold dragged off Talk, lost by the system, or outlived by the button", async () => {
    mounted = await mount({ phone: true, voice: true });
    /** What the microphone was told since the last push to talk started. */
    const sinceStart = () => {
      const ops = app().host.voiceOps;
      return ops.slice(ops.lastIndexOf("start:push") + 1);
    };
    const idle = () =>
      app().find(".phone-voice").getAttribute("data-state") === "idle";
    // Slid off before letting go: cancelled, nothing transcribed.
    await pointer(talk(), "pointerdown");
    await app().wait(380);
    expect(app().host.voiceOps).toContain("start:push");
    await pointer(talk(), "pointermove", { clientX: 60, clientY: -60 });
    await pointer(talk(), "pointerup", { clientX: 60, clientY: -60 });
    expect(sinceStart()).toEqual(["cancel"]);
    expect(idle()).toBe(true);
    // The system takes the touch (a scroll, a call): cancelled.
    await pointer(talk(), "pointerdown");
    await app().wait(380);
    expect(sinceStart()).toEqual([]);
    await pointer(talk(), "lostpointercapture");
    expect(sinceStart()).toEqual(["cancel"]);
    expect(idle()).toBe(true);
    // A second finger's lift is not the first's.
    await pointer(talk(), "pointerdown");
    await app().wait(380);
    await pointer(talk(), "pointerdown", { pointerId: 2 });
    await pointer(talk(), "pointerup", { pointerId: 2 });
    expect(sinceStart()).toEqual([]);
    await pointer(talk(), "pointerup");
    expect(sinceStart()).toEqual(["stop"]);
    // A press whose button goes (⌨ Type, a turn past 800 points) leaves no timer behind:
    // nothing starts after it.
    const starts = app().host.voiceOps.length;
    await pointer(talk(), "pointerdown");
    await app().click(app().find(".phone-voice button", "Type"));
    await app().wait(400);
    expect(app().host.voiceOps.slice(starts)).not.toContain("start:push");
  });

  it("dictates by Dictate's plain taps, for a keyboard or a screen reader", async () => {
    mounted = await mount({ phone: true, voice: true });
    const dictate = () => app().find(".phone-voice-dictate");
    await app().click(dictate(), { detail: 0 });
    expect(app().host.voiceOps).toContain("start:push");
    expect(dictate().getAttribute("aria-pressed")).toBe("true");
    expect(dictate().getAttribute("aria-label")).toBe(
      "Stop dictating: add it to the message box",
    );
    await app().click(dictate(), { detail: 0 });
    expect(app().host.voiceOps).toContain("stop");
    await voiceEvent({ type: "final", text: "Check the logs" });
    expect(app().box().value).toBe("Check the logs");
    expect(sheet()).toHaveLength(0);
  });

  it("answers a sheet's request only from a press that began once it was armed", async () => {
    const answers: Json[] = [];
    mounted = await mount({
      phone: true,
      voice: true,
      rpc: (method, params) => {
        if (method === "attention.respond") {
          answers.push(params);
          return Promise.resolve({});
        }
      },
    });
    visibleButtons();
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1" }),
    ]);
    await app().click(talk());
    const allow = () =>
      app().find(".hands-free-card .attention-options button", "Allow");
    // No number keys on the sheet's card.
    expect(allow().getAttribute("aria-keyshortcuts")).toBeNull();
    expect(
      app()
        .find(".hands-free-card .attention-card")
        .getAttribute("aria-keyshortcuts"),
    ).toBeNull();
    await app().wait(700);
    await app().act(
      async () =>
        void press(app().find(".hands-free-card .attention-card"), "1"),
    );
    expect(answers).toEqual([]);
    // The card arms afresh: a new revision of the request.
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1", revision: 2 }),
    ]);
    await app().wait(350);
    // Down before 600 ms, up after: the finger came down before the guard let go.
    await pointer(allow(), "pointerdown");
    expect(
      app()
        .find(".hands-free-card .attention-options")
        .getAttribute("data-armed"),
    ).toBe("false");
    await app().wait(400);
    expect(
      app()
        .find(".hands-free-card .attention-options")
        .getAttribute("data-armed"),
    ).toBe("true");
    await app().click(allow());
    expect(answers).toEqual([]);
    // A press that begins armed answers.
    await pointer(allow(), "pointerdown");
    await app().click(allow());
    expect(answers).toMatchObject([
      { attn_id: "a1", revision: 2, answer: "allow" },
    ]);
  });

  it("lets a keyboard or a screen reader answer the sheet's armed request", async () => {
    const answers: Json[] = [];
    mounted = await mount({
      phone: true,
      voice: true,
      rpc: (method, params) => {
        if (method === "attention.respond") {
          answers.push(params);
          return Promise.resolve({});
        }
      },
    });
    visibleButtons();
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1" }),
    ]);
    await app().click(talk());
    const allow = () =>
      app().find(".hands-free-card .attention-options button", "Allow");
    // An earlier unarmed tap that never lifted on it holds no later key.
    await pointer(allow(), "pointerdown");
    await app().wait(700);
    await app().act(async () => void press(allow(), "Enter"));
    await app().click(allow(), { detail: 0 });
    expect(answers).toMatchObject([{ attn_id: "a1", answer: "allow" }]);
  });

  it("ends hands-free before Review in message box, which then shows the words", async () => {
    const calls: Json[] = [];
    mounted = await mount({
      phone: true,
      voice: true,
      rpc: (method, params) => {
        if (method === "say") {
          calls.push(params);
          return Promise.resolve({ action: "confirm" });
        }
      },
    });
    await app().click(talk());
    expect(sheet()).toHaveLength(1);
    await voiceEvent({ type: "speechStart" });
    await voiceEvent({ type: "final", text: "allow it" });
    expect(calls).toHaveLength(1);
    const review = app().find(
      ".hands-free-sheet button",
      "Review in message box",
    );
    await app().click(review);
    // Hands-free is over: no sheet, the page no longer inert, the microphone let go.
    expect(sheet()).toHaveLength(0);
    expect(app().find(".phone-voice").getAttribute("data-state")).toBe("idle");
    expect((app().find(".app").parentElement as any)?.inert).toBeFalsy();
    // The words wait in the message box, which shows and has the focus.
    expect(app().find(".app").getAttribute("data-composer")).toBeNull();
    expect(app().box().value).toBe("allow it");
    expect(app().document.activeElement).toBe(app().box());
    expect(calls).toHaveLength(1);
  });

  it("stacks a dialog over the sheet: the dialog answers, then the sheet again", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().click(talk());
    const [hands] = sheet();
    // A dialog opened from the sheet (here a form from the ⋯ actions' code path): one
    // rendered inside the app, which the sheet made inert.
    const { openModalLayer } = await import("../shared/a11y");
    const scrim = app().document.createElement("div");
    const dialog = app().document.createElement("div");
    scrim.appendChild(dialog);
    app().find(".work-area").appendChild(scrim);
    const appRoot = app().find(".app").parentElement as any;
    expect(appRoot.inert).toBe(true);
    let close!: () => void;
    await app().act(async () => {
      close = openModalLayer(dialog as any, scrim as any);
    });
    // The dialog's ancestors are reachable; the sheet, now under it, is not.
    expect(appRoot.inert).toBe(false);
    expect((scrim as any).inert).toBeFalsy();
    expect((hands as any).inert).toBe(true);
    await app().act(async () => close());
    expect((hands as any).inert).toBe(false);
    expect(appRoot.inert).toBe(true);
    scrim.remove();
  });

  it("makes the worker peek modal, and Esc or back steps back through it", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().live("default", views.default, [
      request({ attn_id: "a1", thread: "w1" }),
    ]);
    const escape = async () => {
      let event!: FakeEvent;
      await app().act(async () => {
        event = new FakeEvent("keydown", {
          key: "Escape",
          bubbles: true,
          cancelable: true,
          isTrusted: false,
        });
        app().document.dispatchEvent(event);
      });
      await app().settle();
      return event.defaultPrevented;
    };
    const chip = () => app().find(".crew .crew-chip", "builder");
    await app().click(chip());
    const peek = app().find("#twr-inspector");
    expect(peek.getAttribute("role")).toBe("dialog");
    expect(peek.getAttribute("aria-modal")).toBe("true");
    expect(peek.getAttribute("data-sheet")).toBe("true");
    // The page behind is inert; the scrim, which closes it, is not.
    expect((app().find(".content-column") as any).inert).toBe(true);
    expect((app().find(".worker-drawer-scrim") as any).inert).toBeFalsy();
    // Back (a cancelable Esc at the document): the peek closes, and back goes no further.
    expect(await escape()).toBe(true);
    expect(app().all("#twr-inspector")).toHaveLength(0);
    expect((app().find(".content-column") as any).inert).toBeFalsy();
    // Needs you expanded: closed by it too.
    await app().click(app().find(".topbar-badge"));
    expect(app().all(".attention-dock.expanded")).toHaveLength(1);
    expect(await escape()).toBe(true);
    expect(app().all(".attention-dock.expanded")).toHaveLength(0);
    // Another page: back to the conversation.
    await app().click(app().find(".topbar-more"));
    await app().click(
      app().find("#twr-sidebar .sidebar-action", "Thread grid"),
    );
    expect(await escape()).toBe(true);
    expect(app().all(".thread-grid, .grid")).toHaveLength(0);
    // Nothing left to step back from: back leaves the app.
    expect(await escape()).toBe(false);
  });

  it("closes a worker's peek for a notification's tap or Brief me", async () => {
    mounted = await mount({ phone: true, voice: true });
    await app().click(app().find(".crew .crew-chip", "builder"));
    expect(app().all("#twr-inspector")).toHaveLength(1);
    await app().act(async () => {
      window.dispatchEvent(
        new FakeEvent("twr:open-attention", {
          detail: { workspace: "default", action: "brief" },
        }) as unknown as Event,
      );
    });
    await app().settle();
    expect(app().all("#twr-inspector")).toHaveLength(0);
    expect((app().find(".content-column") as any).inert).toBeFalsy();
  });

  it("keeps the message box while it has focus, and skips to Talk while it is hidden", async () => {
    mounted = await mount({ phone: true, voice: true });
    const shell = () => app().find(".app");
    expect(app().find(".skip-link").textContent).toBe("Skip to Talk button");
    await app().click(app().find(".skip-link"));
    expect(app().document.activeElement).toBe(talk());
    // A dictated draft shows the box; backspaced away while editing, it stays.
    await app().click(app().find(".phone-voice-dictate"), { detail: 0 });
    await app().click(app().find(".phone-voice-dictate"), { detail: 0 });
    await voiceEvent({ type: "final", text: "x" });
    expect(shell().getAttribute("data-composer")).toBeNull();
    expect(app().document.activeElement).toBe(app().box());
    await app().act(async () => {
      app()
        .box()
        .dispatchEvent(new FakeEvent("focusin", { bubbles: true }));
    });
    await app().replace("");
    await app().settle();
    expect(shell().getAttribute("data-composer")).toBeNull();
    expect(app().find(".skip-link").textContent).toBe(
      "Skip to message composer",
    );
    // Focus elsewhere, empty: the Talk row has the thumb zone again.
    await app().act(async () => {
      app()
        .box()
        .dispatchEvent(
          new FakeEvent("focusout", { bubbles: true, relatedTarget: talk() }),
        );
    });
    await app().settle();
    expect(shell().getAttribute("data-composer")).toBe("hidden");
  });

  it("puts the message box before the Talk row, as they are seen", async () => {
    mounted = await mount({ phone: true, voice: true });
    const zone = () =>
      app()
        .all("form.composer, .voice-dock")
        .map((node) =>
          node.className.split(" ").includes("composer") ? "box" : "voice",
        );
    expect(zone()).toEqual(["box", "voice"]);
    await app().click(app().find(".phone-voice button", "Type"));
    // Typing, the dock is in the box: its state at the foot, its tools beside Upload and
    // push to talk beside Send.
    expect(zone()).toEqual(["box", "voice"]);
    expect(app().all("form.composer .voice-dock.in-composer")).toHaveLength(1);
    expect(
      app().all("form.composer .composer-voice-tools .phone-voice-back"),
    ).toHaveLength(1);
    expect(
      app().all("form.composer .composer-actions [data-voice-push]"),
    ).toHaveLength(1);
  });

  it("lays a half-open foldable's panes out as a tablet", async () => {
    mounted = await mount({ phone: true, voice: true, fold: "vertical" });
    expect(app().find(".app").className).not.toContain("phone");
    expect(app().all("[data-voice-talk]")).toHaveLength(0);
  });

  it("keeps the desktop's layout on a tablet", async () => {
    mounted = await mount({ mobile: true, voice: true });
    const shell = app().find(".app");
    expect(shell.className).not.toContain("phone");
    expect(shell.getAttribute("data-composer")).toBeNull();
    expect(app().all("[data-voice-talk]")).toHaveLength(0);
    expect(app().all("[data-voice-push]")).toHaveLength(1);
    expect(app().all(".topbar-drawer")).toHaveLength(1);
    expect(app().all(".topbar .conversation-menu")).toHaveLength(1);
  });
});

describe("the sentence read aloud, in the conversation", () => {
  afterEach(async () => {
    await mounted.unmount();
  });
  const reply = (seq: number, text: string): Json => ({
    id: `orch:${seq}`,
    thread: "orch",
    seq,
    turn: 1,
    ts: "2026-12-01T10:00:00Z",
    kind: "agent.text",
    data: { text },
  });
  const transcript = [
    {
      id: "orch:1",
      thread: "orch",
      seq: 1,
      turn: 1,
      ts: "2026-12-01T10:00:00Z",
      kind: "turn.started",
      data: { from: "user", prompt: "How is it going?" },
    },
    reply(
      2,
      "The api tests pass. **Web** is ready to push.\n\nShall I push it now?",
    ),
    reply(3, "Also: the docs build is green."),
  ];
  /** The builder's conversation, in its deep dive. */
  const workerTranscript = [
    {
      ...reply(11, "Tests pass on the builder. Shall I push the branch?"),
      id: "w1:11",
      thread: "w1",
    },
  ];
  /** The Highlight API (Chromium, Safari 17.2), on the page the app runs in. */
  const highlights = () => {
    const registry = new Map<string, any>();
    const g = globalThis as any;
    g.CSS = { highlights: registry };
    g.Highlight = class {
      ranges: any[];
      constructor(...ranges: any[]) {
        this.ranges = ranges;
      }
    };
    (app().document as any).createRange = (): any => ({
      setStart(node: any, offset: number) {
        this.start = { node, offset };
      },
      setEnd(node: any, offset: number) {
        this.end = { node, offset };
      },
      getBoundingClientRect: () => ({ top: 0, bottom: 0, height: 0 }),
    });
    onTestFinished(() => {
      delete g.CSS;
      delete g.Highlight;
    });
    /** The words highlighted now, and the message they are in. */
    return () => {
      const range = registry.get("twr-reading")?.ranges[0];
      if (!range) return undefined;
      let words = "";
      let on = false;
      const walk = (node: any) => {
        for (const child of node.childNodes) {
          if (child.nodeType === 3) {
            const from = child === range.start.node ? range.start.offset : 0;
            if (child === range.start.node) on = true;
            const to =
              child === range.end.node ? range.end.offset : child.data.length;
            if (on) words += child.data.slice(from, to);
            if (child === range.end.node) on = false;
          } else walk(child);
        }
      };
      const article = range.start.node.parentElement.closest("article");
      walk(article);
      return words;
    };
  };
  const desktop = async () => {
    vi.resetModules();
    // The conversation's rows are drawn only in a scroller with a height: the fake DOM's
    // has one here.
    const create = FakeDocument.prototype.createElement;
    FakeDocument.prototype.createElement = function (
      this: FakeDocument,
      ...args: Parameters<typeof create>
    ) {
      const element = create.apply(this, args);
      let own = 0;
      Object.defineProperty(element, "clientHeight", {
        configurable: true,
        get: () =>
          String(element.className).includes("conversation-scroll") ? 800 : own,
        set: (value: number) => {
          own = value;
        },
      });
      return element;
    };
    onTestFinished(() => {
      FakeDocument.prototype.createElement = create;
    });
    mounted = await mount({
      speaker: true,
      voice: true,
      rpc: (method, params) =>
        method === "thread.transcript"
          ? Promise.resolve({
              events: params.thread === "w1" ? workerTranscript : transcript,
              turn: 1,
              more: false,
            })
          : undefined,
    });
  };
  /** This computer's speaker, as desktop/voice.ts reports it. */
  const reads = (reading?: Json, playing = !!reading) =>
    app().act(async () =>
      app().host.emit({
        type: "voice-speaker",
        speaker: {
          running: true,
          active: true,
          device: "computer",
          name: "desktop",
          playing,
          paused: false,
          queued: 0,
          ...(reading ? { reading: { workspace: "default", ...reading } } : {}),
        },
      } as DesktopEvent),
    );

  it("highlights the utterance the speaker says, one after another, without redrawing the conversation", async () => {
    await desktop();
    const highlighted = highlights();
    await app().settle();
    const at = (chunk: number, text: string) =>
      reads({ thread: "orch", seq: 2, chunk, of: 2, text });
    await at(1, "The api tests pass. Web is ready to push.");
    await app().settle();
    expect(highlighted()).toBe("The api tests pass. Web is ready to push.");
    // The dock says the sentence, not the start of the message.
    expect(app().find(".voice-dock-detail").textContent).toBe(
      "“The api tests pass. Web is ready to push.”",
    );
    const before = renders.conversation;
    const app0 = renders.app;
    await at(2, "Shall I push it now?");
    await app().settle();
    expect(highlighted()).toBe("Shall I push it now?");
    expect(app().find(".voice-dock-detail").textContent).toBe(
      "“Shall I push it now?”",
    );
    // Neither the conversation nor App drew again for it: the message marks it alone.
    expect(renders.conversation - before).toBe(0);
    expect(renders.app - app0).toBe(0);
    // Words that are not in it (the speaker's own, an older message's): nothing.
    await at(2, "Something this message never says at all.");
    await app().settle();
    expect(highlighted()).toBeUndefined();
    // The reading over: nothing stays highlighted.
    await at(1, "Also: the docs build is green.");
    await reads({
      thread: "orch",
      seq: 3,
      chunk: 1,
      of: 1,
      text: "Also: the docs build is green.",
    });
    await app().settle();
    expect(highlighted()).toBe("Also: the docs build is green.");
    await reads(undefined);
    await app().settle();
    expect(highlighted()).toBeUndefined();
    expect(app().find(".voice-dock").getAttribute("data-state")).not.toBe(
      "speaking",
    );
  });

  it("highlights a worker's message read in its deep dive (/read N there)", async () => {
    await desktop();
    const highlighted = highlights();
    await app().talkTo("builder");
    await app().settle();
    await reads({
      thread: "w1",
      seq: 11,
      chunk: 2,
      of: 2,
      text: "Shall I push the branch?",
    });
    await app().settle();
    expect(highlighted()).toBe("Shall I push the branch?");
    // The orchestrator's message, read meanwhile, isn't on screen: nothing.
    await reads({
      thread: "orch",
      seq: 2,
      chunk: 2,
      of: 2,
      text: "Shall I push it now?",
    });
    await app().settle();
    expect(highlighted()).toBeUndefined();
  });

  it("marks the sentence's block where the browser has no Highlight API", async () => {
    await desktop();
    await reads({
      thread: "orch",
      seq: 2,
      chunk: 2,
      of: 2,
      text: "Shall I push it now?",
    });
    await app().settle();
    expect(
      app()
        .all("[data-reading-sentence]")
        .map((node) => node.textContent),
    ).toEqual(["Shall I push it now?"]);
    await reads(undefined);
    await app().settle();
    expect(app().all("[data-reading-sentence]")).toHaveLength(0);
  });
});

describe("a phone's voice controls", () => {
  beforeEach(() => {
    vi.resetModules();
  });
  afterEach(async () => {
    await mounted.unmount();
  });
  /** The adapter's `phone` (mobile/src/voice.ts), recording what it is told. */
  const fakePhone = (caps: Json = {}) => {
    const calls: string[] = [];
    let remote: ((command: string, source: string) => void) | undefined;
    let background:
      ((state: { background: boolean; kept: boolean }) => void) | undefined;
    let capabilities = {
      background: true,
      backgroundEnabled: false,
      backgroundActive: false,
      headsetControls: true,
      headsetLongPress: false,
      haptics: true,
      liveActivity: true,
      ...caps,
    };
    const phone = {
      calls,
      capabilities: async () => capabilities,
      setBackground: async (enabled: boolean) => {
        calls.push(`background:${enabled}`);
        capabilities = { ...capabilities, backgroundEnabled: enabled };
        return capabilities;
      },
      show: (status: Json) =>
        calls.push(`show:${status.state}:${status.waiting}`),
      haptic: (kind: string) => calls.push(`haptic:${kind}`),
      liveActivity: {
        start: async (status: Json) => {
          calls.push(`activity:start:${status.state}`);
          return true;
        },
        update: (status: Json) =>
          calls.push(`activity:update:${status.state}:${status.waiting}`),
        end: () => calls.push("activity:end"),
      },
      onRemote: (callback: typeof remote) => {
        remote = callback;
        return () => (remote = undefined);
      },
      onBackground: (callback: typeof background) => {
        background = callback;
        return () => (background = undefined);
      },
      keepsInBackground: () => false,
      press: (command: string) =>
        app().act(async () => remote?.(command, "media")),
      leave: (state: { background: boolean; kept: boolean }) =>
        app().act(async () => background?.(state)),
    };
    return phone;
  };
  const voiceEvent = async (event: NativeVoiceEvent) => {
    await app().act(async () => app().host.voiceEvent(event));
    await app().settle();
  };
  const speaker = (running: boolean, playing = false) =>
    voiceEvent({
      type: "speaker",
      speaker: { running, playing, paused: false, queued: 0 },
    } as NativeVoiceEvent);
  const talk = () => app().find("[data-voice-talk]");
  const sheet = () => app().all(".hands-free-sheet");
  const handsFreeStarts = () =>
    app().host.voiceOps.filter((op) => op === "start:hands-free").length;

  it("tells the phone the dock's state and what waits, with a haptic as it changes", async () => {
    const phone = fakePhone();
    mounted = await mount({ phone: true, voice: true, nativePhone: phone });
    expect(phone.calls).toContain("show:idle:0");
    await app().live("default", views.default, [
      {
        attn_id: "a1",
        thread: "w1",
        revision: 1,
        reason: "permission",
        summary: "Run npm test",
        options: ["allow", "deny"],
      },
    ]);
    expect(phone.calls).toContain("show:idle:1");
    // Hands-free: listening, its haptic once, the Live Activity started for it.
    phone.calls.length = 0;
    await app().click(talk());
    await app().settle();
    expect(phone.calls).toContain("show:listening:1");
    expect(phone.calls.filter((c) => c === "haptic:listening")).toHaveLength(1);
    expect(phone.calls).toContain("activity:start:listening");
    // Speaking: told, and a tap is Quiet with a tick.
    await speaker(true, true);
    expect(phone.calls).toContain("show:speaking:1");
    expect(phone.calls).toContain("activity:update:speaking:1");
    phone.calls.length = 0;
    await app().click(app().find(".hands-free-quiet"));
    expect(phone.calls).toContain("haptic:tick");
    // No haptic for a render that changes nothing.
    phone.calls.length = 0;
    await app().settle();
    expect(phone.calls.filter((c) => c.startsWith("haptic"))).toEqual([]);
    // ✕ ends hands-free, and the Live Activity with it.
    await speaker(true, false);
    await app().click(app().find(".hands-free-close"));
    expect(sheet()).toHaveLength(0);
    expect(phone.calls).toContain("activity:end");
  });

  it("hands the headset's buttons to the dock, only while voice is on and twr is on screen", async () => {
    const phone = fakePhone();
    mounted = await mount({ phone: true, voice: true, nativePhone: phone });
    // No voice session: a press does nothing.
    await phone.press("togglePlayPause");
    await app().settle();
    expect(handsFreeStarts()).toBe(0);
    // Reading aloud is on (the speaker runs): play/pause starts hands-free…
    await speaker(true);
    await phone.press("togglePlayPause");
    await app().settle();
    expect(handsFreeStarts()).toBe(1);
    expect(sheet()).toHaveLength(1);
    // …and ends it, the Live Activity with it.
    await phone.press("togglePlayPause");
    await app().settle();
    expect(sheet()).toHaveLength(0);
    expect(phone.calls).toContain("activity:end");
    // A bare play never starts it.
    await phone.press("play");
    await app().settle();
    expect(handsFreeStarts()).toBe(1);
    // While twr speaks, play/pause is Quiet.
    await speaker(true, true);
    await phone.press("togglePlayPause");
    await app().settle();
    expect(app().host.voiceOps).toContain("speaker:silence");
    expect(handsFreeStarts()).toBe(1);
    // Off the screen nothing starts listening, even a moment after it fell silent.
    await speaker(true, false);
    await phone.leave({ background: true, kept: true });
    await phone.press("togglePlayPause");
    await app().settle();
    expect(handsFreeStarts()).toBe(1);
  });

  it("says once twr is back that voice stopped as it left the screen", async () => {
    const phone = fakePhone();
    mounted = await mount({ phone: true, voice: true, nativePhone: phone });
    await app().click(talk());
    await app().settle();
    await phone.leave({ background: true, kept: false });
    // The adapter ended the session there.
    await voiceEvent({
      type: "error",
      message: "Voice mode stops while twr is in the background",
    });
    // Nothing is shown off the screen: only once it is back.
    expect(
      app()
        .all(".voice-problem")
        .map((n) => n.textContent),
    ).not.toContain(
      "Voice stopped when twr left the screen · Settings › Voice can keep it on",
    );
    await phone.leave({ background: false, kept: false });
    await app().settle();
    expect(
      app()
        .all(".voice-problem")
        .map((n) => n.textContent),
    ).toContain(
      "Voice stopped when twr left the screen · Settings › Voice can keep it on",
    );
    await app().click(app().find(".voice-bar button", "Dismiss"));
    expect(
      app()
        .all(".voice-problem")
        .map((n) => n.textContent),
    ).not.toContain(
      "Voice stopped when twr left the screen · Settings › Voice can keep it on",
    );
  });

  it("cancels a spoken approval and ends the Live Activity once hands-free fails (voice ended on the phone)", async () => {
    const phone = fakePhone();
    const calls: { method: string; params: Json }[] = [];
    const proposal = {
      token: "tok-1",
      attn_id: "a1",
      revision: 1,
      thread: "w1",
      thread_name: "web",
      reason: "permission",
      option: "allow",
      verb: "allow",
      readback: "web wants to run npm test. Say confirm allow, or never mind.",
      confirm_phrase: "confirm allow",
      expires_at: "2026-12-04T10:00:20Z",
      window_ms: 20_000,
    };
    mounted = await mount({
      phone: true,
      voice: true,
      nativePhone: phone,
      // A phone whose voice support names its utterances: spoken approvals can be on.
      voiceStatus: async () => ({
        available: true,
        local: true,
        utterances: true,
      }),
      // The read-back is still being said when voice ends.
      nativeSay: () => new Promise(() => {}),
      local: { "twr.voice.spokenApprovals": "1" },
      rpc: (method, params) => {
        if (!method.startsWith("voice.") && method !== "say") return undefined;
        calls.push({ method, params });
        if (method === "voice.session")
          return Promise.resolve({ session: "s-1" });
        if (method === "say")
          return Promise.resolve({ action: "confirm", proposal });
        return Promise.resolve({});
      },
    });
    await app().live("default", views.default, [
      {
        attn_id: "a1",
        thread: "w1",
        revision: 1,
        reason: "permission",
        summary: "Run npm test",
        options: ["allow", "deny"],
      },
    ]);
    await app().click(talk());
    await app().settle();
    expect(phone.calls).toContain("activity:start:listening");
    await voiceEvent({ type: "speechStart", utterance: 1 });
    await voiceEvent({ type: "final", text: "allow it", utterance: 1 });
    expect(calls.find((c) => c.method === "say")?.params.voice_confirm).toEqual(
      { session: "s-1" },
    );
    expect(app().find(".phone-voice").getAttribute("data-state")).toBe(
      "confirming",
    );
    // The adapter ends voice natively (the background setting turned off, a call): the
    // session fails, but the sheet stays to say so.
    phone.calls.length = 0;
    await voiceEvent({ type: "error", message: "Voice ended" });
    // Cancelled at the hub, and the session let go.
    expect(calls.slice(-2)).toEqual([
      { method: "voice.cancel", params: { token: "tok-1", session: "s-1" } },
      { method: "voice.session_end", params: { session: "s-1" } },
    ]);
    expect(app().find(".phone-voice").getAttribute("data-state")).not.toBe(
      "confirming",
    );
    expect(phone.calls).toContain("activity:end");
    // The headset starts hands-free again (it doesn't end the failed one), with a new
    // spoken-approvals session.
    await speaker(true);
    const starts = handsFreeStarts();
    await phone.press("togglePlayPause");
    await app().settle();
    expect(handsFreeStarts()).toBe(starts + 1);
    expect(calls.filter((c) => c.method === "voice.session")).toHaveLength(2);
  });

  it("shows the sentence being read in the hands-free sheet", async () => {
    const phone = fakePhone();
    mounted = await mount({ phone: true, voice: true, nativePhone: phone });
    await app().click(talk());
    await voiceEvent({ type: "speechStart" });
    await voiceEvent({ type: "partial", text: "is web ready" });
    expect(app().find(".hands-free-say").textContent).toBe("is web ready");
    // The gateway's speaker says what it reads, sentence by sentence.
    const reading = (text: string) =>
      app().act(async () =>
        app().host.emit({
          type: "voice-device-speaker",
          speaker: {
            running: true,
            playing: true,
            paused: false,
            queued: 0,
            reading: { thread: "orch", seq: 9, chunk: 1, of: 2, text },
          },
        } as unknown as DesktopEvent),
      );
    await voiceEvent({ type: "final", text: "is web ready" });
    await speaker(true, true);
    await reading("Web is ready to push, and its checks are green.");
    await app().settle();
    expect(app().find(".hands-free-say").textContent).toBe(
      "“Web is ready to push, and its checks are green.”",
    );
    await reading("Shall I push it?");
    await app().settle();
    expect(app().find(".hands-free-say").textContent).toBe(
      "“Shall I push it?”",
    );
  });
});

// Browser-only fixture for decision-feed-qa.mjs: the real App over a disposable host, with a
// hub that has requests, land cards and activity (or, with `?old-hub`, none of them).
import { createRoot } from "react-dom/client";
import App from "../../shared/App";
import { EditorSessionsProvider } from "../../shared/editors";
import { initializeLayout } from "../../shared/layoutPreferences";
import type {
  Attention,
  DesktopAPI,
  DesktopEvent,
  HubEvent,
  Json,
  Thread,
} from "../../shared/types";
import "../../shared/style.css";
import "../../mobile/src/mobile.css";

const params = new URLSearchParams(location.search);
const oldHub = params.has("old-hub");
const consent = params.has("consent");
const listeners = new Set<(event: DesktopEvent) => void>();
const emit = (event: DesktopEvent) => listeners.forEach((read) => read(event));
const calls: { method: string; params: Json }[] = [];

const thread = (id: string, fields: Partial<Thread> = {}): Thread => ({
  id,
  name: id,
  created_at: "2026-11-16T12:00:00Z",
  is_orchestrator: false,
  runtime: "claude-code",
  model: "claude-opus-5-6",
  project: "shop",
  box_name: "local",
  mode: "default",
  status: "idle",
  accent: "#3366ff",
  ...fields,
});
const git = (fields: Json = {}) => ({
  branch: "twr/api",
  dirty_files: 0,
  ahead: 3,
  behind: 0,
  base: "refs/heads/main",
  base_ahead: 3,
  base_behind: 0,
  conflicts: [],
  ...fields,
});
let threads: Thread[] = [
  thread("orch", {
    name: "orchestrator",
    is_orchestrator: true,
    accent: "#8899aa",
  }),
  thread("api", {
    status: "done",
    accent: "#0087af",
    git: git(),
    last_report: {
      summary:
        "**Retries** with `backoff` are in. See [the tests](tests/retry.rs).",
    },
  }),
  thread("web", {
    status: "running",
    accent: "#d75f00",
    git: git({ branch: "twr/web", dirty_files: 2 }),
    activity: "Editing src/cart.tsx",
  }),
  thread("docs", {
    status: "done",
    accent: "#5f8700",
    git: git({ branch: "twr/docs", base_ahead: 0, ahead: 0 }),
    landed: {
      base: "main",
      commit: "1a2b3c4d5e",
      commit_count: 2,
      at: "2026-11-17T12:00:00Z",
    },
    last_report: { summary: "- Rewrote the **install** page" },
  }),
];
let attention: Attention[] = [];
let requests: Json[] = [
  {
    id: "r1",
    title: "Add retries to checkout",
    state: "open",
    opened_at: "2026-11-17T11:50:00Z",
    closed_at: null,
    threads: [
      { thread: "api", name: "api", status: "done" },
      { thread: "web", name: "web", status: "running" },
    ],
    summary: "",
    changed: [],
    checked: [],
    open: [],
    facts: [],
  },
];
const state = () => ({
  threads,
  attention,
  decisions: [],
  decisions_seen: 0,
  head: 1,
});

let seq = 0;
const event = (
  thread: string,
  turn: number,
  kind: string,
  data: Json,
  fields: Partial<HubEvent> = {},
): HubEvent => {
  seq++;
  return {
    id: `${thread}:${seq}`,
    thread,
    turn,
    seq,
    kind,
    data,
    ts: new Date(
      Date.parse("2026-11-17T12:00:00Z") + seq * 20_000,
    ).toISOString(),
    ...fields,
  };
};
const update = (
  text: string,
  about: string | undefined,
  twr: Json = {},
  fields: Partial<HubEvent> = {},
) =>
  event(
    "orch",
    1,
    "conversation.update",
    { text, about_thread: about, ext: { twr } },
    fields,
  );
const quiet: Partial<HubEvent> = oldHub ? {} : { activity: true };
const logs: Record<string, HubEvent[]> = {
  orch: [
    event("orch", 1, "turn.started", {
      from: "user",
      prompt: "Add retries to checkout, and show them in the cart",
    }),
    event("orch", 1, "agent.text", {
      final: true,
      text: "I'll split this in two: **api** adds the retries, **web** shows them.",
    }),
    update(
      "Request opened: Add retries to checkout",
      undefined,
      {
        request: { id: "r1", title: "Add retries to checkout", state: "open" },
      },
      quiet,
    ),
    update(
      "api started: add retries with backoff",
      "api",
      {},
      { routine: true, ...quiet },
    ),
    update(
      "web started: show retries in the cart",
      "web",
      {},
      { routine: true, ...quiet },
    ),
    update("api's review loop started: up to 3 rounds", "api", {}, quiet),
    update("api asks: run cargo test", "api", { attn_id: "gone" }, quiet),
    update("api's request answered: allow", "api", { attn_id: "gone" }, quiet),
    update("api landed on main: 3 commits, 5 files (1a2b3c4)", "api", {
      outcome: {
        kind: "landed",
        thread: "api",
        name: "api",
        base: "main",
        commit: "1a2b3c4d5e6f",
        commit_count: 3,
        files: 5,
      },
    }),
    update("web is now in auto mode", "web", {}, quiet),
    update("Request done with open points: Add a dark theme", undefined, {
      outcome: {
        kind: "request",
        request: {
          id: "r0",
          title: "Add a dark theme",
          state: "open_points",
          opened_at: "2026-11-17T09:50:00Z",
          closed_at: "2026-11-17T11:50:00Z",
          threads: [
            { thread: "web", name: "web", status: "idle" },
            { thread: "docs", name: "docs", status: "done" },
          ],
          summary:
            "The app follows the system's theme, with a switch in **Settings**.",
          changed: [
            "A dark palette for every page",
            "A theme switch in Settings",
            "The logo has a light version",
            "Charts use the palette",
            "Emails keep the light theme",
            "The docs explain the switch",
            "The old `theme.css` is gone",
          ],
          checked: [
            "Contrast is at least 4.5:1 in both themes",
            "The test suite passes",
          ],
          open: ["web: the print stylesheet was not checked"],
          facts: [
            {
              thread: "web",
              name: "web",
              state: "landed",
              detail: "4 commits on main (9f8e7d6)",
              review: "clean, 2 fixed by codex",
              open_risks: ["The print stylesheet was not checked"],
            },
            {
              thread: "docs",
              name: "docs",
              state: "uncommitted",
              detail: "2 uncommitted files",
              review: null,
              open_risks: [],
            },
          ],
        },
      },
    }),
  ],
  api: [
    event("api", 1, "turn.started", {
      from: "orchestrator",
      prompt: "Add retries with backoff to the checkout client.",
    }),
    event("api", 1, "agent.text", {
      final: true,
      text: "Retries are in, with tests.",
    }),
    event("api", 2, "turn.started", {
      from: "hub",
      prompt:
        "[twr loop l3f9 scope]\n\nYou are the reviewer's scout. Read the diff between main and HEAD and list what a reviewer must look at, as JSON.\n\n1. The files\n2. The risks",
      ext: { twr: { loop: { id: "l3f9", kind: "review", step: "scope" } } },
    }),
    event("api", 2, "agent.text", {
      final: true,
      text: "5 files, one risk: the retry budget.",
    }),
  ],
  web: [],
  docs: [],
};
const subscriptions = new Map<string, string>();

const landItem = {
  thread: "api",
  name: "api",
  project: "shop",
  branch: "twr/api",
  base: "main",
  tip: "1a2b3c4d5e6f",
  base_tip: "0f0f0f0f0f0f",
  commits: [
    "Cap the retry budget",
    "Test the backoff",
    "Add retries with backoff to the checkout client",
    "Move the client's timeouts into config",
    "Name the retry error",
    "Tidy imports",
    "Start the retry module",
  ].map((subject, i) => ({ id: `${i}a2b3c4`, subject })),
  commit_count: 23,
  files: 5,
  insertions: 210,
  deletions: 34,
  open_risks: ["The retry budget is not covered by a test"],
};
const cards: Record<string, () => Attention> = {
  land: () => ({
    attn_id: "land1",
    revision: 1,
    thread: "hub",
    reason: "question",
    summary: "Land api (twr/api) on main: 23 commits, 5 files, +210 −34",
    options: ["Land", "Cancel"],
    proposal: true,
    ext: { twr: { land: { by: "user", threads: [landItem] } } },
  }),
  permission: () => ({
    attn_id: "perm1",
    revision: 1,
    thread: "web",
    reason: "permission",
    summary: "Allow Bash?",
    options: ["allow", "deny"],
    screen_only: "it deletes or overwrites something",
    context: {
      task: "Show retries in the cart",
      cwd: "/home/me/shop/.twr/web",
      input:
        "rm -rf node_modules/.cache && npm ci --prefer-offline --no-audit && npm run build -- --mode production && ".repeat(
          8,
        ) + "npm test",
    },
  }),
  short: () => ({
    attn_id: "perm2",
    revision: 1,
    thread: "api",
    reason: "permission",
    summary: "Run cargo test -p checkout",
    options: ["allow", "deny"],
  }),
  question: () => ({
    attn_id: "q1",
    revision: 1,
    thread: "api",
    reason: "question",
    summary: "How should the client back off between retries?",
    options: [
      "Exponential, with jitter",
      "Fixed, one second",
      "Whatever the server's Retry-After says, else exponential",
      "Don't retry",
    ],
  }),
};

declare global {
  interface Window {
    feedQA: {
      calls: () => { method: string; params: Json }[];
      attention: (...names: string[]) => void;
      setThread: (id: string, fields: Partial<Thread>) => void;
      setRequests: (next: Json[]) => void;
      control: (kind: string, data: Json) => void;
      activity: (text: string, about?: string, twr?: Json) => void;
      say: (text: string) => void;
    };
  }
}
const append = (value: HubEvent) => {
  logs[value.thread].push(value);
  const subscription = subscriptions.get(value.thread);
  if (subscription) emit({ type: "thread", subscription, event: value });
};
window.feedQA = {
  calls: () => calls,
  attention: (...names) => {
    attention = names.map((name) => cards[name]());
    emit({ type: "state", state: state() });
  },
  setThread: (id, fields) => {
    threads = threads.map((t) => (t.id === id ? { ...t, ...fields } : t));
    emit({ type: "state", state: state() });
  },
  setRequests: (next) => {
    requests = next;
  },
  control: (kind, data) =>
    emit({
      type: "control",
      event: { ...event("orch", 0, kind, data), thread: "hub" },
    } as DesktopEvent),
  activity: (text, about, twr = {}) => append(update(text, about, twr, quiet)),
  say: (text) => append(event("orch", 2, "agent.text", { final: true, text })),
};

const settings = {
  tui: {
    suggest: consent,
    summaries: consent,
    summary_every_secs: 300,
    suggest_model: { "claude-code": "haiku", codex: "gpt-mini" },
  },
};
window.twr = {
  uploadFile: async () => ({ path: "/tmp/fixture/notes.txt" }),
  bootstrap: async () => ({
    workspace: "default",
    hostId: "feed-qa",
    platform: "linux",
    home: "/tmp/feed-qa",
    version: "0.0.0",
    theme: null,
    terminals: [],
  }),
  connect: async () => {
    setTimeout(() => {
      emit({ type: "connection", connected: true });
      emit({ type: "state", state: state() });
    }, 0);
    return {};
  },
  rpc: async (method: string, input: Json = {}) => {
    calls.push({ method, params: input });
    if (method === "desktop.subscribe") {
      subscriptions.set(input.thread, input.subscription);
      return { ok: true, head: seq };
    }
    if (method === "thread.transcript")
      return {
        events: input.since_seq || input.turn ? [] : logs[input.thread] || [],
        turn: 1,
        next: seq,
        more: false,
      };
    if (method.startsWith("request.") || method === "thread.land") {
      if (oldHub) throw new Error(`unknown method ${method}`);
      if (method === "request.list") return { requests };
      if (method === "request.drop") {
        requests = requests.filter((r) => r.id !== input.id);
        window.feedQA.control("request.closed", {
          id: input.id,
          outcome: "dropped",
        });
        return {};
      }
      if (params.has("refuse"))
        throw new Error(
          "api can't land: main moved since, and merging it conflicts in src/client.rs. Merge main into twr/api first.",
        );
      attention = [cards.land()];
      emit({ type: "state", state: state() });
      return {
        card: { attn_id: "land1", revision: 1, summary: "" },
        existing: false,
        threads: [landItem],
      };
    }
    if (["thread.queue", "desktop.slash_commands"].includes(method)) return [];
    return {};
  },
  cli: async () => ({ stdout: '["default"]', stderr: "", code: 0 }),
  catalog: async () => [],
  configRead: async () => ({ content: "", hash: "", path: "", settings }),
  onEvent: (read: (event: DesktopEvent) => void) => {
    listeners.add(read);
    return () => listeners.delete(read);
  },
  secureRead: async () => null,
  secureWrite: async () => {},
  secureDelete: async () => {},
} as unknown as DesktopAPI;
initializeLayout();
createRoot(document.getElementById("root")!).render(
  <EditorSessionsProvider>
    <App />
  </EditorSessionsProvider>,
);

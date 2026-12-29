import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { AttentionCard } from "../shared/AttentionViews";
import { cardOf } from "../shared/attentionSummary";
import { attentionKindLabel } from "../shared/connectivity";
import {
  landableOn,
  landedOn,
  landOf,
  landTitle,
  refusedLandings,
} from "../shared/land";
import { LandedLine } from "../shared/LandBrief";
import {
  changesRequests,
  openRequestsOf,
  requestsIn,
} from "../shared/requests";
import { RequestStrip } from "../shared/RequestStrip";
import { ThreadCard } from "../shared/ThreadCard";
import type {
  Attention,
  DesktopEvent,
  HubRequest,
  Json,
  LandItem,
  Thread,
} from "../shared/types";
import { kind } from "../desktop/notify-state";

vi.mock("../shared/host", () => ({
  useHostAPI: () => ({
    openExternal: async () => {},
    copyText: async () => {},
  }),
}));

const item = (fields: Partial<LandItem> = {}): LandItem => ({
  thread: "t1",
  name: "api",
  branch: "twr/api",
  base: "main",
  commits: Array.from({ length: 20 }, (_, i) => ({
    id: `c${i}`,
    subject: `Commit number ${i + 1}.`,
  })),
  commit_count: 23,
  files: 5,
  insertions: 210,
  deletions: 34,
  open_risks: ["The budget is untested"],
  ...fields,
});
const card = (threads: LandItem[], fields: Partial<Attention> = {}) =>
  ({
    attn_id: "a1",
    revision: 1,
    thread: "hub",
    reason: "question",
    summary: "The hub's whole summary",
    options: ["Land", "Cancel"],
    ext: { twr: { land: { by: "user", threads } } },
    ...fields,
  }) as Attention;
const draw = (attention: Attention) =>
  renderToStaticMarkup(
    createElement(AttentionCard, {
      item: attention,
      onRespond: async () => {},
      onDismiss: async () => {},
      rpc: async () => ({}),
      fail: () => {},
    } as unknown as Parameters<typeof AttentionCard>[0]),
  );

describe("the land card", () => {
  it("is read from the item's own field or its extras", () => {
    expect(landOf(card([item()]))?.threads[0].name).toBe("api");
    expect(
      landOf(card([], { ext: undefined, land: { threads: [item()] } })),
    ).toBeDefined();
    // Not the hub's, not a question, without Land, or without threads: an ordinary item.
    expect(landOf(card([item()], { thread: "t1" }))).toBeUndefined();
    expect(landOf(card([item()], { reason: "permission" }))).toBeUndefined();
    expect(landOf(card([item()], { options: ["Confirm"] }))).toBeUndefined();
    expect(landOf(card([]))).toBeUndefined();
    expect(landOf(card([item()], { ext: null }))).toBeUndefined();
  });

  it("asks about its threads and their base", () => {
    const title = (...threads: LandItem[]) => landTitle({ threads });
    const web = item({ name: "web" });
    expect(title(item())).toBe("Land api on main?");
    expect(title(item(), web)).toBe("Land api and web on main?");
    expect(title(item(), web, item({ base: "dev" }))).toBe(
      "Land api, web and api?",
    );
    expect(title(item(), web, item(), web)).toBe("Land 4 threads on main?");
  });

  it("shows the merge, the first commits, the counts and the risks", () => {
    const html = draw(card([item()]));
    expect(html).toContain("Confirm landing");
    expect(html).toContain("Land api on main?");
    expect(html).toContain("<code>twr/api</code>");
    expect(html).toContain("23 commits, 5 files");
    expect(html).toContain("+210");
    expect(html).toContain("−34");
    expect(html).toContain("Commit number 5.");
    expect(html).not.toContain("Commit number 6.");
    expect(html).toContain("and 18 more");
    expect(html).toContain("The hub&#x27;s whole summary");
    // Before the commits: on a phone the rest of the card scrolls.
    expect(html.indexOf("The budget is untested")).toBeLessThan(
      html.indexOf("Commit number 1."),
    );
    // Both answers, waiting to arm like any other card's.
    expect(html).toMatch(
      /aria-disabled="true"[^>]*>(<kbd[^>]*>1<\/kbd>)?Land</,
    );
    expect(html).toMatch(
      /aria-disabled="true"[^>]*>(<kbd[^>]*>2<\/kbd>)?Cancel</,
    );
  });

  it("draws one that says less", () => {
    const html = draw(
      card([
        item({
          commits: undefined,
          commit_count: 1,
          files: undefined,
          insertions: undefined,
          deletions: undefined,
          open_risks: undefined,
        }),
      ]),
    );
    expect(html).toContain("1 commit");
    expect(html).not.toContain("undefined");
  });

  it("is named for what it is in notifications, never as a proposal", () => {
    expect(attentionKindLabel(card([item()]))).toBe("Confirm landing");
    expect(cardOf(card([item()]))).toBe("land");
    expect(kind({ reason: "question", card: "land" })).toBe(
      "Asks you to confirm a landing",
    );
  });
});

const thread = (fields: Json = {}, git: Json = {}) =>
  ({
    id: "t1",
    name: "api",
    status: "done",
    accent: "#0087af",
    runtime: "fake",
    box_name: "local",
    git: {
      branch: "twr/api",
      base: "main",
      base_ahead: 2,
      dirty_files: 0,
      ...git,
    },
    ...fields,
  }) as Thread;

describe("what can land, and what has", () => {
  it("offers Land for committed work of an idle thread on a local base", () => {
    expect(landableOn(thread())).toBe("main");
    expect(landableOn(thread({ status: "idle" }))).toBe("main");
    expect(landableOn(thread({}, { base: "feature/x" }))).toBe("feature/x");
    // The branch a worktree was made from, as the hub's snapshot names it.
    expect(landableOn(thread({}, { base: "refs/heads/main" }))).toBe("main");
  });
  it.each([
    ["no commits ahead", thread({}, { base_ahead: 0 })],
    ["uncommitted changes", thread({}, { dirty_files: 1 })],
    ["running", thread({ status: "running" })],
    ["a turn in flight", thread({ current_turn: 3 })],
    ["a loop", thread({ loop: { id: "l1" } })],
    ["parked", thread({ status: "parked", parked: true })],
    ["the orchestrator", thread({ is_orchestrator: true })],
    ["a remote base", thread({}, { base: "origin/main" })],
    ["a remote ref", thread({}, { base: "refs/remotes/origin/main" })],
    ["a commit as base", thread({}, { base: "1a2b3c4d5e6f" })],
    ["no base", thread({}, { base: undefined })],
    ["no git state", thread({ git: undefined })],
    ["no thread", undefined],
  ])("does not for %s", (_why, value) => {
    expect(landableOn(value)).toBeUndefined();
  });

  const landed = { base: "main", commit: "1a2b", commit_count: 2 };
  it("says landed until the thread has something new", () => {
    expect(landedOn(thread({ landed }, { base_ahead: 0 }))).toBe("main");
    // Not known: as in the TUI, it isn't said.
    expect(landedOn(thread({ landed, git: undefined }))).toBeUndefined();
    expect(landedOn(thread({ landed }, { base_ahead: null }))).toBeUndefined();
    expect(landedOn(thread({ landed }))).toBeUndefined();
    expect(
      landedOn(thread({ landed }, { base_ahead: 0, dirty_files: 1 })),
    ).toBeUndefined();
    expect(landedOn(thread())).toBeUndefined();
  });

  beforeAll(() => {
    vi.stubGlobal("document", { documentElement: { dataset: {} } });
  });
  afterAll(() => {
    vi.unstubAllGlobals();
  });
  const drawCard = (value: Thread) =>
    renderToStaticMarkup(
      createElement(ThreadCard, {
        thread: value,
        items: [],
        selected: false,
        pinned: false,
        onSelect: () => {},
        onOpen: () => {},
        offer: false,
      }),
    );
  it("says it on the thread's card, whose report has no Markdown marks", () => {
    const html = drawCard(
      thread(
        { landed, last_report: { summary: "**Retries** with `backoff`" } },
        { base_ahead: 0 },
      ),
    );
    expect(html).toContain(renderToStaticMarkup(LandedLine({ base: "main" })));
    expect(html).toContain("Retries with backoff");
    expect(drawCard(thread())).not.toContain("landed on");
  });
  it("keeps a one-word status whole on the card", () => {
    expect(drawCard(thread())).toContain('data-short="true"');
    expect(
      drawCard(thread({ status_label: "background (1 bg)" })),
    ).not.toContain("data-short");
  });
});

describe("a landing the hub refuses once answered", () => {
  it("gives each thread's sentence", () => {
    const event = (landed: Json) => ({
      kind: "attention.resolved",
      data: { attn_id: "a1", ext: { twr: { landed } } },
    });
    expect(
      refusedLandings(
        event({
          landed: [],
          refused: [{ thread: "t1", name: "api", why: "main moved." }],
        }),
      ),
    ).toEqual({
      attnId: "a1",
      refused: [{ thread: "t1", name: "api", why: "main moved." }],
    });
    expect(refusedLandings(event({ landed: [{}], refused: [] }))).toBe(
      undefined,
    );
    expect(
      refusedLandings({ kind: "attention.resolved", data: {} }),
    ).toBeUndefined();
    expect(refusedLandings(undefined)).toBeUndefined();
  });
});

describe("open requests", () => {
  const requests = [
    {
      id: "r1",
      title: "Add retries",
      state: "open",
      threads: [
        { thread: "t1", name: "old name", status: "running" },
        { thread: "gone", name: "web", status: "idle" },
      ],
    },
    { id: "r0", title: "Done one", state: "done", threads: [] },
    { id: "r2", title: "", state: "open" },
  ] as HubRequest[];

  it("are the open ones, with the live view's names and statuses", () => {
    const open = openRequestsOf(requests, [thread({ status: "waiting" })]);
    expect(open.map((r) => [r.id, r.title])).toEqual([
      ["r1", "Add retries"],
      ["r2", "Untitled request"],
    ]);
    expect(open[0].threads.map((t) => [t.name, t.status, !!t.thread])).toEqual([
      ["api", "waiting", true],
      ["web", "idle", false],
    ]);
    expect(openRequestsOf(undefined, [])).toEqual([]);
  });

  it("are read again on the hub's request events alone", () => {
    const control = (kind: string) =>
      ({ type: "control", event: { kind } }) as DesktopEvent;
    expect(changesRequests(control("request.linked"))).toBe(true);
    expect(changesRequests(control("thread.created"))).toBe(false);
    expect(changesRequests({ type: "state" } as DesktopEvent)).toBe(false);
    expect(requestsIn({})).toBeUndefined();
    expect(requestsIn(null)).toBeUndefined();
    expect(requestsIn({ requests: [] })).toEqual([]);
  });

  it("show in a strip that says its threads' states, or not at all", () => {
    const strip = (list: HubRequest[]) =>
      renderToStaticMarkup(
        createElement(RequestStrip, {
          requests: openRequestsOf(list, [thread()]),
          openThread: () => {},
        }),
      );
    expect(strip([])).toBe("");
    expect(strip(requests)).toContain("Add retries");
    expect(strip(requests)).toContain("api done, web idle");
    expect(strip(requests)).toContain('aria-expanded="false"');
  });
});

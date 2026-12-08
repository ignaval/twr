import { describe, expect, it } from "vitest";
import {
  MIN_SHOWN,
  RECENT_MS,
  crewOrder,
  crewState,
  dockIndex,
  dockOrder,
} from "../shared/crew";
import type { Attention, Thread } from "../shared/types";

/* The crew strip's words and order, and the attention dock's order (shared/crew.ts): what
 * waits on you first, then what works, then what failed; idle and long-finished threads
 * fold into `+N`; the dock's most urgent and longest waiting request first. */

const NOW = Date.parse("2026-12-03T12:00:00Z");
const ago = (ms: number) => new Date(NOW - ms).toISOString();

const thread = (fields: Partial<Thread>): Thread =>
  ({
    runtime: "fake",
    box_name: "local",
    mode: "default",
    status: "idle",
    accent: "#3366ff",
    is_orchestrator: false,
    ...fields,
    id: fields.id ?? fields.name!,
    name: fields.name!,
  }) as Thread;
const item = (fields: Partial<Attention>): Attention => ({
  attn_id: fields.attn_id ?? "a",
  revision: 1,
  thread: "hub",
  reason: "permission",
  summary: "",
  options: ["allow", "deny"],
  ...fields,
});
const names = (entries: { thread: Thread }[]) =>
  entries.map((entry) => entry.thread.name);

describe("a crew chip's words", () => {
  it("names a request first, in words a screen reader reads whole", () => {
    const web = thread({ name: "web", status: "running" });
    expect(crewState(web, [item({ thread: "web" })])).toMatchObject({
      kind: "waiting",
      short: "needs you: permission",
      label: "web, needs you: permission",
    });
    expect(
      crewState(web, [
        item({ thread: "web", reason: "question" }),
        item({ attn_id: "b", thread: "web" }),
      ]).label,
    ).toBe("web, needs you: question (2 requests)");
    expect(
      crewState(thread({ name: "web", status: "waiting" }), []).label,
    ).toBe("web, needs you");
  });
  it("says what a thread is doing, its loop's line, or that it failed", () => {
    expect(
      crewState(
        thread({ name: "api", status: "running", activity: "running tests" }),
        [],
      ),
    ).toMatchObject({ kind: "working", label: "api, working: running tests" });
    expect(
      crewState(
        thread({
          name: "auth",
          status: "running",
          loop_line: "review round 2",
        }),
        [],
      ),
    ).toMatchObject({ kind: "working", short: "review round 2", loop: true });
    expect(crewState(thread({ name: "x", status: "error" }), [])).toMatchObject(
      { kind: "failed", label: "x, failed" },
    );
    expect(crewState(thread({ name: "x", status: "parked" }), []).kind).toBe(
      "parked",
    );
    expect(crewState(thread({ name: "x" }), []).label).toBe("x, idle");
  });
});

describe("the crew's order", () => {
  const none = () => [] as Attention[];
  it("puts what waits on you first, then working, then failed, then the rest", () => {
    const workers = [
      thread({ name: "done", status: "done", worked_at: ago(60_000) }),
      thread({ name: "failed", status: "error" }),
      thread({ name: "api", status: "running" }),
      thread({ name: "web", status: "idle" }),
      thread({ name: "bg", status: "background" }),
    ];
    const asks = (id: string) =>
      id === "web" ? [item({ thread: "web" })] : [];
    const { shown, folded } = crewOrder(workers, asks, NOW);
    expect(names(shown)).toEqual(["web", "api", "bg", "failed", "done"]);
    expect(folded).toEqual([]);
  });

  it("folds idle, parked and long-finished threads into +N", () => {
    const workers = [
      thread({ name: "a", status: "running" }),
      thread({ name: "b", status: "running" }),
      thread({ name: "c", status: "waiting" }),
      thread({ name: "idle", status: "idle", worked_at: ago(1000) }),
      thread({ name: "old", status: "done", worked_at: ago(RECENT_MS + 1) }),
      thread({ name: "fresh", status: "done", worked_at: ago(RECENT_MS - 1) }),
      thread({ name: "parked", status: "parked" }),
    ];
    const { shown, folded } = crewOrder(workers, none, NOW);
    expect(names(shown)).toEqual(["c", "a", "b", "fresh"]);
    // The rest in the strip's order (finished, idle, parked).
    expect(names(folded)).toEqual(["old", "idle", "parked"]);
  });

  it("keeps a thread a loop runs on in sight, even between its rounds", () => {
    const workers = [
      ...["a", "b", "c"].map((name) => thread({ name, status: "running" })),
      thread({ name: "loop", status: "idle", loop_line: "round 2" }),
      thread({ name: "quiet", status: "idle" }),
    ];
    const { shown, folded } = crewOrder(workers, none, NOW);
    expect(names(shown)).toContain("loop");
    expect(names(folded)).toEqual(["quiet"]);
  });

  it(`fills the row to ${MIN_SHOWN} chips with the most recently active of the folded`, () => {
    const workers = [
      thread({ name: "older", worked_at: ago(5 * 60 * 60_000) }),
      thread({ name: "never" }),
      thread({ name: "newest", worked_at: ago(2 * 60 * 60_000) }),
      thread({ name: "parked", status: "parked", worked_at: ago(1000) }),
      thread({ name: "api", status: "running" }),
    ];
    const { shown, folded } = crewOrder(workers, none, NOW);
    expect(names(shown)).toEqual(["api", "older", "newest"]);
    expect(names(folded)).toEqual(["never", "parked"]);
    // Nothing folds while every thread fits.
    expect(crewOrder(workers.slice(0, 2), none, NOW).folded).toEqual([]);
  });

  it("has nothing for a workspace with no workers", () => {
    expect(crewOrder([], none, NOW)).toEqual({ shown: [], folded: [] });
  });
});

describe("the attention dock's order", () => {
  it("shows what blocks an agent first, then the hub's cards, each the longest waiting first", () => {
    const items = [
      item({ attn_id: "review", reason: "review", options: [] }),
      item({ attn_id: "perm1" }),
      item({ attn_id: "setup", reason: "review", loop_setup: true }),
      item({ attn_id: "question", reason: "question" }),
      item({ attn_id: "broken", incomplete: true }),
      item({ attn_id: "confirm", reason: "question", proposal: true }),
    ];
    expect(dockOrder(items).map((i) => i.attn_id)).toEqual([
      "perm1",
      "question",
      "setup",
      "confirm",
      "review",
      "broken",
    ]);
  });

  it("stays on the request it shows as others come and go", () => {
    const [a, b, c] = ["a", "b", "c"].map((attn_id) => item({ attn_id }));
    expect(dockIndex([a, b, c], "b", 1)).toBe(1);
    // One before it answered: still on b.
    expect(dockIndex([b, c], "b", 1)).toBe(0);
    // It went (answered): the one now in its place, or the last.
    expect(dockIndex([a, c], "b", 1)).toBe(1);
    expect(dockIndex([a], "b", 2)).toBe(0);
    expect(dockIndex([], "b", 2)).toBe(0);
  });
});

describe("a crew chip with its words hidden", () => {
  it("still names its state, and shows it as a shape of its own", async () => {
    const { createElement } = await import("react");
    const { renderToStaticMarkup } = await import("react-dom/server");
    const { CrewStrip } = await import("../shared/CrewStrip");
    const workers = [
      thread({ name: "web", status: "waiting" }),
      thread({ name: "api", status: "running" }),
      thread({ name: "db", status: "failed" }),
      thread({ name: "ui", status: "done" }),
      thread({ name: "ops", status: "idle", loop_line: "review round 2" }),
      thread({ name: "old", status: "parked" }),
    ];
    // One strip each, so that none folds into `+N`.
    const html = workers
      .map((worker) =>
        renderToStaticMarkup(
          createElement(CrewStrip, {
            workers: [worker],
            attentionFor: (id: string) =>
              id === "web" ? [item({ thread: "web" })] : [],
            onOpen: () => {},
            onTalk: () => {},
            onMore: () => {},
          }),
        ),
      )
      .join("");
    const chips = [
      ...html.matchAll(
        /<button[^>]*class="crew-chip crew-(\w+)[^"]*"[^>]*aria-label="([^"]*)"[^>]*>(.*?)<\/button>/g,
      ),
    ].map(([, kind, label, inside]) => ({
      kind,
      label,
      // What a narrow strip keeps once it hides `.crew-words`: the icon.
      icon: /<span class="crew-icon"[^>]*>(.*?)<\/span><span class="crew-words">/.exec(
        inside,
      )?.[1],
    }));
    expect(chips.map((chip) => chip.label)).toEqual([
      "web, needs you: permission",
      "api, working",
      "db, failed",
      "ui, done",
      "ops, review round 2",
      "old, parked",
    ]);
    // Each state's shape differs from the others'.
    const icons = chips.map((chip) => chip.icon);
    expect(icons.every(Boolean)).toBe(true);
    expect(new Set(icons).size).toBe(icons.length);
  });
});

describe("how long a worker is in its state", () => {
  it("counts a parked worker from when it last worked, as other rest states", async () => {
    const { stateSince } = await import("../shared/crew");
    const worked = ago(3 * 60 * 60_000);
    for (const kind of ["parked", "done", "idle", "failed"] as const)
      expect(
        stateSince(
          thread({ name: "since-" + kind, worked_at: worked }),
          kind,
          NOW,
        ),
        kind,
      ).toBe(Date.parse(worked));
    // Working: since this client first saw it so.
    expect(
      stateSince(thread({ name: "busy", worked_at: worked }), "working", NOW),
    ).toBe(NOW);
  });
});

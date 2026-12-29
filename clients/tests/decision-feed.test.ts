import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { ActivityFold } from "../shared/ActivityFold";
import {
  activityWords,
  foldActivity,
  loopStepOf,
  outcomeOf,
  type Outcome,
} from "../shared/activity";
import type { Summary } from "../shared/assistance";
import { OutcomeCard } from "../shared/OutcomeCard";
import { plainText } from "../shared/plainText";
import { blocksOf, type Block } from "../shared/transcript";
import type { HubEvent, HubRequest, Json, Thread } from "../shared/types";

vi.mock("../shared/host", () => ({
  useHostAPI: () => ({
    openExternal: async () => {},
    copyText: async () => {},
  }),
}));

const none: ReadonlySet<string> = new Set();
const names: Record<string, string> = { t1: "api", t2: "web", t3: "docs" };
const threads = Object.entries(names).map(
  ([id, name]) =>
    ({ id, name, accent: "#0087af", status: "idle" }) as unknown as Thread,
);
let seq = 0;
const event = (kind: string, data: Json, fields: Partial<HubEvent> = {}) => {
  seq++;
  return {
    id: `orch:${seq}`,
    thread: "orch",
    turn: 1,
    seq,
    kind,
    data,
    ts: new Date(Date.UTC(2026, 10, 17, 12, 0, seq)).toISOString(),
    ...fields,
  } as HubEvent;
};
const update = (
  text: string,
  about?: string,
  fields: Partial<HubEvent> = { activity: true },
  twr: Json = {},
) =>
  event(
    "conversation.update",
    { text, about_thread: about, ext: { twr } },
    fields,
  );
const said = (text: string) => event("agent.text", { final: true, text });
const feed = (events: HubEvent[], open = none) =>
  foldActivity(blocksOf(events), open);
const shape = (blocks: Block[]) =>
  blocks.map((b) => (b.fold ? b.children!.map((c) => c.text) : b.text));

describe("folding activity", () => {
  it("folds a run across threads, and ends it at what keeps its size", () => {
    const blocks = feed([
      update("api started", "t1"),
      update("web started", "t2"),
      said("Both are on their way."),
      update("api is in auto mode", "t1"),
    ]);
    expect(shape(blocks)).toEqual([
      ["api started", "web started"],
      "Both are on their way.",
      ["api is in auto mode"],
    ]);
  });

  it("goes by the hub's marks, never the words", () => {
    const blocks = feed([
      update("api started: the same words", "t1", { routine: true }),
      update("api started: the same words", "t1", {}),
    ]);
    // An older hub marks routine updates only: the other stays as it was.
    expect(shape(blocks)).toEqual([
      ["api started: the same words"],
      "api started: the same words",
    ]);
  });

  it("keeps an update about a request that still waits on you, then folds it", () => {
    const events = [
      update("web started", "t2"),
      update("api asks: run cargo test", "t1", undefined, { attn_id: "a1" }),
    ];
    expect(shape(feed(events, new Set(["a1"])))).toEqual([
      ["web started"],
      "api asks: run cargo test",
    ]);
    expect(shape(feed(events))).toEqual([
      ["web started", "api asks: run cargo test"],
    ]);
  });

  it("never folds an outcome, even one marked as activity", () => {
    const blocks = feed([
      update("api landed on main", "t1", undefined, {
        outcome: { kind: "landed", thread: "t1", name: "api", base: "main" },
      }),
    ]);
    expect(blocks).toHaveLength(1);
    expect(blocks[0].fold).toBeUndefined();
    expect(blocks[0].outcome?.kind).toBe("landed");
  });

  it("stays the same row as a run grows", () => {
    const events = [update("one", "t1")];
    const before = feed(events)[0].id;
    events.push(update("two", "t2"));
    expect(feed(events)[0].id).toBe(before);
  });

  it("says how many and about whom", () => {
    const run = (abouts: (string | undefined)[]) =>
      feed(abouts.map((about, i) => update(`**u${i}**`, about)))[0].children!;
    const name = (id: string) => names[id];
    expect(activityWords(run(["t1", "t2", "t1"]), name)).toBe(
      "3 updates · api, web",
    );
    expect(activityWords(run([undefined, "gone"]), name)).toBe("2 updates");
    expect(activityWords(run(["t1"]), name)).toBe("u0");
    expect(
      activityWords(run(["a", "b", "c", "d", "e"]), (id) => id.toUpperCase()),
    ).toBe("5 updates · A, B, C, 2 more");
  });

  it("draws lines and summaries only while open", () => {
    const [block] = feed([
      update("api started: retries", "t1"),
      update("web now in auto mode", "t2"),
    ]);
    const summary = {
      thread: "t1",
      covers: block.children![0].seq,
      covers_in: "orch",
      summary: "Adding **retries**",
    } as Summary;
    const draw = (open: boolean) =>
      renderToStaticMarkup(
        createElement(ActivityFold, {
          block,
          threads,
          summaries: [summary],
          conversation: "orch",
          open,
          onOpenChange: () => {},
        }),
      );
    expect(draw(false)).toContain("2 updates · api, web");
    expect(draw(false)).not.toContain("retries");
    expect(draw(true)).toContain("Adding <strong>retries</strong>");
    // The thread is named once: its name, then the rest of the hub's sentence.
    expect(draw(true)).toMatch(/>api<\/b> started: retries/);
  });
});

describe("outcomes", () => {
  const request: HubRequest = {
    id: "r1",
    title: "Add retries",
    state: "open_points",
    summary: "Retries **work**.",
    changed: ["1", "2", "3", "4", "5", "6", "7"].map((n) => `Change ${n}`),
    checked: ["The suite passes"],
    open: ["The budget is untested"],
    facts: [
      {
        thread: "t1",
        name: "api",
        state: "landed",
        detail: "3 commits on main (1a2b3c4)",
        review: "clean, 2 fixed by codex",
        open_risks: ["No test for the budget"],
      },
      {
        thread: "gone",
        name: "old",
        state: "uncommitted",
        review: null,
      },
    ],
  };
  const draw = (outcome: Outcome, open: string[] = []) =>
    renderToStaticMarkup(
      createElement(OutcomeCard, {
        outcome,
        ts: "2026-11-17T12:00:00Z",
        threads,
        isOpen: (part: string) => open.includes(part),
        setOpen: () => {},
      }),
    );

  it("reads only the outcomes it can draw", () => {
    const of = (outcome: Json) => outcomeOf({ ext: { twr: { outcome } } });
    expect(of("clean")).toBeUndefined();
    expect(of({ kind: "newer" })).toBeUndefined();
    expect(of({ kind: "landed", name: "api" })).toBeUndefined();
    expect(of({ kind: "request", request })?.kind).toBe("request");
    expect(outcomeOf(undefined)).toBeUndefined();
  });

  it("draws a landing in a line", () => {
    const html = draw({
      kind: "landed",
      thread: "t1",
      name: "api",
      base: "main",
      commit: "1a2b3c4d5e",
      commit_count: 1,
      files: 5,
    });
    expect(html).toContain("landed on <b>main</b>");
    expect(html).toContain("1 commit · 5 files");
    expect(html).toContain(">1a2b3c4<");
  });

  it("draws a request's ending, its long list folded and its risks marked", () => {
    const html = draw({ kind: "request", request });
    expect(html).toContain("Done with open points");
    expect(html).toContain("Change 5");
    expect(html).not.toContain("Change 6");
    expect(html).toContain("and 2 more");
    expect(html).toContain("The budget is untested");
    expect(html).toContain("review: clean, 2 fixed by codex");
    expect(html).toMatch(/Open risk: <\/span>No test for the budget/);
    // A fact without a detail says its state; one never reviewed says so.
    expect(html).toContain("uncommitted changes");
    expect(html).toContain("not reviewed");
    expect(draw({ kind: "request", request }, ["Changed"])).toContain(
      "Change 7",
    );
  });

  it("draws a request the hub says little about", () => {
    const html = draw({
      kind: "request",
      request: { id: "r2", title: "Try it", state: "dropped" },
    });
    expect(html).toContain("Dropped");
    expect(html).not.toContain("<h4>");
  });
});

describe("a loop step's prompt", () => {
  it("is named from the event, or from the prompt's own first line", () => {
    expect(
      loopStepOf({
        prompt: "[twr loop l3f9 scope]\nRead the diff",
        ext: { twr: { loop: { id: "l3f9", kind: "review", step: "scope" } } },
      }),
    ).toBe("Review loop · scope");
    expect(loopStepOf({ prompt: "[twr loop l1 implement]\nDo it" })).toBe(
      "Implementation loop · implement",
    );
    expect(loopStepOf({ prompt: "Fix the [twr loop l1 scope] text" })).toBe(
      undefined,
    );
    expect(loopStepOf({ prompt: "Hello" })).toBeUndefined();
  });
  it("folds the hub's notice to the orchestrator, not a message sent to it", () => {
    const [notice, sent, said] = blocksOf([
      event("turn.started", {
        from: "orchestrator",
        prompt:
          "[twr notice] 1 update from the hub.\n- land_card=01MB01 landed=[]",
        ext: { twr: { notice: true } },
      }),
      event("turn.started", { from: "orchestrator", prompt: "Add retries" }),
      event("turn.started", {
        from: "user",
        prompt: "[twr notice] is what it says",
      }),
    ]);
    expect(notice.step).toBe("Hub update to the orchestrator");
    expect(notice.text).toContain("land_card=01MB01");
    expect(sent.step).toBeUndefined();
    expect(said.step).toBeUndefined();
  });
});

describe("Markdown as plain words", () => {
  it.each([
    ["**Retries** with `backoff`", "Retries with backoff"],
    ["- one\n- [x] two", "one two"],
    ["# Title\n\n> quoted", "Title quoted"],
    ["See [the tests](tests/a.rs) and ![x](y.png)", "See the tests and x"],
    ["snake_case_name and 2 * 3 * 4", "snake_case_name and 2 * 3 * 4"],
    ["```sh\nls -la\n```", "ls -la"],
    ["_done_ \\*really\\*", "done *really*"],
    ["", ""],
  ])("%j", (markdown, words) => {
    expect(plainText(markdown)).toBe(words);
  });
});

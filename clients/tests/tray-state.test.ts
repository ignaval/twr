import { describe, expect, it } from "vitest";
import {
  attentionKey,
  trayEntries,
  trayVoiceItems,
} from "../desktop/tray-state";
import type { AttentionSummary } from "../shared/types";

const item = (
  thread: string,
  summary = "Needs approval",
  workspace = "default",
) => ({
  workspace,
  thread,
  title: `Thread ${thread}`,
  summary,
  id: `attn-${workspace}-${thread}`,
  revision: 1,
  reason: "permission",
});
const summary = (
  items: ReturnType<typeof item>[],
  count = items.length,
  workspaces = ["default"],
): AttentionSummary => ({
  count,
  items,
  workspaces: workspaces.map((name) => ({ name, stream: "s" })),
});

describe("tray attention key", () => {
  it("is stable for a repeated summary and changes with anything the tray shows", () => {
    const base = summary([item("a"), item("b")]);
    const key = attentionKey(base);
    expect(attentionKey(summary([item("a"), item("b")]))).toBe(key);
    expect(attentionKey({ ...base, count: 3 })).not.toBe(key);
    expect(attentionKey(summary([item("b"), item("a")]))).not.toBe(key);
    expect(attentionKey(summary([item("a"), item("b", "Asked")]))).not.toBe(
      key,
    );
    expect(
      attentionKey(summary([item("a"), item("b", "Needs approval", "side")])),
    ).not.toBe(key);
  });

  it("ignores items past the five the menu lists, and what the menu doesn't show", () => {
    const five = Array.from({ length: 5 }, (_, index) => item(String(index)));
    expect(attentionKey(summary([...five, item("x")], 9))).toBe(
      attentionKey(summary([...five, item("y")], 9)),
    );
    // A new revision or stream changes nothing in the menu.
    const base = summary([item("a")]);
    expect(
      attentionKey({
        ...base,
        items: [{ ...item("a"), revision: 2 }],
        workspaces: [{ name: "default", stream: "other" }],
      }),
    ).toBe(attentionKey(base));
  });
});

describe("tray entries", () => {
  it("lists one workspace's items without headings", () => {
    const { entries, more } = trayEntries(summary([item("a")]));
    expect(entries).toEqual([
      {
        kind: "item",
        label: "Thread a: Needs approval",
        workspace: "default",
        thread: "a",
      },
    ]);
    expect(more).toBe(false);
  });

  it("groups items under their workspace when there are several", () => {
    const { entries, more } = trayEntries(
      summary(
        [
          item("a"),
          item("b", "Asked", "client-x"),
          item("c", "Run tests?", "client-x"),
        ],
        7,
        ["default", "client-x"],
      ),
    );
    expect(entries.map((entry) => [entry.kind, entry.label])).toEqual([
      ["workspace", "default"],
      ["item", "Thread a: Needs approval"],
      ["workspace", "client-x"],
      ["item", "Thread b: Asked"],
      ["item", "Thread c: Run tests?"],
    ]);
    expect(entries[3]).toMatchObject({ workspace: "client-x", thread: "b" });
    expect(more).toBe(true);
  });

  it("shortens long labels to one line", () => {
    const { entries } = trayEntries(
      summary([item("a", "line one\nline two " + "x".repeat(80))]),
    );
    expect(entries[0].label).toHaveLength(60);
    expect(entries[0].label).not.toContain("\n");
    expect(entries[0].label.endsWith("…")).toBe(true);
  });
});

describe("the tray's voice items", () => {
  it("starts hands-free where New thread was, and catches up", () => {
    const started: string[] = [];
    const items = trayVoiceItems({
      startHandsFree: () => started.push("hands-free"),
      catchUp: () => started.push("catch-up"),
    });
    expect(items.map((item) => item.label)).toEqual([
      "Start Hands-Free",
      "Catch Me Up",
    ]);
    items[0].click();
    items[1].click();
    expect(started).toEqual(["hands-free", "catch-up"]);
    expect(items.some((item) => /new thread/i.test(item.label))).toBe(false);
  });

  it("routes Catch Me Up through the page gate like Start Hands-Free", async () => {
    const { ReadyGate } = await import("../desktop/ready-gate");
    const sent: string[] = [];
    const gate = new ReadyGate<{ type: string }>((event) =>
      sent.push(event.type),
    );
    // As desktop/app-services.ts posts them: each held once until the page is ready.
    const post = (type: string) =>
      gate.post({ type }, (held) => held.type === type);
    const items = trayVoiceItems({
      startHandsFree: () => post("menu-hands-free"),
      catchUp: () => post("menu-catch-up"),
    });
    items[1].click();
    items[1].click();
    items[0].click();
    expect(sent).toEqual([]);
    gate.open();
    expect(sent).toEqual(["menu-catch-up", "menu-hands-free"]);
    // The app's own handler: shared/App.tsx opens the conversation and reads a briefing.
    const { readFileSync } = await import("node:fs");
    const services = readFileSync(
      new URL("../desktop/app-services.ts", import.meta.url),
      "utf8",
    );
    expect(services).toMatch(
      /catchUp: \(\) => \{[\s\S]*?showWindow\(\)[\s\S]*?pageEvents\.post\(\s*\{ type: "menu-catch-up" \}/,
    );
    const app = readFileSync(
      new URL("../shared/App.tsx", import.meta.url),
      "utf8",
    );
    expect(app).toMatch(
      /event\.type === "menu-catch-up"[\s\S]*?catchUpRef\.current\?\.\(\)/,
    );
  });
});

describe("the tray's Start Hands-Free for a window it opens", () => {
  it("waits for the page to say it is ready, once, and not for ever", async () => {
    const { ReadyGate, READY_WAIT_MS } = await import("../desktop/ready-gate");
    let now = 0;
    const sent: string[] = [];
    const gate = new ReadyGate<{ type: string }>(
      (event) => sent.push(event.type),
      () => now,
    );
    const same = (held: { type: string }) => held.type === "menu-hands-free";
    // No page listens yet (the window was just made): held, and asked twice is once.
    gate.post({ type: "menu-hands-free" }, same);
    gate.post({ type: "menu-hands-free" }, same);
    expect(sent).toEqual([]);
    gate.open();
    expect(sent).toEqual(["menu-hands-free"]);
    // Ready: at once.
    gate.post({ type: "menu-hands-free" }, same);
    expect(sent).toHaveLength(2);
    // Reloading: held again; a request from long before is dropped.
    gate.reset();
    gate.post({ type: "menu-hands-free" }, same);
    now += READY_WAIT_MS + 1;
    gate.open();
    expect(sent).toHaveLength(2);
  });
});

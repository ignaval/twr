import { afterEach, describe, expect, it } from "vitest";
import type { Attention, Thread } from "../shared/types";
import { ARM_MS } from "../shared/arming";
import { installFakeDOM, press, type FakeElement } from "./fake-dom";

/* The attention dock (shared/AttentionDock.tsx) on the stand-in DOM: every request of the
 * workspace one at a time with its stepper, 1 and 2 answering the one shown (only once it has
 * been on screen for the guard's 600 ms, never from a field, a dialog or another request),
 * its expanded view, and nothing at all when nothing waits. */

const thread = (id: string, name: string): Thread =>
  ({
    id,
    name,
    runtime: "fake",
    box_name: "local",
    mode: "default",
    status: "waiting",
    accent: "#3366ff",
    is_orchestrator: false,
  }) as Thread;
const threads = [thread("w1", "builder"), thread("w2", "tester")];
const item = (fields: Partial<Attention>): Attention => ({
  attn_id: "a",
  revision: 1,
  thread: "hub",
  reason: "permission",
  summary: "",
  options: ["allow", "deny"],
  ...fields,
});
const p1 = item({ attn_id: "p1", thread: "w1", summary: "Run npm test" });
const q1 = item({
  attn_id: "q1",
  thread: "hub",
  reason: "question",
  summary: "Which branch?",
  options: ["main", "dev"],
});
const p2 = item({ attn_id: "p2", thread: "w2", summary: "git push" });

let unmount: (() => Promise<void>) | undefined;
afterEach(async () => {
  await unmount?.();
  unmount = undefined;
});

async function mount(items: Attention[]) {
  const document = installFakeDOM();
  (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
  // The options are on screen as soon as they are drawn: the guard counts from there.
  class Visible {
    constructor(
      private callback: (entries: { isIntersecting: boolean }[]) => void,
    ) {}
    observe() {
      this.callback([{ isIntersecting: true }]);
    }
    disconnect() {}
    unobserve() {}
    takeRecords() {
      return [];
    }
  }
  (window as any).IntersectionObserver = Visible;
  (globalThis as any).IntersectionObserver = Visible;
  const { act, createElement, useState } = await import("react");
  const { createRoot } = await import("react-dom/client");
  const { AttentionDock } = await import("../shared/AttentionDock");
  const answers: [string, string][] = [];
  let setItems!: (items: Attention[]) => void;
  function Host() {
    const [list, set] = useState(items);
    const [expanded, setExpanded] = useState(false);
    setItems = set;
    return createElement(AttentionDock, {
      items: list,
      threads,
      readOnly: false,
      onRespond: async (shown: Attention, answer: string) => {
        answers.push([shown.attn_id, answer]);
      },
      onDismiss: async () => {},
      rpc: async () => ({}),
      fail: () => {},
      expanded,
      setExpanded,
      expandedView: () =>
        createElement("p", { className: "all-requests" }, "every request"),
    });
  }
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container as unknown as Element);
  const settle = () =>
    act(async () => {
      for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
    });
  await act(async () => root.render(createElement(Host)));
  await settle();
  unmount = () => act(async () => root.unmount());
  const all = (selector: string) =>
    document.querySelectorAll(selector) as FakeElement[];
  const find = (selector: string, text?: string) => {
    const node = all(selector).find(
      (n) => text === undefined || n.textContent.includes(text),
    );
    if (!node) throw new Error(`Nothing matches ${selector} ${text ?? ""}`);
    return node;
  };
  return {
    document,
    answers,
    all,
    find,
    dock: () => find(".attention-dock"),
    set: async (next: Attention[]) => {
      await act(async () => setItems(next));
      await settle();
    },
    key: async (key: string, on?: FakeElement) => {
      await act(async () => {
        press(on ?? (document.body as unknown as FakeElement), key);
      });
      await settle();
    },
    click: async (node: FakeElement) => {
      await act(async () => {
        node.click();
      });
      await settle();
    },
    /** Lets the guard's time pass. */
    arm: () => act(() => new Promise<void>((r) => setTimeout(r, ARM_MS + 60))),
  };
}

describe("the attention dock", () => {
  it("shows the workspace's requests one at a time, the most urgent first", async () => {
    const dock = await mount([q1, p1, p2]);
    // The hub's question and both workers' permissions: all of them, not one thread's.
    expect(dock.dock().textContent).toContain("1 of 3");
    // Permission and question are equally urgent: the hub's order (oldest first) holds.
    expect(dock.dock().textContent).toContain("Which branch?");
    await dock.click(dock.find('[aria-label="Next request"]'));
    expect(dock.dock().textContent).toContain("2 of 3");
    expect(dock.dock().textContent).toContain("builder");
    expect(dock.dock().textContent).toContain("Run npm test");
    await dock.click(dock.find('[aria-label="Next request"]'));
    expect(dock.dock().textContent).toContain("tester");
    expect(
      dock.find('[aria-label="Next request"]').hasAttribute("disabled"),
    ).toBe(true);
    // ← and → step too, from anywhere in the dock but a field.
    await dock.key("ArrowLeft", dock.find(".attention-dock-expand"));
    expect(dock.dock().textContent).toContain("2 of 3");
    await dock.key("ArrowLeft", dock.find(".attention-response input"));
    expect(dock.dock().textContent).toContain("2 of 3");
  });

  it("answers the request shown with 1 and 2, once its options have been on screen 600 ms", async () => {
    const dock = await mount([p1, q1]);
    // Too soon: a key meant for what was there before answers nothing.
    await dock.key("1");
    expect(dock.answers).toEqual([]);
    await dock.arm();
    await dock.key("1");
    expect(dock.answers).toEqual([["p1", "allow"]]);
    // Answered: the next one shows, and its guard starts again.
    await dock.set([q1]);
    expect(dock.dock().textContent).toContain("Which branch?");
    await dock.key("2");
    expect(dock.answers).toHaveLength(1);
    await dock.arm();
    await dock.key("2");
    expect(dock.answers).toEqual([
      ["p1", "allow"],
      ["q1", "dev"],
    ]);
  });

  it("leaves 1 and 2 to a field, a dialog and another request's card", async () => {
    const dock = await mount([p1, p2]);
    await dock.arm();
    // Typing a note.
    await dock.key("1", dock.find(".attention-response input"));
    // Any other field on the page (the message box).
    const box = dock.document.createElement("textarea");
    dock.document.body.appendChild(box);
    await dock.key("1", box as unknown as FakeElement);
    // A card elsewhere (the inspector's, Needs you's) takes its own keys.
    const other = dock.document.createElement("article");
    other.className = "attention-card";
    const inside = dock.document.createElement("button");
    other.appendChild(inside);
    dock.document.body.appendChild(other);
    await dock.key("1", inside as unknown as FakeElement);
    // A dialog over the page.
    const dialog = dock.document.createElement("div");
    dialog.setAttribute("role", "dialog");
    dock.document.body.appendChild(dialog);
    await dock.key("1");
    expect(dock.answers).toEqual([]);
    dialog.remove();
    // 3 is no shortcut here, and modifiers are someone else's.
    await dock.key("3");
    expect(dock.answers).toEqual([]);
    await dock.key("2");
    expect(dock.answers).toEqual([["p1", "deny"]]);
  });

  it("expands into Needs you's view and folds back", async () => {
    const dock = await mount([p1]);
    // One request: no stepper.
    expect(dock.all('[aria-label="Next request"]')).toHaveLength(0);
    const expand = dock.find(".attention-dock-expand");
    expect(expand.getAttribute("aria-expanded")).toBe("false");
    await dock.click(expand);
    expect(dock.all(".attention-dock.expanded .all-requests")).toHaveLength(1);
    expect(
      dock.find(".attention-dock-expand").getAttribute("aria-expanded"),
    ).toBe("true");
    // Expanded, the number keys are the cards' own.
    await dock.arm();
    await dock.key("1");
    expect(dock.answers).toEqual([]);
    await dock.click(dock.find(".attention-dock-expand"));
    expect(dock.all(".all-requests")).toHaveLength(0);
  });

  it("draws nothing but its live region when nothing waits", async () => {
    const dock = await mount([]);
    expect(dock.all(".attention-dock")).toHaveLength(0);
    expect(dock.all("[role=status]")).toHaveLength(1);
    await dock.set([p1, p2]);
    expect(dock.all(".attention-dock")).toHaveLength(1);
    await dock.set([]);
    expect(dock.all(".attention-dock")).toHaveLength(0);
  });
});

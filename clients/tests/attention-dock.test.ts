import { afterEach, describe, expect, it } from "vitest";
import type { Attention, Thread } from "../shared/types";
import { ARM_MS } from "../shared/arming";
import { FakeEvent, installFakeDOM, press, type FakeElement } from "./fake-dom";

/* The attention dock (shared/AttentionDock.tsx) on the stand-in DOM: every request of the
 * workspace one at a time with its stepper, 1 and 2 answering the one shown (only once the
 * person has turned to it and it has been on screen, uncovered, for the guard's 600 ms; never
 * from a field, a dialog, a menu, the sidebar, the inspector or another request), the request
 * on screen staying put as others come and go, focus kept as you step, its expanded view,
 * and nothing at all when nothing waits. */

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
const p0 = item({ attn_id: "p0", thread: "w2", summary: "rm -rf build" });
const r1 = item({
  attn_id: "r1",
  thread: "w1",
  reason: "review",
  summary: "Finished: review the diff",
  options: [],
});

let unmount: (() => Promise<void>) | undefined;
afterEach(async () => {
  await unmount?.();
  unmount = undefined;
});

async function mount(items: Attention[]) {
  const document = installFakeDOM();
  (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
  // The decision buttons are on screen as soon as they are drawn: the guard counts from there.
  const observed: unknown[] = [];
  class Visible {
    constructor(
      private callback: (
        entries: { isIntersecting: boolean; target: unknown }[],
      ) => void,
    ) {}
    observe(target: unknown) {
      observed.push(target);
      this.callback([{ isIntersecting: true, target }]);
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
  let setObscured!: (obscured: boolean) => void;
  let setPlace!: (place: {
    scope: string;
    loaded: boolean;
    shown: boolean;
  }) => void;
  function Host() {
    const [list, set] = useState(items);
    const [expanded, setExpanded] = useState(false);
    const [obscured, cover] = useState(false);
    // Whose requests (hub and workspace), whether its snapshot came, and whether the dock is
    // on screen at all (another page unmounts it).
    const [place, move] = useState({
      scope: "local:default",
      loaded: true,
      shown: true,
    });
    setItems = set;
    setObscured = cover;
    setPlace = move;
    if (!place.shown) return null;
    return createElement(AttentionDock, {
      scope: place.scope,
      loaded: place.loaded,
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
      obscured,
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
  const active = () => document.activeElement as FakeElement;
  return {
    document,
    answers,
    observed,
    all,
    find,
    active,
    dock: () => find(".attention-dock"),
    card: () => find(".attention-dock .attention-card"),
    said: () => find(".attention-dock [role=status]").textContent,
    set: async (next: Attention[]) => {
      await act(async () => setItems(next));
      await settle();
    },
    place: async (
      place: Partial<{ scope: string; loaded: boolean; shown: boolean }>,
    ) => {
      await act(async () =>
        setPlace({
          scope: "local:default",
          loaded: true,
          shown: true,
          ...place,
        }),
      );
      await settle();
    },
    cover: async (obscured: boolean) => {
      await act(async () => setObscured(obscured));
      await settle();
    },
    /** A key pressed where focus is (the page, when nothing has it), or in `on`. */
    key: async (
      key: string,
      on?: FakeElement,
      init?: Record<string, unknown>,
    ) => {
      await act(async () => {
        press(
          on ?? active() ?? (document.body as unknown as FakeElement),
          key,
          init,
        );
      });
      await settle();
    },
    /** Focus moves to `node`, as a click or Tab moves it: a bubbling focusin. */
    focus: async (node: FakeElement) => {
      await act(async () => {
        node.focus();
        node.dispatchEvent(new FakeEvent("focusin", { bubbles: true }));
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
    // Nor a step someone else already took (a handler inside that prevented it).
    const handled = new FakeEvent("keydown", {
      bubbles: true,
      cancelable: true,
      key: "ArrowLeft",
    });
    handled.preventDefault();
    await dock.focus(dock.card());
    dock.card().dispatchEvent(handled);
    expect(dock.dock().textContent).toContain("2 of 3");
  });

  it("answers the request shown with 1 and 2 once you turn to it and it has been on screen 600 ms", async () => {
    const dock = await mount([p1, q1]);
    await dock.arm();
    // On screen, but nobody has turned to it yet: a key on the page answers nothing.
    await dock.key("1");
    expect(dock.answers).toEqual([]);
    // Focus moves into its card: now it does.
    await dock.focus(dock.card());
    await dock.key("1", dock.document.body as unknown as FakeElement);
    expect(dock.answers).toEqual([["p1", "allow"]]);
    // Answered: the next one shows, its guard starts again, and it waits to be turned to.
    await dock.set([q1]);
    expect(dock.dock().textContent).toContain("Which branch?");
    await dock.key("2");
    await dock.arm();
    await dock.key("2");
    expect(dock.answers).toHaveLength(1);
    await dock.focus(dock.card());
    await dock.key("2");
    expect(dock.answers).toEqual([
      ["p1", "allow"],
      ["q1", "dev"],
    ]);
  });

  it("guards each decision button, not the area around them", async () => {
    const dock = await mount([p1]);
    // The two option buttons, each watched on its own.
    expect(
      dock.observed.filter((node) =>
        (node as FakeElement).matches?.(".attention-options button"),
      ),
    ).toHaveLength(2);
  });

  it("never answers a request that slid into the place of one answered elsewhere", async () => {
    const dock = await mount([p1, p2]);
    await dock.arm();
    // Typing a note on the first.
    await dock.focus(dock.find(".attention-response input"));
    // Another device answers it: the second takes its place, and the field it was typed in
    // goes with the first, focus falling to the page.
    await dock.set([p2]);
    expect(dock.dock().textContent).toContain("git push");
    expect(dock.active()).toBe(dock.document.body);
    await dock.arm();
    await dock.key("1");
    expect(dock.answers).toEqual([]);
    // Turned to, it answers.
    await dock.focus(dock.card());
    await dock.key("1");
    expect(dock.answers).toEqual([["p2", "allow"]]);
  });

  it("takes no number key from focus left on the stepper as the request under it changes", async () => {
    const dock = await mount([q1, p1, p2]);
    const next = dock.find('[aria-label="Next request"]');
    await dock.focus(next);
    await dock.click(next);
    expect(dock.dock().textContent).toContain("Run npm test");
    await dock.arm();
    // Answered elsewhere: the third slides in under a stepper that kept focus.
    await dock.set([q1, p2]);
    expect(dock.dock().textContent).toContain("git push");
    expect(dock.find(".attention-dock-bar").contains(dock.active())).toBe(true);
    await dock.arm();
    await dock.key("1");
    expect(dock.answers).toEqual([]);
    // A step is a turn: ← to the question, → back to it, and 1 answers it.
    await dock.key("ArrowLeft");
    await dock.key("ArrowRight");
    expect(dock.dock().textContent).toContain("git push");
    await dock.arm();
    await dock.key("1");
    expect(dock.answers).toEqual([["p2", "allow"]]);
  });

  it("leaves 1 and 2 to a field, a dialog, a menu, the sidebar, the inspector and another request's card", async () => {
    const dock = await mount([p1, p2]);
    await dock.focus(dock.card());
    await dock.arm();
    const body = dock.document.body as unknown as FakeElement;
    // Typing a note.
    await dock.key("1", dock.find(".attention-response input"));
    // Any other field on the page (the message box), or an editable area.
    const box = dock.document.createElement("textarea");
    dock.document.body.appendChild(box);
    await dock.key("1", box as unknown as FakeElement);
    const editable = dock.document.createElement("div");
    (editable as any).isContentEditable = true;
    dock.document.body.appendChild(editable);
    await dock.key("1", editable as unknown as FakeElement);
    // An input method composing.
    await dock.key("1", body, { isComposing: true });
    // A card elsewhere (the inspector's, Needs you's) takes its own keys.
    const other = dock.document.createElement("article");
    other.className = "attention-card";
    const inside = dock.document.createElement("button");
    other.appendChild(inside);
    dock.document.body.appendChild(other);
    await dock.key("1", inside as unknown as FakeElement);
    // The sidebar and the inspector.
    for (const id of ["twr-sidebar", "twr-inspector"]) {
      const pane = dock.document.createElement("aside");
      pane.id = id;
      const control = dock.document.createElement("button");
      pane.appendChild(control);
      dock.document.body.appendChild(pane);
      await dock.key("1", control as unknown as FakeElement);
      pane.remove();
    }
    // A dialog over the page, a menu open on it.
    for (const open of [
      ["div", "role", "dialog"],
      ["div", "role", "menu"],
      ["details", "open", ""],
    ]) {
      const node = dock.document.createElement(open[0]);
      node.setAttribute(open[1], open[2]);
      if (open[0] === "details") node.className = "actions-menu";
      dock.document.body.appendChild(node);
      await dock.key("1", body);
      node.remove();
    }
    expect(dock.answers).toEqual([]);
    // 3 is no shortcut here, and modifiers are someone else's.
    await dock.key("3", body);
    await dock.key("1", body, { ctrlKey: true });
    expect(dock.answers).toEqual([]);
    await dock.key("2", body);
    expect(dock.answers).toEqual([["p1", "deny"]]);
  });

  it("answers nothing while something covers it, and arms again from zero after", async () => {
    const dock = await mount([p1]);
    await dock.focus(dock.card());
    await dock.arm();
    await dock.cover(true);
    await dock.arm();
    await dock.key("1");
    await dock.click(dock.find(".attention-options button", "Allow"));
    expect(dock.answers).toEqual([]);
    // Uncovered: its 600 ms start again.
    await dock.cover(false);
    await dock.key("1");
    expect(dock.answers).toEqual([]);
    await dock.arm();
    await dock.key("1");
    expect(dock.answers).toEqual([["p1", "allow"]]);
  });

  it("answers nothing when the button is covered or off screen as the key or click lands", async () => {
    const dock = await mount([p1]);
    await dock.focus(dock.card());
    await dock.arm();
    const allow = dock.find(".attention-options button", "Allow");
    const at = { left: 10, top: 10, width: 80, height: 30 };
    (allow as any).getBoundingClientRect = () => ({
      ...at,
      x: at.left,
      y: at.top,
      right: at.left + at.width,
      bottom: at.top + at.height,
    });
    // A panel that slid over it since it armed takes the point at its centre.
    const panel = dock.document.createElement("div");
    let hit: FakeElement = panel as unknown as FakeElement;
    (dock.document as any).elementFromPoint = () => hit;
    await dock.key("1");
    await dock.click(allow);
    expect(dock.answers).toEqual([]);
    // Off screen.
    at.top = 2000;
    hit = allow;
    await dock.key("1");
    expect(dock.answers).toEqual([]);
    // In view and its own.
    at.top = 10;
    await dock.key("1");
    expect(dock.answers).toEqual([["p1", "allow"]]);
  });

  it("keeps the request on screen as a more urgent one arrives", async () => {
    // First shown with nothing chosen yet: a finished turn to review.
    const dock = await mount([r1]);
    expect(dock.dock().textContent).toContain("review the diff");
    // A permission, more urgent, arrives and sorts first: the one being read stays.
    await dock.set([r1, p1]);
    expect(dock.dock().textContent).toContain("2 of 2");
    expect(dock.dock().textContent).toContain("review the diff");
    // Once it goes, the one now at its place shows.
    await dock.set([p1]);
    expect(dock.dock().textContent).toContain("Run npm test");
  });

  it("keeps the request that took a stepped-to one's place as others come and go", async () => {
    const dock = await mount([q1, p1, p2]);
    await dock.click(dock.find('[aria-label="Next request"]'));
    expect(dock.dock().textContent).toContain("Run npm test");
    // The one stepped to is answered: the one now at its place shows…
    await dock.set([q1, p2]);
    expect(dock.dock().textContent).toContain("git push");
    expect(dock.dock().textContent).toContain("2 of 2");
    // …and stays as another arrives ahead of it.
    await dock.set([p0, q1, p2]);
    expect(dock.dock().textContent).toContain("git push");
    expect(dock.dock().textContent).toContain("3 of 3");
    // And as one ahead of it goes.
    await dock.set([p0, p2]);
    expect(dock.dock().textContent).toContain("git push");
  });

  it("keeps focus on the stepper as you step, and says where you are", async () => {
    const dock = await mount([q1, p1, p2]);
    await dock.focus(dock.find('[aria-label="Next request"]'));
    const inDock = () => {
      const node = dock.active();
      expect(node).not.toBe(dock.document.body);
      expect(dock.dock().contains(node)).toBe(true);
      expect(node.hasAttribute("disabled")).toBe(false);
      return node.getAttribute("aria-label");
    };
    // → from where focus is, again and again.
    await dock.key("ArrowRight");
    expect(inDock()).toBe("Next request");
    expect(dock.said()).toBe(
      "Request 2 of 3: builder, permission, Run npm test",
    );
    await dock.key("ArrowRight");
    // The last: Next is disabled, so focus moves to Previous.
    expect(dock.dock().textContent).toContain("3 of 3");
    expect(inDock()).toBe("Previous request");
    expect(dock.said()).toBe("Request 3 of 3: tester, permission, git push");
    await dock.key("ArrowLeft");
    await dock.key("ArrowLeft");
    expect(dock.dock().textContent).toContain("1 of 3");
    expect(inDock()).toBe("Next request");
    expect(dock.said()).toBe("Request 1 of 3: twr, question, Which branch?");
    // By the buttons too.
    await dock.click(dock.active());
    await dock.click(dock.active());
    expect(dock.dock().textContent).toContain("3 of 3");
    expect(inDock()).toBe("Previous request");
    // All but one answered elsewhere: the stepper goes, focus to the expand control.
    await dock.set([p2]);
    expect(inDock()).toBe("Show all requests");
  });

  it("expands into Needs you's view and folds back, its control where it was", async () => {
    const dock = await mount([p1]);
    // One request: no stepper.
    expect(dock.all('[aria-label="Next request"]')).toHaveLength(0);
    const expand = dock.find(".attention-dock-expand");
    expect(expand.getAttribute("aria-expanded")).toBe("false");
    await dock.focus(expand);
    await dock.click(expand);
    expect(dock.all(".attention-dock.expanded .all-requests")).toHaveLength(1);
    // The same control, still focused.
    expect(dock.find(".attention-dock-expand")).toBe(expand);
    expect(dock.active()).toBe(expand);
    expect(expand.getAttribute("aria-expanded")).toBe("true");
    // Expanded, the number keys are the cards' own.
    await dock.arm();
    await dock.key("1");
    expect(dock.answers).toEqual([]);
    await dock.click(dock.find(".attention-dock-expand"));
    expect(dock.all(".all-requests")).toHaveLength(0);
    expect(dock.find(".attention-dock-expand")).toBe(expand);
  });

  it("minimizes to one line, says what came since, and shows the card again", async () => {
    const dock = await mount([p1, p2]);
    const minimize = dock.find(".attention-dock-minimize");
    await dock.focus(minimize);
    await dock.click(minimize);
    // One line: no card, how many wait, and focus on it.
    expect(dock.all(".attention-dock .attention-card")).toHaveLength(0);
    expect(dock.dock().className).toContain("minimized");
    const bar = dock.find(".attention-dock-restore");
    expect(bar.textContent).toContain("2 requests need you");
    expect(bar.getAttribute("aria-expanded")).toBe("false");
    expect(dock.active()).toBe(bar);
    expect(dock.all(".attention-dock-mini-new")).toHaveLength(0);
    // The card is hidden: its number keys answer nothing.
    await dock.arm();
    await dock.key("1");
    expect(dock.answers).toEqual([]);
    // A request that comes meanwhile is counted, named and marked new, never hidden quietly.
    await dock.set([p1, p2, q1]);
    expect(dock.find(".attention-dock-restore").textContent).toContain(
      "3 requests need you",
    );
    expect(dock.find(".attention-dock-mini-new").textContent).toBe("1 new");
    expect(dock.find(".attention-dock-mini-what").textContent).toContain(
      "Which branch?",
    );
    expect(
      dock.find(".attention-dock-restore").getAttribute("aria-label"),
    ).toBe("Show the request. 3 requests need you, 1 new");
    // Kept for the session.
    const { MINIMIZED_KEY } = await import("../shared/AttentionDock");
    const key = `${MINIMIZED_KEY}:local:default`;
    expect(JSON.parse(sessionStorage.getItem(key)!)).toEqual(["p1", "p2"]);
    // Shown again: the card, and focus on Minimize, where it was.
    await dock.click(dock.find(".attention-dock-restore"));
    expect(dock.all(".attention-dock .attention-card")).toHaveLength(1);
    expect(dock.active()).toBe(dock.find(".attention-dock-minimize"));
    expect(sessionStorage.getItem(key)).toBeNull();
  });

  it("shows the next request in full once every one was answered", async () => {
    const dock = await mount([p1]);
    await dock.click(dock.find(".attention-dock-minimize"));
    expect(dock.all(".attention-dock .attention-card")).toHaveLength(0);
    await dock.set([]);
    await dock.set([p2]);
    expect(dock.all(".attention-dock.minimized")).toHaveLength(0);
    expect(dock.card().textContent).toContain("git push");
  });

  it("names the newest request that came since, not the most urgent", async () => {
    const dock = await mount([r1]);
    await dock.click(dock.find(".attention-dock-minimize"));
    // A permission (more urgent) came first, then a review: the review is the newest.
    await dock.set([
      r1,
      p1,
      item({ ...r1, attn_id: "r2", summary: "Review b" }),
    ]);
    expect(dock.find(".attention-dock-mini-new").textContent).toBe("2 new");
    expect(dock.find(".attention-dock-mini-what").textContent).toContain(
      "Review b",
    );
  });

  it("keeps the minimized line per hub and workspace, and while the dock is off screen", async () => {
    const dock = await mount([p1, p2]);
    await dock.click(dock.find(".attention-dock-minimize"));
    // Another workspace (or hub): its own requests, in full, with nothing called new.
    await dock.place({ scope: "local:other" });
    await dock.set([q1]);
    expect(dock.all(".attention-dock.minimized")).toHaveLength(0);
    expect(dock.card().textContent).toContain("Which branch?");
    await dock.place({ scope: "remote-hub:default" });
    expect(dock.all(".attention-dock.minimized")).toHaveLength(0);
    // Back: still minimized. As it connects its list is empty for a moment (no snapshot
    // yet): that answers nothing.
    await dock.place({ scope: "local:default", loaded: false });
    await dock.set([]);
    await dock.set([p1, p2]);
    await dock.place({ scope: "local:default" });
    expect(dock.all(".attention-dock.minimized")).toHaveLength(1);
    expect(dock.all(".attention-dock-mini-new")).toHaveLength(0);
    // Another page (the dock unmounted) and back: still minimized.
    await dock.place({ shown: false });
    await dock.place({});
    expect(dock.all(".attention-dock.minimized")).toHaveLength(1);
  });

  it("shows what waits in full once the requests it was minimized over were answered, even off screen", async () => {
    const dock = await mount([p1]);
    await dock.click(dock.find(".attention-dock-minimize"));
    await dock.place({ shown: false });
    // Answered elsewhere while the dock was off screen, and a new request came.
    await dock.set([p2]);
    await dock.place({});
    expect(dock.all(".attention-dock.minimized")).toHaveLength(0);
    expect(dock.card().textContent).toContain("git push");
  });

  it("expands from the minimized line into Needs you", async () => {
    const dock = await mount([p1, p2]);
    await dock.click(dock.find(".attention-dock-minimize"));
    await dock.click(dock.find(".attention-dock-expand"));
    expect(dock.all(".attention-dock.expanded .all-requests")).toHaveLength(1);
    // Folded back, the card shows: expanding from the line ended minimized.
    await dock.click(dock.find(".attention-dock-expand"));
    expect(dock.all(".attention-dock .attention-card")).toHaveLength(1);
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

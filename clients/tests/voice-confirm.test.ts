import { afterEach, describe, expect, it } from "vitest";
import type {
  Attention,
  Briefing,
  Thread,
  VoiceProposal,
} from "../shared/types";
import type { ApprovalState } from "../shared/spokenApprovals";
import type { LocalBriefing } from "../shared/briefing";
import { ARM_MS } from "../shared/arming";
import { FakeEvent, installFakeDOM, type FakeElement } from "./fake-dom";

/* A spoken approval on screen (shared/VoiceConfirmCard.tsx, as the attention dock pins it):
 * Confirm is a tap on the request's own answer, under every request card's rules (600 ms on
 * screen, a press begun once armed, nothing over it, the revision read back); Never mind
 * cancels; the next request is a one-line peek, with its 🔒 Screen only badge. And a
 * briefing in the conversation (shared/BriefingBlock.tsx): a row per worker that opens its
 * drawer, the line being read marked, its controls. */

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
const threads = [thread("w1", "web"), thread("w2", "auth")];
const item = (fields: Partial<Attention>): Attention => ({
  attn_id: "a",
  revision: 1,
  thread: "w1",
  reason: "permission",
  summary: "",
  options: ["allow", "deny"],
  ...fields,
});
const p1 = item({ attn_id: "p1", revision: 3, summary: "git push" });
const d1 = item({
  attn_id: "d1",
  thread: "w2",
  summary: "Delete 5 threads?",
  screen_only: "it deletes 5 threads",
});
const proposal: VoiceProposal = {
  token: "tok",
  attn_id: "p1",
  revision: 3,
  thread: "w1",
  thread_name: "web",
  reason: "permission",
  option: "allow",
  verb: "allow",
  readback:
    "web wants to run git push. To allow it, say confirm allow, or never mind.",
  confirm_phrase: "confirm allow",
  expires_at: "2026-12-04T10:00:20Z",
  window_ms: 20_000,
};

let unmount: (() => Promise<void>) | undefined;
afterEach(async () => {
  await unmount?.();
  unmount = undefined;
});

async function render(node: (h: typeof import("react")) => unknown) {
  const document = installFakeDOM();
  (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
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
  (window as any).IntersectionObserver = Visible;
  (globalThis as any).IntersectionObserver = Visible;
  const React = await import("react");
  const { createRoot } = await import("react-dom/client");
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container as unknown as Element);
  const settle = () =>
    React.act(async () => {
      for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
    });
  let rerender!: () => void;
  function Host() {
    const [, bump] = React.useState(0);
    rerender = () => bump((n) => n + 1);
    return node(React) as React.ReactElement;
  }
  await React.act(async () => root.render(React.createElement(Host)));
  await settle();
  unmount = () => React.act(async () => root.unmount());
  const all = (selector: string) =>
    document.querySelectorAll(selector) as FakeElement[];
  const find = (selector: string, text?: string) => {
    const found = all(selector).find(
      (n) => text === undefined || n.textContent.includes(text),
    );
    if (!found) throw new Error(`Nothing matches ${selector} ${text ?? ""}`);
    return found;
  };
  return {
    document,
    all,
    find,
    update: async () => {
      await React.act(async () => rerender());
      await settle();
    },
    click: async (target: FakeElement) => {
      await React.act(async () => target.click());
      await settle();
    },
    pointerDown: async (target: FakeElement) => {
      await React.act(async () => {
        target.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true }));
      });
    },
    arm: () =>
      React.act(() => new Promise<void>((r) => setTimeout(r, ARM_MS + 60))),
  };
}

async function dock(
  items: Attention[],
  state: Partial<ApprovalState> = {},
  minimizedOver?: string[],
) {
  const { AttentionDock } = await import("../shared/AttentionDock");
  const confirmed: Attention[] = [];
  let cancelled = 0;
  const approval: ApprovalState = {
    proposal,
    heard: "allow it",
    phase: "open",
    closesAt: Date.now() + 7_000,
    windowMs: 10_000,
    ...state,
  };
  const view = await render((React) => {
    // The dock minimized before the approval began (AttentionDock's session key).
    if (minimizedOver)
      sessionStorage.setItem(
        "twr.attention.minimized:",
        JSON.stringify(minimizedOver),
      );
    return React.createElement(AttentionDock, {
      items,
      threads,
      readOnly: false,
      onRespond: async () => {},
      onDismiss: async () => {},
      rpc: async () => ({}),
      fail: () => {},
      expanded: false,
      setExpanded: () => {},
      expandedView: () => null,
      approval: {
        state: approval,
        onConfirm: async (answered: Attention) => {
          confirmed.push(answered);
        },
        onCancel: () => {
          cancelled++;
        },
      },
    });
  });
  return {
    ...view,
    confirmed,
    cancelled: () => cancelled,
    yes: () => view.find("[data-voice-confirm]"),
    no: () => view.find("[data-voice-never-mind]"),
  };
}

describe("a spoken approval on screen", () => {
  it("shows its card even while the dock is minimized", async () => {
    const d = await dock([p1, d1], {}, ["p1", "d1"]);
    expect(d.all(".attention-dock.minimized")).toHaveLength(0);
    expect(
      d.all(".attention-dock.confirming .voice-confirm-card"),
    ).toHaveLength(1);
  });

  it("keeps Confirm and Never mind in view as a long request scrolls", async () => {
    // What `dockArea` marks, the stylesheet pins (dock-layout.test.ts); nothing has a size here.
    const d = await dock([p1]);
    expect(
      d.find(".attention-dock.confirming .attention-dock-item").dataset.pin,
    ).toBe("answers");
  });

  it("shows what was heard, the read-back, the time left and which request it answers", async () => {
    const d = await dock([p1, d1]);
    const card = d.find(".attention-dock.confirming .voice-confirm-card");
    expect(card.textContent).toContain("Confirm by voice");
    expect(card.textContent).toContain("Heard: “allow it”");
    expect(card.textContent).toContain("say confirm allow, or never mind");
    expect(card.textContent).toMatch(/closes in \ds/);
    expect(card.textContent).toContain("Answers request web·p1 @ rev 3 only");
    expect(d.yes().textContent).toBe("Confirm allow");
    // The bold phrases of the read-back.
    expect(
      d.all(".voice-confirm-readback b").map((b) => b.textContent),
    ).toEqual(["confirm allow", "never mind"]);
    // A screen reader is never handed the phrase: not the button's name, not the read-back.
    expect(d.yes().getAttribute("aria-label")).toBe("Allow by tap");
    expect(d.find(".voice-confirm-readback").getAttribute("aria-hidden")).toBe(
      "true",
    );
    const described = d.find(".voice-confirm-card .sr-only").textContent;
    expect(described).not.toMatch(/confirm\s+allow/i);
    expect(described).toContain("the confirmation phrase on screen");
  });
  it("shows a question's own text on screen (its read-back never says it)", async () => {
    const question = item({
      attn_id: "p1",
      revision: 3,
      reason: "question",
      summary: "Ship it now, or wait for review?",
    });
    const d = await dock([question], {
      proposal: {
        ...proposal,
        reason: "question",
        option: "yes",
        verb: "yes",
        readback:
          "web asks a question. To answer yes, say confirm yes, or never mind.",
        confirm_phrase: "confirm yes",
      },
    });
    expect(d.find(".voice-confirm-question").textContent).toContain(
      "Ship it now, or wait for review?",
    );
  });
  it("says it is still reading back before the window opens", async () => {
    const d = await dock([p1], { phase: "reading", closesAt: undefined });
    expect(d.find(".voice-confirm-time").textContent).toBe("Reading it back…");
    expect(d.find(".voice-confirm-bar").getAttribute("aria-valuetext")).toBe(
      "Opens once it is read back",
    );
  });
  it("Confirm answers only once armed, from a press begun then", async () => {
    const d = await dock([p1]);
    // Too soon: nothing.
    await d.click(d.yes());
    expect(d.confirmed).toEqual([]);
    // A press that began before it armed and lands after it: nothing.
    await d.pointerDown(d.yes());
    await d.arm();
    await d.click(d.yes());
    expect(d.confirmed).toEqual([]);
    // A fresh press, armed: the request at the revision read back.
    await d.pointerDown(d.yes());
    await d.click(d.yes());
    expect(d.confirmed.map((i) => [i.attn_id, i.revision])).toEqual([
      ["p1", 3],
    ]);
  });
  it("Confirm answers nothing once the request changed since it was read back", async () => {
    const d = await dock([{ ...p1, revision: 4 }]);
    await d.arm();
    expect(d.yes().hasAttribute("disabled")).toBe(true);
    await d.click(d.yes());
    expect(d.confirmed).toEqual([]);
    expect(d.find(".voice-confirm-changed").textContent).toContain(
      "That request changed",
    );
  });
  it("Never mind cancels", async () => {
    const d = await dock([p1]);
    await d.click(d.no());
    expect(d.cancelled()).toBe(1);
  });
  it("peeks at the next request, with its Screen only badge", async () => {
    const d = await dock([p1, d1]);
    const next = d.find(".attention-dock-next");
    expect(next.textContent).toContain("Next · 2 of 2");
    expect(next.textContent).toContain("Delete 5 threads?");
    const badge = d.find(".attention-dock-next .screen-only-badge");
    expect(badge.getAttribute("aria-label")).toBe(
      "Screen only: it deletes 5 threads",
    );
    expect(badge.getAttribute("title")).toContain("it deletes 5 threads");
  });
});

describe("the screen-only badge", () => {
  it("marks a request card the hub keeps to the screen", async () => {
    const { AttentionCard } = await import("../shared/AttentionViews");
    const view = await render((React) =>
      React.createElement(AttentionCard, {
        item: d1,
        thread: threads[1],
        readOnly: false,
        onRespond: async () => {},
        onDismiss: async () => {},
        rpc: async () => ({}),
        fail: () => {},
      }),
    );
    const badge = view.find(".attention-card .screen-only-badge");
    expect(badge.textContent).toContain("Screen only");
    expect(badge.getAttribute("aria-label")).toBe(
      "Screen only: it deletes 5 threads",
    );
  });
});

describe("a briefing in the conversation", () => {
  const briefing: Briefing = {
    workspace: "default",
    kind: "catch_up",
    generated_at: "2026-12-04T10:00:00Z",
    lines: [
      {
        thread: "w2",
        thread_name: "auth",
        state: "waiting",
        text: "auth needs you: allow npm test?",
        attn_id: "q",
      },
      {
        thread: "w1",
        thread_name: "web",
        state: "finished",
        text: "web finished: the docs build passes.",
      },
      {
        thread: null,
        thread_name: null,
        state: "idle",
        text: "+4 idle",
        count: 4,
      },
    ],
    summary: "Only auth needs you right now.",
    counts: { waiting: 1, working: 0, failed: 0, finished: 1, idle: 4 },
  };
  const local: LocalBriefing = {
    id: "b1",
    kind: "catch_up",
    workspace: "default",
    at: "2026-12-04T10:00:00Z",
    briefing,
  };
  async function block(reading?: { line?: number; at: number; of: number }) {
    const { BriefingBlock } = await import("../shared/BriefingBlock");
    const opened: string[] = [];
    const controls: string[] = [];
    let read = 0;
    const view = await render((React) =>
      React.createElement(BriefingBlock, {
        item: local,
        threads,
        reading,
        canRead: true,
        onOpenThread: (id: string) => void opened.push(id),
        onRead: () => void read++,
        onControl: (c: string) => void controls.push(c),
      }),
    );
    return { ...view, opened, controls, read: () => read };
  }
  it("shows a row per worker, its state in an icon and a word, each opening its drawer", async () => {
    const b = await block();
    expect(b.find(".briefing-summary").textContent).toBe(
      "Only auth needs you right now.",
    );
    const rows = b.all(".briefing-row");
    expect(rows).toHaveLength(3);
    expect(rows[0].textContent).toContain("Needs you");
    expect(rows[0].querySelector("svg")).toBeTruthy();
    expect(rows[1].textContent).toContain("Finished");
    // The folded idle line opens nothing.
    expect(rows[2].querySelector("button")).toBeNull();
    expect(b.find(".briefing-meta").textContent).toContain("6 threads");
    await b.click(b.find("button.briefing-open", "auth"));
    expect(b.opened).toEqual(["w2"]);
    // Reading aloud is playback: a play icon, not a speaker (that is a volume control).
    const readAgain = b.find('[aria-label="Read the briefing aloud"]');
    expect(readAgain.querySelector("svg.lucide-play")).toBeTruthy();
    await b.click(readAgain);
    expect(b.read()).toBe(1);
  });
  it("marks the line being read, with Skip, Repeat and Quiet", async () => {
    const b = await block({ line: 1, at: 3, of: 4 });
    const rows = b.all(".briefing-row");
    expect(rows[1].getAttribute("aria-current")).toBe("true");
    expect(rows[1].className).toContain("reading");
    expect(rows[0].getAttribute("aria-current")).toBeNull();
    expect(b.find(".briefing-progress").textContent).toContain(
      "reading 3 of 4",
    );
    for (const label of [
      "Skip to the next line",
      "Repeat this line",
      "Quiet: stop reading the briefing",
    ])
      await b.click(b.find(`[aria-label="${label}"]`));
    expect(b.controls).toEqual(["skip", "repeat", "quiet"]);
    // Quiet stops playback: a stop icon, not a mute one.
    expect(
      b
        .find('[aria-label="Quiet: stop reading the briefing"]')
        .querySelector("svg.lucide-square"),
    ).toBeTruthy();
  });
});

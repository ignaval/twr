import { afterEach, describe, expect, it, vi } from "vitest";
import {
  ReadingStore,
  matchChunk,
  readingTarget,
  textOf,
  tokens,
} from "../shared/readingHighlight";
import { phoneRemoteAction } from "../shared/phoneControls";
import { speakerReading } from "../shared/speakerReading";
import { readingBlock, readingBlocks } from "../shared/transcript";
import type { HubEvent } from "../shared/types";
import { installFakeDOM, type FakeDocument } from "./fake-dom";

/* The sentence read aloud, highlighted in the conversation (shared/readingHighlight.ts):
 * finding a speaker's utterance in a message's text, and marking it in the page. */

const words = (text: string) => tokens(text);
/** The text a match covers. */
const covered = (text: string, chunk: string, from = 0) => {
  const hay = words(text);
  const m = matchChunk(hay, chunk, from);
  return m && text.slice(hay[m.first].start, hay[m.last].end);
};

describe("finding an utterance in a message's text", () => {
  const reply =
    "I checked the api thread. The webhook test flakes because the retry waits 2s. " +
    "See [the PR](https://github.com/acme/api/pull/7) for details. Don't merge yet.";

  it("finds each sentence by its words, whatever the punctuation and case", () => {
    expect(covered(reply, "I checked the api thread.")).toBe(
      "I checked the api thread",
    );
    expect(
      covered(reply, "the webhook test FLAKES, because the retry waits 2s"),
    ).toBe("The webhook test flakes because the retry waits 2s");
    // Apostrophes are part of the word, typographic or not.
    expect(covered(reply, "Don’t merge yet.")).toBe("Don't merge yet");
  });

  it("tolerates what speech says differently: a link's words, a dropped word", () => {
    // The voice reads a link as its text (and a bare URL as "link to …").
    expect(covered(reply, "See the PR for details.")).toBe(
      "See [the PR](https://github.com/acme/api/pull/7) for details",
    );
    // Speech that adds "link to github.com" for a bare URL still finds the sentence.
    const bare = "Open https://github.com/acme/api/pull/7 when CI is green.";
    expect(covered(bare, "Open link to github.com when CI is green.")).toBe(
      "Open https://github.com/acme/api/pull/7 when CI is green",
    );
  });

  it("covers an utterance of several sentences, across paragraphs and list items", () => {
    const text = "Done.\n\n- api: tests pass\n- web: ready to push\n\nNext?";
    expect(covered(text, "Done. api: tests pass. web: ready to push.")).toBe(
      "Done.\n\n- api: tests pass\n- web: ready to push",
    );
  });

  it("reads in order: a sentence said twice is the one after the last", () => {
    const text = "Tests pass. Then I pushed. Tests pass.";
    const hay = words(text);
    const first = matchChunk(hay, "Tests pass.", 0)!;
    expect(first.first).toBe(0);
    const again = matchChunk(hay, "Tests pass.", first.last + 1)!;
    expect(text.slice(hay[again.first].start)).toBe("Tests pass.");
  });

  it("finds nothing rather than the wrong thing", () => {
    // Not in the text at all.
    expect(covered(reply, "The database migration finished cleanly.")).toBe(
      undefined,
    );
    // Only some of its words: not enough.
    expect(covered(reply, "the api test waits for the database to merge")).toBe(
      undefined,
    );
    // In two places, neither after where the reading is: which one is unknown.
    const twice = "Tests pass. Then I pushed. Tests pass. Done.";
    const hay = words(twice);
    expect(matchChunk(hay, "Tests pass.", hay.length)).toBeUndefined();
    // One word (a workspace's name said before a message, "work:") never lights up the
    // first such word of a longer text.
    expect(covered("a quick fix for a test", "a:")).toBeUndefined();
    expect(covered("Done.", "Done.")).toBe("Done");
    expect(covered(reply, "")).toBeUndefined();
  });
});

describe("which message an utterance is of", () => {
  const event = (seq: number, text: string, final = true): HubEvent =>
    ({
      id: `e${seq}`,
      thread: "orch",
      seq,
      turn: seq,
      ts: "2026-12-01T10:00:00Z",
      kind: "agent.text",
      data: final ? { text } : { delta: true, text },
    }) as HubEvent;
  const events = [
    event(1, "The api tests pass. Web is next."),
    event(3, "Web is ready to push. Shall I?"),
    event(5, "Pushed. Web is next on the list."),
  ];

  it("names it by the speaker's ids", () => {
    expect(
      readingTarget(events, {
        thread: "orch",
        seq: 3,
        chunk: 1,
        text: "Web is ready to push.",
      }),
    ).toEqual({ id: "e3", chunk: 1, text: "Web is ready to push." });
    // Another thread's, or one not loaded: none.
    expect(readingTarget(events, { thread: "w1", seq: 3 })).toBeUndefined();
    expect(readingTarget(events, undefined)).toBeUndefined();
  });

  it("with words only, finds the one reply that has them, else none", () => {
    expect(readingTarget(events, { text: "Shall I?" })?.id).toBe("e3");
    // In two replies: none, unless it is the one read so far.
    expect(readingTarget(events, { text: "Web is next." })).toBeUndefined();
    expect(readingTarget(events, { text: "Web is next." }, "e5")?.id).toBe(
      "e5",
    );
    expect(readingTarget(events, { text: "Nothing like this." })).toBe(
      undefined,
    );
  });

  it("works out a list's messages once, for every utterance read from it", () => {
    const blocks = readingBlocks(events, "orch");
    expect(readingBlocks(events, "orch")).toBe(blocks);
    const found = readingBlock(events, "orch", 3);
    expect(found?.id).toBe("e3");
    // The same message (not one built again) for each utterance of it.
    expect(readingBlock(events, "orch", 3)).toBe(found);
    expect(readingTarget(events, { thread: "orch", seq: 3 })?.id).toBe("e3");
    // A new event makes a new list: what it has is found.
    const more = [...events, event(7, "Done.")];
    expect(readingBlocks(more, "orch")).not.toBe(blocks);
    expect(readingBlock(events, "orch", 7)).toBeUndefined();
    expect(readingBlock(more, "orch", 7)?.id).toBe("e7");
  });

  it("tells only of a change", () => {
    const store = new ReadingStore();
    const heard = vi.fn();
    store.subscribe(heard);
    store.set({ id: "e3", text: "Shall I?", chunk: 2 });
    store.set({ id: "e3", text: "Shall I?", chunk: 2 });
    expect(heard).toHaveBeenCalledTimes(1);
    store.set(undefined);
    expect(heard).toHaveBeenCalledTimes(2);
  });
});

describe("a speaker's report of what it reads", () => {
  it("keeps the ids, the counts and the words it can trust", () => {
    expect(
      speakerReading({ thread: "t", seq: 4, chunk: 2, of: 5, text: "Hi." }),
    ).toEqual({ thread: "t", seq: 4, chunk: 2, of: 5, text: "Hi." });
    expect(
      speakerReading({
        thread: "t",
        seq: 4,
        chunk: -1,
        text: "x".repeat(2000),
      }),
    ).toEqual({ thread: "t", seq: 4 });
    expect(speakerReading({ seq: 4 })).toBeUndefined();
    expect(speakerReading(null)).toBeUndefined();
  });
});

describe("marking it in the page", () => {
  let doc: FakeDocument;
  const restore: (() => void)[] = [];
  afterEach(() => {
    while (restore.length) restore.pop()!();
  });
  /** A message body as Markdown renders it. */
  const body = () => {
    doc = installFakeDOM() as FakeDocument;
    const root = doc.createElement("div");
    root.className = "message-body";
    const p = (text: string) => {
      const el = doc.createElement("p");
      el.appendChild(doc.createTextNode(text));
      root.appendChild(el);
      return el;
    };
    const first = p("The api tests pass. ");
    const strong = doc.createElement("strong");
    strong.appendChild(doc.createTextNode("Web"));
    first.appendChild(strong);
    first.appendChild(doc.createTextNode(" is ready to push."));
    const pre = doc.createElement("pre");
    pre.appendChild(doc.createTextNode("git push origin web"));
    root.appendChild(pre);
    p("Shall I push it?");
    return root as unknown as HTMLElement;
  };
  /** The Highlight API, as Chromium and Safari have it. */
  const highlightApi = () => {
    const registry = new Map<string, any>();
    class Highlight {
      ranges: any[];
      constructor(...ranges: any[]) {
        this.ranges = ranges;
      }
    }
    const g = globalThis as any;
    const before = { CSS: g.CSS, Highlight: g.Highlight };
    g.CSS = { highlights: registry };
    g.Highlight = Highlight;
    (doc as any).createRange = (): any => ({
      setStart(node: Node, offset: number) {
        this.start = { node, offset };
      },
      setEnd(node: Node, offset: number) {
        this.end = { node, offset };
      },
      getBoundingClientRect: () => ({ top: 0, bottom: 0, height: 0 }),
    });
    restore.push(() => {
      g.CSS = before.CSS;
      g.Highlight = before.Highlight;
    });
    return registry;
  };

  it("joins a message's text by blocks, without its code blocks", async () => {
    const root = body();
    expect(textOf(root as any).text.replace(/\n+/g, "|")).toBe(
      "|The api tests pass. Web is ready to push.|Shall I push it?|",
    );
  });

  it("highlights exactly the sentence's words, across inline elements", async () => {
    const { markReading, READING_HIGHLIGHT } =
      await import("../shared/readingHighlight");
    const root = body();
    const registry = highlightApi();
    const marked = markReading(root, "Web is ready to push.")!;
    expect(marked).toBeTruthy();
    const range = registry.get(READING_HIGHLIGHT).ranges[0];
    // From the start of "Web" (inside <strong>) to the end of "push" (after it).
    expect(range.start.node.data).toBe("Web");
    expect(range.start.offset).toBe(0);
    expect(range.end.node.data).toBe(" is ready to push.");
    // With its full stop.
    expect(range.end.offset).toBe(" is ready to push.".length);
    marked.clear();
    expect(registry.has(READING_HIGHLIGHT)).toBe(false);
    // Not there: nothing is marked.
    expect(markReading(root, "git push origin web, then deploy.")).toBe(
      undefined,
    );
    expect(registry.size).toBe(0);
  });

  it("marks the sentence's blocks where the browser has no Highlight API", async () => {
    const { markReading, READING_ATTRIBUTE } =
      await import("../shared/readingHighlight");
    const root = body();
    const marked = markReading(root, "Shall I push it?")!;
    const blocks = (root as any).querySelectorAll(`[${READING_ATTRIBUTE}]`);
    expect(blocks.map((b: any) => b.textContent)).toEqual(["Shall I push it?"]);
    marked.clear();
    expect(
      (root as any).querySelectorAll(`[${READING_ATTRIBUTE}]`),
    ).toHaveLength(0);
  });
});

describe("a phone's headset buttons", () => {
  const now = { speaking: false, handsFree: false, talking: false };
  it("are Quiet while twr speaks, else hands-free on or off", () => {
    expect(
      phoneRemoteAction("togglePlayPause", { ...now, speaking: true }),
    ).toBe("quiet");
    expect(phoneRemoteAction("togglePlayPause", now)).toBe("startHandsFree");
    expect(
      phoneRemoteAction("togglePlayPause", { ...now, handsFree: true }),
    ).toBe("endHandsFree");
    expect(phoneRemoteAction("pause", { ...now, speaking: true })).toBe(
      "quiet",
    );
    expect(phoneRemoteAction("stop", now)).toBe("stop");
    expect(phoneRemoteAction("talkStart", now)).toBe("talkStart");
    expect(phoneRemoteAction("talkEnd", { ...now, talking: true })).toBe(
      "talkEnd",
    );
  });

  it("never start listening from a bare play, off the screen, or just after twr spoke", () => {
    expect(phoneRemoteAction("play", now)).toBeUndefined();
    for (const context of [
      { ...now, background: true },
      { ...now, recentlySpoke: true },
    ]) {
      expect(phoneRemoteAction("togglePlayPause", context)).toBeUndefined();
      expect(phoneRemoteAction("talkStart", context)).toBeUndefined();
      // Quiet and off still work.
      expect(
        phoneRemoteAction("togglePlayPause", { ...context, speaking: true }),
      ).toBe("quiet");
      expect(
        phoneRemoteAction("togglePlayPause", { ...context, handsFree: true }),
      ).toBe("endHandsFree");
    }
  });
});

describe("following a reading in a message on screen", () => {
  /** A message body of four paragraphs, a sentence said twice, read through
   * `useReadingHighlight` (blocks marked: no Highlight API here), mounted and unmounted as a
   * long conversation does. */
  async function rig() {
    const doc = installFakeDOM() as FakeDocument;
    (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
    // A MutationObserver that tells when it is asked to: the text changed under it.
    const observers: { observing: boolean; changed: () => void }[] = [];
    const g = globalThis as any;
    const before = g.MutationObserver;
    g.MutationObserver = class {
      entry: { observing: boolean; changed: () => void };
      constructor(callback: () => void) {
        this.entry = { observing: false, changed: () => callback() };
        observers.push(this.entry);
      }
      observe() {
        this.entry.observing = true;
      }
      disconnect() {
        this.entry.observing = false;
      }
    };
    const React = await import("react");
    const { createRoot } = await import("react-dom/client");
    const {
      ReadingContext,
      ReadingStore,
      useReadingHighlight,
      READING_ATTRIBUTE,
    } = await import("../shared/readingHighlight");
    const store = new ReadingStore();
    const lines = [
      "Tests pass.",
      "Then I pushed.",
      "Tests pass.",
      "All done now.",
    ];
    function Body() {
      const ref = React.useRef<HTMLDivElement>(null);
      useReadingHighlight(ref, "e1");
      return React.createElement(
        "div",
        { ref },
        ...lines.map((line, i) => React.createElement("p", { key: i }, line)),
      );
    }
    let root: ReturnType<typeof createRoot> | undefined;
    let container: any;
    const mount = () =>
      React.act(async () => {
        container = doc.createElement("div");
        doc.body.appendChild(container);
        root = createRoot(container as unknown as Element);
        root.render(
          React.createElement(
            ReadingContext.Provider,
            { value: store },
            React.createElement(Body),
          ),
        );
      });
    const unmount = () =>
      React.act(async () => {
        root?.unmount();
        root = undefined;
        container?.remove?.();
      });
    const read = (text: string, chunk?: number, id = "e1") =>
      React.act(async () => store.set({ id, text, chunk }));
    /** Which paragraphs are marked, by index. */
    const marked = () =>
      (container?.querySelectorAll("p") ?? [])
        .map((p: any, i: number) =>
          p.getAttribute(READING_ATTRIBUTE) !== null ? i : -1,
        )
        .filter((i: number) => i >= 0);
    const done = async () => {
      await unmount();
      g.MutationObserver = before;
    };
    return { store, mount, unmount, read, marked, observers, React, done };
  }

  it("goes on where the reading is when its row is mounted again", async () => {
    const r = await rig();
    await r.mount();
    await r.read("Tests pass.", 1);
    expect(r.marked()).toEqual([0]);
    await r.read("Then I pushed.", 2);
    expect(r.marked()).toEqual([1]);
    // Scrolled away and back (virtualized) while the sentence said twice is read: its
    // second place, not its first.
    await r.unmount();
    await r.read("Tests pass.", 3);
    await r.mount();
    expect(r.marked()).toEqual([2]);
    await r.done();
  });

  it("marks only a sentence found in one place when the reading began before its row was on screen", async () => {
    const r = await rig();
    await r.read("Tests pass.", 1);
    await r.read("Then I pushed.", 2);
    await r.read("Tests pass.", 3);
    await r.mount();
    // Which "Tests pass." is read isn't known here: neither is marked.
    expect(r.marked()).toEqual([]);
    await r.read("All done now.", 4);
    expect(r.marked()).toEqual([3]);
    await r.done();
  });

  it("with words only, keeps the sentence where it is as the text changes under it", async () => {
    const r = await rig();
    await r.mount();
    await r.read("Tests pass.");
    expect(r.marked()).toEqual([0]);
    // Streamed or expanded: found again where it was, not after itself.
    const watching = r.observers.filter((o) => o.observing);
    expect(watching).toHaveLength(1);
    await r.React.act(async () => watching[0].changed());
    expect(r.marked()).toEqual([0]);
    await r.read("Then I pushed.");
    await r.read("Tests pass.");
    expect(r.marked()).toEqual([2]);
    await r.done();
  });

  it("watches its text only while it is read", async () => {
    const r = await rig();
    await r.mount();
    expect(r.observers.filter((o) => o.observing)).toHaveLength(0);
    await r.read("Tests pass.", 1);
    expect(r.observers.filter((o) => o.observing)).toHaveLength(1);
    await r.read("Something else.", 1, "e2");
    expect(r.observers.filter((o) => o.observing)).toHaveLength(0);
    expect(r.marked()).toEqual([]);
    await r.done();
  });
});

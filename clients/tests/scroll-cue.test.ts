import { afterEach, describe, expect, it, vi } from "vitest";
import {
  moreBelow,
  revealBy,
  revealFirstAnswers,
  scrollCue,
} from "../shared/scrollCue";

/** A scrolling area's metrics and the parts of an element `scrollCue` uses. */
function area(scrollTop: number, clientHeight: number, scrollHeight: number) {
  const listeners = new Set<() => void>();
  return {
    scrollTop,
    clientHeight,
    scrollHeight,
    dataset: {} as Record<string, string>,
    children: [],
    addEventListener: (_: string, listener: () => void) =>
      listeners.add(listener),
    removeEventListener: (_: string, listener: () => void) =>
      listeners.delete(listener),
    listeners,
  };
}

describe("the cue that a request goes on below its area's fold", () => {
  it("shows while the area holds more below its bottom edge", () => {
    // A 236 px area (35% of a 674 px window) holding a 330 px setup card.
    expect(
      moreBelow({ scrollTop: 0, clientHeight: 236, scrollHeight: 330 }),
    ).toBe(true);
    expect(
      moreBelow({ scrollTop: 50, clientHeight: 236, scrollHeight: 330 }),
    ).toBe(true);
  });

  it("goes once the area is scrolled to its end, or holds all it has", () => {
    expect(
      moreBelow({ scrollTop: 94, clientHeight: 236, scrollHeight: 330 }),
    ).toBe(false);
    expect(
      moreBelow({ scrollTop: 0, clientHeight: 330, scrollHeight: 330 }),
    ).toBe(false);
    // A fractional scroll position that rounds to the end.
    expect(
      moreBelow({ scrollTop: 93.5, clientHeight: 236, scrollHeight: 330 }),
    ).toBe(false);
  });

  it("marks the area at once and stops listening when it goes", () => {
    const tall = area(0, 236, 330);
    const stop = scrollCue(tall as unknown as HTMLElement);
    expect(tall.dataset.more).toBe("below");
    expect(tall.listeners.size).toBe(1);
    stop?.();
    expect(tall.listeners.size).toBe(0);
    const short = area(0, 236, 120);
    scrollCue(short as unknown as HTMLElement)?.();
    expect(short.dataset.more).toBeUndefined();
    expect(scrollCue(null)).toBeUndefined();
  });
});

/** Needs you's scrolling area as it opens: its box on screen, the first request's answers
 * (none yet with `answers` null) at `answersTop` in its content, 34 px tall. */
function needsYou(height: number, answersTop: number | null) {
  const listeners = new Map<string, () => void>();
  const node = {
    scrollTop: 0,
    answersTop,
    getBoundingClientRect: () => ({ top: 100, bottom: 100 + height }),
    querySelector: (selector: string) =>
      selector === ".attention-options" && node.answersTop !== null
        ? {
            getBoundingClientRect: () => {
              const top = 100 + node.answersTop! - node.scrollTop;
              return { top, bottom: top + 34 };
            },
          }
        : null,
    addEventListener: (event: string, listener: () => void) =>
      listeners.set(event, listener),
    removeEventListener: (event: string) => listeners.delete(event),
    listeners,
  };
  return node;
}

describe("Needs you opening on the first request's answers", () => {
  afterEach(() => vi.unstubAllGlobals());
  const frames: (() => void)[] = [];
  const nextFrame = () => frames.splice(0).forEach((run) => run());
  const stubFrames = () => {
    vi.stubGlobal("requestAnimationFrame", (run: () => void) =>
      frames.push(run),
    );
    vi.stubGlobal("cancelAnimationFrame", () => frames.splice(0));
  };

  it("scrolls just far enough for the answers to show, never past their card's top", () => {
    // A 283 px area in a 700 px window; the answers 370 px down its content.
    expect(revealBy({ top: 177, bottom: 460 }, { top: 547, bottom: 581 })).toBe(
      121,
    );
    // Already in full on screen, or a pixel's rounding short of it: no scroll.
    expect(revealBy({ top: 177, bottom: 700 }, { top: 547, bottom: 581 })).toBe(
      0,
    );
    expect(revealBy({ top: 0, bottom: 580.5 }, { top: 547, bottom: 581 })).toBe(
      0,
    );
    // An area shorter than the answers: their top at its top, not their bottom at its bottom.
    expect(revealBy({ top: 0, bottom: 20 }, { top: 100, bottom: 134 })).toBe(
      100,
    );
  });

  it("brings below-the-fold answers into view as it opens, once", () => {
    stubFrames();
    const area = needsYou(283, 370);
    const stop = revealFirstAnswers(area as unknown as HTMLElement);
    nextFrame();
    expect(area.scrollTop).toBe(121);
    // Done: it no longer follows the person's own scrolling.
    expect(area.listeners.size).toBe(0);
    area.scrollTop = 0;
    nextFrame();
    expect(area.scrollTop).toBe(0);
    stop?.();
    expect(revealFirstAnswers(null)).toBeUndefined();
  });

  it("leaves a tall window's area where it is", () => {
    stubFrames();
    const area = needsYou(600, 370);
    revealFirstAnswers(area as unknown as HTMLElement);
    nextFrame();
    expect(area.scrollTop).toBe(0);
  });

  it("waits for a request still to come, and not once the person has scrolled", () => {
    stubFrames();
    // The area's contents changing: what a request drawn into it reports.
    const reports: (() => void)[] = [];
    vi.stubGlobal(
      "MutationObserver",
      class {
        constructor(report: () => void) {
          reports.push(report);
        }
        observe() {}
        disconnect() {}
      },
    );
    const drawn = () => reports.forEach((report) => report());
    const waiting = needsYou(283, null);
    revealFirstAnswers(waiting as unknown as HTMLElement);
    nextFrame();
    expect(waiting.scrollTop).toBe(0);
    waiting.answersTop = 370;
    drawn();
    nextFrame();
    expect(waiting.scrollTop).toBe(121);
    reports.length = 0;
    const moved = needsYou(283, null);
    revealFirstAnswers(moved as unknown as HTMLElement);
    nextFrame();
    moved.listeners.get("wheel")?.();
    expect(moved.listeners.size).toBe(0);
    moved.answersTop = 370;
    drawn();
    nextFrame();
    expect(moved.scrollTop).toBe(0);
  });
});

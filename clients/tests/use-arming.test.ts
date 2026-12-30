// The guard on an attention card's answers (shared/useArming.ts) as its buttons scroll into
// view: all of them together, or each by itself once they can't all show at once.
import { afterEach, describe, expect, it } from "vitest";
import { ARM_MS, armed } from "../shared/arming";
import { installFakeDOM, type FakeElement } from "./fake-dom";

type Entry = {
  isIntersecting: boolean;
  intersectionRatio: number;
  target: unknown;
};

let unmount: (() => Promise<unknown>) | undefined;
afterEach(async () => {
  await unmount?.();
  unmount = undefined;
});

/** Six answers 44 px tall in a box `room` px tall. */
async function mount(room: number) {
  const document = installFakeDOM();
  (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
  let report!: (entries: Entry[]) => void;
  class Observer {
    constructor(callback: (entries: Entry[]) => void) {
      report = callback;
    }
    observe() {}
    disconnect() {}
  }
  (window as any).IntersectionObserver = Observer;
  (globalThis as any).IntersectionObserver = Observer;
  (window as any).innerHeight = room;
  const { act, createElement, useRef } = await import("react");
  const { createRoot } = await import("react-dom/client");
  const { useArming } = await import("../shared/useArming");
  let arming!: ReturnType<typeof useArming>;
  function Card() {
    const target = useRef<HTMLDivElement>(null);
    arming = useArming(target, "a1:1");
    return createElement(
      "div",
      { ref: target },
      [0, 1, 2, 3, 4, 5].map((i) =>
        createElement(
          "button",
          {
            key: i,
            ref: (node: any) => {
              if (node)
                node.getBoundingClientRect = () => ({
                  top: i * 50,
                  height: 44,
                });
            },
          },
          `answer ${i}`,
        ),
      ),
    );
  }
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container as unknown as Element);
  await act(async () => root.render(createElement(Card)));
  unmount = () => act(async () => root.unmount());
  const buttons = container.querySelectorAll("button") as FakeElement[];
  return {
    /** The buttons `on` show, and no other. */
    show: (on: number[]) =>
      act(async () =>
        report(
          buttons.map((target, i) => ({
            target,
            isIntersecting: on.includes(i),
            intersectionRatio: on.includes(i) ? 1 : 0,
          })),
        ),
      ),
    pass: () => act(() => new Promise<void>((r) => setTimeout(r, ARM_MS + 60))),
    answers: () =>
      buttons.flatMap((button, i) =>
        armed(arming.state(button as unknown as Element), performance.now())
          ? [i]
          : [],
      ),
    any: () => arming.armed,
  };
}

describe("an attention card's answers as they scroll", () => {
  it("arm together while they fit: none while one is out of view", async () => {
    const card = await mount(400);
    await card.show([0, 1, 2, 3, 4]);
    await card.pass();
    expect([card.any(), card.answers()]).toEqual([false, []]);
    await card.show([0, 1, 2, 3, 4, 5]);
    expect(card.any()).toBe(false);
    await card.pass();
    expect([card.any(), card.answers()]).toEqual([true, [0, 1, 2, 3, 4, 5]]);
  });

  it("arm each by itself where they can never all show at once", async () => {
    const card = await mount(180);
    await card.show([0, 1, 2]);
    expect([card.any(), card.answers()]).toEqual([false, []]);
    await card.pass();
    expect([card.any(), card.answers()]).toEqual([true, [0, 1, 2]]);
    // Scrolled: the ones that stay keep counting, the ones that come wait their time.
    await card.show([2, 3, 4]);
    expect(card.answers()).toEqual([2]);
    await card.pass();
    expect(card.answers()).toEqual([2, 3, 4]);
    await card.show([]);
    expect([card.any(), card.answers()]).toEqual([false, []]);
  });
});

import { afterEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../shared/types";
import { FakeEvent, installFakeDOM, type FakeElement } from "./fake-dom";

/* A worker's box in the orchestrator's conversation (ThreadMessage.tsx's ThreadBox) is a
 * participant: ⤢ or a click on it opens the worker's drawer, saying what opened it (so focus
 * goes back there), and its latest box ends with what the worker does now. */

const tester: Thread = {
  id: "w2",
  name: "tester",
  runtime: "fake",
  box_name: "local",
  mode: "default",
  status: "running",
  accent: "#3366ff",
  is_orchestrator: false,
};

describe("a worker's box", () => {
  let unmount: (() => Promise<void>) | undefined;
  afterEach(async () => {
    await unmount?.();
    unmount = undefined;
  });

  async function mount(live: boolean, withBoxes = true) {
    const document = installFakeDOM();
    (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
    const { act, createElement } = await import("react");
    const { createRoot } = await import("react-dom/client");
    const { ThreadBox } = await import("../shared/ThreadMessage");
    const { WorkerBoxContext } = await import("../shared/WorkerBox");
    const open = vi.fn();
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container as unknown as Element);
    const box = createElement(ThreadBox, {
      thread: tester,
      live,
      children: [
        createElement("p", { key: "p" }, "All 12 tests pass."),
        createElement("a", { key: "a", href: "#x" }, "a link"),
      ],
    });
    await act(async () =>
      root.render(
        withBoxes
          ? createElement(
              WorkerBoxContext.Provider,
              {
                value: {
                  open,
                  attentionFor: () => [],
                  thread: (id: string) =>
                    id === tester.id ? tester : undefined,
                },
              },
              box,
            )
          : box,
      ),
    );
    unmount = () => act(async () => root.unmount());
    const find = (selector: string) =>
      container.querySelector(selector) as FakeElement | null;
    const click = (node: FakeElement) =>
      act(async () => {
        node.dispatchEvent(
          new FakeEvent("click", {
            bubbles: true,
            cancelable: true,
            button: 0,
          }),
        );
      });
    return { find, click, open };
  }

  it("opens the worker's drawer with ⤢, which gets focus back", async () => {
    const box = await mount(false);
    const section = box.find('.thread-message[aria-label="tester"]')!;
    expect(section.getAttribute("data-opens")).toBe("drawer");
    const expand = box.find(".worker-open")!;
    expect(expand.getAttribute("aria-label")).toBe(
      "Open tester beside the conversation",
    );
    expect(expand.getAttribute("aria-controls")).toBe("twr-inspector");
    expect(expand.getAttribute("data-thread")).toBe("w2");
    await box.click(expand);
    expect(box.open).toHaveBeenCalledTimes(1);
    expect(box.open.mock.calls[0][0]).toBe("w2");
    expect(box.open.mock.calls[0][1]).toBe(expand);
  });

  it("opens it with a click on the box, but not on a link or a control in it", async () => {
    const box = await mount(false);
    await box.click(box.find("a")!);
    expect(box.open).not.toHaveBeenCalled();
    await box.click(box.find("p")!);
    expect(box.open).toHaveBeenCalledTimes(1);
    expect(box.open.mock.calls[0][0]).toBe("w2");
  });

  it("ends the worker's latest box with its state and how long", async () => {
    const latest = await mount(true);
    const status = latest.find(".worker-box-status")!;
    expect(status.textContent).toMatch(/^working·(now|\d+s)$/);
    expect(status.querySelector("time")).not.toBeNull();
    await unmount?.();
    const older = await mount(false);
    expect(older.find(".worker-box-status")).toBeNull();
  });

  it("ends a reply's last <thread> section of a worker with its status, when that is its latest box", async () => {
    const document = installFakeDOM();
    (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
    const { act, createElement } = await import("react");
    const { createRoot } = await import("react-dom/client");
    const { ThreadMessage, sectionThreadIds } =
      await import("../shared/ThreadMessage");
    const { WorkerBoxContext, LatestBoxes } =
      await import("../shared/WorkerBox");
    const worker = { ...tester, created_at: "2026-11-17T11:00:00Z" };
    const threads = [worker];
    const turnStartedAt = "2026-11-17T12:00:00Z";
    const text = [
      '<thread name="tester">',
      "Running the suite.",
      "</thread>",
      "",
      "Meanwhile, the docs.",
      "",
      '<thread name="tester">',
      "All 12 tests pass.",
      "</thread>",
      "",
      "```",
      '<thread name="tester">',
      "```",
    ].join("\n");
    // The sections the reply has of each thread, as its boxes match them (not in code).
    expect(sectionThreadIds(text, threads, turnStartedAt)).toEqual([
      "w2",
      "w2",
    ]);
    expect(sectionThreadIds(text, threads, "2026-11-17T10:00:00Z")).toEqual([]);
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container as unknown as Element);
    const draw = (latest: string[]) =>
      act(async () =>
        root.render(
          createElement(
            WorkerBoxContext.Provider,
            {
              value: {
                open: () => {},
                attentionFor: () => [],
                thread: (id: string) => (id === worker.id ? worker : undefined),
              },
            },
            createElement(
              LatestBoxes.Provider,
              { value: latest },
              createElement(ThreadMessage, {
                text,
                streaming: false,
                threads,
                turnStartedAt,
              }),
            ),
          ),
        ),
      );
    await draw(["w2"]);
    const sections = container.querySelectorAll("section.thread-message");
    expect(sections).toHaveLength(2);
    expect(sections[0].querySelector(".worker-box-status")).toBeNull();
    expect(
      sections[1].querySelector(".worker-box-status")!.textContent,
    ).toMatch(/^working·/);
    // A later box of tester elsewhere in the conversation: none here.
    await draw([]);
    expect(container.querySelectorAll(".worker-box-status")).toHaveLength(0);
    await act(async () => root.unmount());
  });

  it("is only a box outside a conversation with workers", async () => {
    const box = await mount(true, false);
    expect(box.find(".thread-message")!.getAttribute("data-opens")).toBeNull();
    expect(box.find(".worker-open")).toBeNull();
    expect(box.find(".worker-box-status")).toBeNull();
  });
});

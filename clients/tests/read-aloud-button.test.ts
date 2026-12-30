import { afterEach, expect, it } from "vitest";
import { FakeEvent, installFakeDOM, type FakeElement } from "./fake-dom";

/* A reply's read-aloud button (shared/Conversation.tsx): Play, and Stop only on the message
 * this device reads now (the reading store's), back to Play once that ends or moves on. */

let unmount: (() => Promise<void>) | undefined;
afterEach(async () => {
  await unmount?.();
  unmount = undefined;
});

async function mount(withStop = true) {
  const document = installFakeDOM();
  (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
  const { act, createElement, Fragment } = await import("react");
  const { createRoot } = await import("react-dom/client");
  const { ReadAloudButton } = await import("../shared/Conversation");
  const { ReadingContext, ReadingStore } =
    await import("../shared/readingHighlight");
  const store = new ReadingStore();
  const played: string[] = [];
  let stops = 0;
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container as unknown as Element);
  await act(async () =>
    root.render(
      createElement(
        ReadingContext.Provider,
        { value: store },
        createElement(
          Fragment,
          null,
          ...["first", "second"].map((id) =>
            createElement(
              "div",
              { key: id, "data-message": id },
              createElement(ReadAloudButton, {
                id,
                play: () => played.push(id),
                stop: withStop ? () => stops++ : undefined,
              }),
            ),
          ),
        ),
      ),
    ),
  );
  unmount = () => act(async () => root.unmount());
  const button = (id: string) =>
    container.querySelector(`[data-message="${id}"] button`) as FakeElement;
  const label = (id: string) => button(id).getAttribute("aria-label");
  return {
    store,
    played,
    stops: () => stops,
    label,
    reading: (id?: string) =>
      act(async () => store.set(id ? { id, text: "A sentence." } : undefined)),
    click: (id: string) =>
      act(async () => {
        button(id).dispatchEvent(new FakeEvent("click", { bubbles: true }));
      }),
  };
}

it("turns into Stop only on the message being read, and back to Play after", async () => {
  const view = await mount();
  expect(view.label("first")).toBe("Read message aloud");
  await view.click("first");
  expect(view.played).toEqual(["first"]);
  // The speaker starts on it: Stop there, Play on the other.
  await view.reading("first");
  expect(view.label("first")).toBe("Stop reading message aloud");
  expect(view.label("second")).toBe("Read message aloud");
  await view.click("first");
  expect(view.stops()).toBe(1);
  expect(view.played).toEqual(["first"]);
  // Another message read: the Stop moves with it.
  await view.reading("second");
  expect(view.label("first")).toBe("Read message aloud");
  expect(view.label("second")).toBe("Stop reading message aloud");
  // Over (ended or stopped): Play again everywhere.
  await view.reading(undefined);
  expect(view.label("first")).toBe("Read message aloud");
  expect(view.label("second")).toBe("Read message aloud");
});

it("stays Play where nothing can stop the speaker", async () => {
  const view = await mount(false);
  await view.reading("first");
  expect(view.label("first")).toBe("Read message aloud");
});

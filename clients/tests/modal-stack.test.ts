import { describe, expect, it } from "vitest";
import { installFakeDOM, type FakeElement } from "./fake-dom";

/** An element, with the `inert` the modal stack sets on it. */
type Inertable = FakeElement & { inert?: boolean };

/* Modals stack (shared/a11y.ts): the last one opened is on top and the only one reachable,
 * whichever part of the page it was rendered in; closing it (in any order) gives the one
 * left on top its own background. Then the phone's back button (mobile/src/back.ts) and the
 * hands-free sheet's wake lock (shared/HandsFreeSheet.tsx). */

describe("stacked modals", () => {
  it("keeps a dialog opened from the hands-free sheet reachable, then the sheet again", async () => {
    const document = installFakeDOM();
    const { openModalLayer, topModal, modalOpen } =
      await import("../shared/a11y");
    // body > #root > .app (the page) and, from a card in the sheet, a dialog's scrim
    // rendered in the app; body > the sheet (portaled), and the announcer's live region.
    const el = (parent: FakeElement, className: string) => {
      const node = document.createElement("div") as Inertable;
      node.className = className;
      parent.appendChild(node);
      return node;
    };
    const root = el(document.body, "root");
    const page = el(root, "app");
    const sheet = el(document.body, "hands-free-sheet");
    const live = el(document.body, "announcer");
    live.setAttribute("aria-live", "polite");
    const closeSheet = openModalLayer(sheet as any, sheet as any);
    expect(root.inert).toBe(true);
    expect(live.inert).toBeFalsy();
    expect(topModal(sheet as any)).toBe(true);
    // A dialog opened from the sheet, rendered inside the inert app.
    const scrim = el(page, "scrim");
    const dialog = el(scrim, "dialog");
    const closeDialog = openModalLayer(dialog as any, scrim as any);
    expect(topModal(dialog as any)).toBe(true);
    expect(root.inert).toBe(false);
    expect(page.inert).toBeFalsy();
    expect(scrim.inert).toBeFalsy();
    // The sheet, under it, answers nothing.
    expect(sheet.inert).toBe(true);
    closeDialog();
    scrim.remove();
    expect(sheet.inert).toBe(false);
    expect(root.inert).toBe(true);
    expect(topModal(sheet as any)).toBe(true);
    closeSheet();
    expect(root.inert).toBe(false);
    expect(modalOpen()).toBe(false);
  });

  it("gives the one left on top its background when they close out of order", async () => {
    const document = installFakeDOM();
    const { openModalLayer, modalOpen } = await import("../shared/a11y");
    const root = document.createElement("div") as Inertable;
    document.body.appendChild(root);
    const page = document.createElement("main") as Inertable;
    root.appendChild(page);
    const peek = document.createElement("aside") as Inertable;
    root.appendChild(peek);
    const sheet = document.createElement("div") as Inertable;
    document.body.appendChild(sheet);
    const closePeek = openModalLayer(peek as any, peek as any);
    expect(page.inert).toBe(true);
    const closeSheet = openModalLayer(sheet as any, sheet as any);
    expect(root.inert).toBe(true);
    // The peek goes first (a notification closed it): the sheet keeps the page inert.
    closePeek();
    expect(root.inert).toBe(true);
    expect(sheet.inert).toBeFalsy();
    closeSheet();
    expect(root.inert).toBe(false);
    expect(page.inert).toBe(false);
    expect(modalOpen()).toBe(false);
  });

  it("puts a layer that comes back at its old place, under what was opened over it", async () => {
    const document = installFakeDOM();
    const { openModalLayer, topModal } = await import("../shared/a11y");
    const root = document.createElement("div") as Inertable;
    document.body.appendChild(root);
    const page = document.createElement("main") as Inertable;
    root.appendChild(page);
    // The worker drawer, a sheet on an upright phone, and the report opened from it.
    const drawer = document.createElement("aside") as Inertable;
    root.appendChild(drawer);
    const scrim = document.createElement("div") as Inertable;
    root.appendChild(scrim);
    const report = document.createElement("div") as Inertable;
    scrim.appendChild(report);
    const closeDrawer = openModalLayer(drawer as any, drawer as any);
    const closeReport = openModalLayer(report as any, scrim as any);
    expect(topModal(report as any)).toBe(true);
    expect(drawer.inert).toBe(true);
    // Sideways the drawer is a panel (no modal); upright again, a sheet in its old place.
    closeDrawer();
    expect(topModal(report as any)).toBe(true);
    const closeAgain = openModalLayer(
      drawer as any,
      drawer as any,
      closeDrawer.order,
    );
    expect(topModal(report as any)).toBe(true);
    expect(scrim.inert).toBeFalsy();
    expect(drawer.inert).toBe(true);
    // The report closed, the drawer is on top and its background inert.
    closeReport();
    expect(topModal(drawer as any)).toBe(true);
    expect(drawer.inert).toBe(false);
    expect(page.inert).toBe(true);
    // A layer opened without a place still goes on top.
    const dialog = document.createElement("div") as Inertable;
    document.body.appendChild(dialog);
    const closeDialog = openModalLayer(dialog as any, dialog as any);
    expect(topModal(dialog as any)).toBe(true);
    closeDialog();
    closeAgain();
    expect(root.inert).toBe(false);
  });
});

describe("the phone's back button", () => {
  it("closes what Esc closes, and only then goes back or leaves the app", async () => {
    const document = installFakeDOM();
    const { handleBack } = await import("../mobile/src/back");
    const calls: string[] = [];
    const actions = {
      back: () => calls.push("back"),
      minimize: () => calls.push("minimize"),
    };
    // Something takes the Esc (a sheet, the peek, Needs you): back stops there.
    const take = (event: Event) => {
      if ((event as KeyboardEvent).key === "Escape") event.preventDefault();
    };
    document.addEventListener("keydown", take as any);
    expect(handleBack(document as any, false, actions)).toBe("closed");
    expect(calls).toEqual([]);
    document.removeEventListener("keydown", take as any);
    // Nothing did: history first, then the app minimized.
    expect(handleBack(document as any, true, actions)).toBe("back");
    expect(handleBack(document as any, false, actions)).toBe("minimized");
    expect(calls).toEqual(["back", "minimize"]);
  });
});

describe("the hands-free sheet's wake lock", () => {
  function fakeWakeLock() {
    const pending: ((sentinel: any) => void)[] = [];
    const sentinels: { released: boolean; release(): Promise<void> }[] = [];
    return {
      sentinels,
      pending,
      request: () =>
        new Promise<any>((resolve) => {
          pending.push((sentinel) => resolve(sentinel));
        }),
      grant() {
        const sentinel = {
          released: false,
          release: async () => {
            sentinel.released = true;
          },
        };
        sentinels.push(sentinel);
        pending.shift()!(sentinel);
      },
    };
  }
  function fakeDocument() {
    const listeners = new Set<() => void>();
    return {
      visibilityState: "visible" as DocumentVisibilityState,
      addEventListener: (_: string, listener: () => void) =>
        listeners.add(listener),
      removeEventListener: (_: string, listener: () => void) =>
        listeners.delete(listener),
      show(state: DocumentVisibilityState) {
        this.visibilityState = state;
        for (const listener of [...listeners]) listener();
      },
    };
  }
  const tick = () => new Promise((r) => setTimeout(r, 0));

  it("asks once at a time and leaves no lock behind", async () => {
    installFakeDOM();
    const { keepScreenOn } = await import("../shared/HandsFreeSheet");
    const lock = fakeWakeLock();
    const doc = fakeDocument();
    const stop = keepScreenOn(lock, doc as any);
    expect(lock.pending).toHaveLength(1);
    // Hidden and shown again before the first answer: still one request.
    doc.show("hidden");
    doc.show("visible");
    expect(lock.pending).toHaveLength(1);
    lock.grant();
    await tick();
    expect(lock.sentinels[0].released).toBe(false);
    // Hidden: the system lets go of it; shown again, a new one is asked for.
    doc.show("hidden");
    await tick();
    expect(lock.sentinels[0].released).toBe(true);
    doc.show("visible");
    expect(lock.pending).toHaveLength(1);
    lock.grant();
    await tick();
    // Stopped: the lock it held goes.
    stop();
    await tick();
    expect(lock.sentinels[1].released).toBe(true);
  });

  it("lets go of a lock that arrives once it is no longer wanted", async () => {
    installFakeDOM();
    const { keepScreenOn } = await import("../shared/HandsFreeSheet");
    const lock = fakeWakeLock();
    const doc = fakeDocument();
    const stop = keepScreenOn(lock, doc as any);
    // The sheet closed while the request was out.
    stop();
    lock.grant();
    await tick();
    expect(lock.sentinels[0].released).toBe(true);
    // One that comes back after the app left the screen goes too.
    const hidden = fakeDocument();
    const stopHidden = keepScreenOn(lock, hidden as any);
    hidden.visibilityState = "hidden";
    lock.grant();
    await tick();
    expect(lock.sentinels[1].released).toBe(true);
    stopHidden();
  });
});

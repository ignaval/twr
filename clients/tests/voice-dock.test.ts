import { afterEach, describe, expect, it, vi } from "vitest";
import type { DesktopAPI, DesktopEvent, Json } from "../shared/types";
import type { NativeVoiceEvent } from "../shared/voice";
import {
  dockModel,
  handsFreeHint,
  headphonesFrom,
  spaceQuiets,
  takesSpace,
  type DockConfirm,
  type DockInput,
} from "../shared/voiceDockState";
import { FakeEvent, installFakeDOM, press, type FakeElement } from "./fake-dom";

/* The voice dock (shared/VoiceDock.tsx): its five states, each with its words and its
 * shape (`data-state`, which the stylesheet draws); Speaking makes the dock one Quiet button,
 * and Space quiets only outside fields and controls; Confirming waits with its countdown. */

const base: DockInput = {
  phase: "off",
  mode: "push",
  partial: "",
  speaking: false,
  hint: "⌘⇧L hands-free",
};

describe("the dock's state and words", () => {
  it("names each of the five states", () => {
    expect(dockModel(base)).toEqual({
      state: "idle",
      title: "Hold to talk",
      detail: "⌘⇧L hands-free",
    });
    expect(
      dockModel({ ...base, phase: "hearing", partial: "check the" }),
    ).toEqual({ state: "listening", title: "Listening", detail: "check the" });
    expect(
      dockModel({ ...base, mode: "hands-free", phase: "listening" }),
    ).toMatchObject({ state: "listening", title: "Listening" });
    expect(dockModel({ ...base, phase: "transcribing" })).toMatchObject({
      state: "thinking",
      title: "Transcribing",
    });
    expect(
      dockModel({
        ...base,
        mode: "hands-free",
        phase: "listening",
        awaiting: "How is api?",
      }),
    ).toEqual({
      state: "thinking",
      title: "Thinking",
      detail: "Sent “How is api?”",
    });
    expect(
      dockModel({ ...base, speaking: true, reading: "“api is done.”" }),
    ).toEqual({
      state: "speaking",
      title: "Speaking",
      detail: "“api is done.”",
    });
    expect(
      dockModel({ ...base, speaking: true, confirming: { what: "Allow web" } }),
    ).toEqual({
      state: "confirming",
      title: "Waiting for confirmation",
      detail: "Allow web",
    });
  });

  it("puts the user's own voice before the device's, and a reply before Thinking", () => {
    // Talking over a reply (barge-in): listening, not speaking.
    expect(
      dockModel({
        ...base,
        mode: "hands-free",
        phase: "hearing",
        speaking: true,
      }).state,
    ).toBe("listening");
    // The reply started: Speaking ends Thinking.
    expect(
      dockModel({
        ...base,
        mode: "hands-free",
        phase: "listening",
        awaiting: "hi",
        speaking: true,
      }).state,
    ).toBe("speaking");
    // Deaf for the echo tail, listening again soon.
    expect(
      dockModel({ ...base, mode: "hands-free", phase: "listening", deaf: true })
        .title,
    ).toBe("Listening again in a moment");
  });

  it("names the hands-free shortcut by platform, and none on a phone", () => {
    expect(handsFreeHint("darwin", false)).toBe("⌘⇧L hands-free");
    expect(handsFreeHint("linux", false)).toBe("Ctrl+Shift+L hands-free");
    expect(handsFreeHint("ios", true)).not.toMatch(/⌘|Ctrl/);
  });

  it("takes Space for Quiet only outside text fields and controls", () => {
    const el = (tagName: string, attrs: Record<string, string> = {}) => ({
      tagName,
      getAttribute: (name: string) => attrs[name] ?? null,
    });
    const space = { code: "Space", key: " " };
    expect(spaceQuiets(space, el("BODY"))).toBe(true);
    expect(spaceQuiets(space, el("DIV"))).toBe(true);
    expect(spaceQuiets(space, null)).toBe(true);
    for (const tag of ["TEXTAREA", "INPUT", "SELECT", "BUTTON", "SUMMARY"])
      expect(spaceQuiets(space, el(tag)), tag).toBe(false);
    expect(spaceQuiets(space, el("DIV", { role: "textbox" }))).toBe(false);
    expect(spaceQuiets(space, el("DIV", { role: "switch" }))).toBe(false);
    expect(takesSpace({ tagName: "DIV", isContentEditable: true })).toBe(true);
    // Only Space alone.
    expect(spaceQuiets({ ...space, shiftKey: true }, el("BODY"))).toBe(false);
    expect(spaceQuiets({ ...space, metaKey: true }, el("BODY"))).toBe(false);
    expect(spaceQuiets({ ...space, repeat: true }, el("BODY"))).toBe(false);
    expect(spaceQuiets({ code: "Enter", key: "Enter" }, el("BODY"))).toBe(
      false,
    );
  });

  it("tells headphones from the default output's name, when the browser names it", () => {
    const out = (deviceId: string, label: string) => ({
      kind: "audiooutput",
      deviceId,
      label,
    });
    expect(
      headphonesFrom([
        out("default", "Default - AirPods Pro"),
        out("x", "MacBook Pro Speakers"),
      ]),
    ).toBe(true);
    expect(
      headphonesFrom([
        out("default", "Default - MacBook Pro Speakers"),
        out("x", "AirPods Pro"),
      ]),
    ).toBe(false);
    expect(headphonesFrom([out("default", "")])).toBeUndefined();
    expect(headphonesFrom([])).toBeUndefined();
  });
});

describe("the dock on screen", () => {
  let unmount: (() => Promise<void>) | undefined;
  afterEach(async () => {
    await unmount?.();
    unmount = undefined;
  });

  async function mount(confirming?: DockConfirm) {
    const document = installFakeDOM();
    (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
    const { act, createElement } = await import("react");
    const { createRoot } = await import("react-dom/client");
    const { VoiceDock } = await import("../shared/VoiceDock");
    const voiceListeners = new Set<(event: NativeVoiceEvent) => void>();
    const speakerOps: string[] = [];
    const host = {
      nativeVoice: {
        status: async () => ({ available: true, local: true }),
        start: async () => {},
        stop: async () => {},
        cancel: async () => {},
        onEvent: (callback: (event: NativeVoiceEvent) => void) => {
          voiceListeners.add(callback);
          return () => voiceListeners.delete(callback);
        },
        speaker: async (op: string) => {
          speakerOps.push(op);
          return { running: true, playing: false, paused: false, queued: 0 };
        },
      },
      onEvent: (_: (event: DesktopEvent) => void) => () => {},
      configSet: async () => {},
    } as unknown as DesktopAPI;
    const drafted: string[] = [];
    const container = document.createElement("div");
    document.body.appendChild(container);
    const field = document.createElement("textarea");
    document.body.appendChild(field);
    const root = createRoot(container as unknown as Element);
    const settle = () =>
      act(async () => {
        for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
      });
    const render = (confirm?: DockConfirm) =>
      act(async () =>
        root.render(
          createElement(VoiceDock, {
            host,
            context: "default:orchestrator",
            workspace: "default",
            rpc: async () => ({}) as Json,
            connected: true,
            allowed: true,
            conversationAllowed: true,
            submit: async () => ({ action: "sent" }),
            draft: (text: string) => drafted.push(text),
            hint: [],
            spoken: () => [],
            edit: () => {},
            onError: (error: unknown) => {
              throw error;
            },
            confirming: confirm,
          }),
        ),
      );
    await render(confirming);
    await settle();
    unmount = () => act(async () => root.unmount());
    const find = (selector: string) =>
      container.querySelector(selector) as FakeElement | null;
    const voice = async (event: NativeVoiceEvent) => {
      await act(async () => voiceListeners.forEach((l) => l(event)));
      await settle();
    };
    const click = async (node: FakeElement) => {
      await act(async () => {
        node.dispatchEvent(
          new FakeEvent("click", {
            bubbles: true,
            cancelable: true,
            detail: 0,
          }),
        );
      });
      await settle();
    };
    const space = async (target: FakeElement) => {
      target.focus();
      await act(async () => void press(target, " ", { code: "Space" }));
      await settle();
    };
    return {
      document,
      find,
      voice,
      click,
      space,
      render,
      settle,
      field: field as FakeElement,
      speakerOps,
      drafted,
      state: () => find(".voice-dock")!.getAttribute("data-state"),
      words: () => find(".voice-dock-text")!.textContent,
    };
  }

  it("goes idle → listening → thinking → idle as you dictate", async () => {
    const dock = await mount();
    expect(dock.state()).toBe("idle");
    expect(dock.words()).toContain("Hold to talk");
    // The orb is push to talk.
    const orb = dock.find("[data-voice-push]")!;
    await dock.click(orb);
    expect(dock.state()).toBe("listening");
    expect(dock.words()).toContain("Listening");
    await dock.click(dock.find("[data-voice-push]")!);
    expect(dock.state()).toBe("thinking");
    expect(dock.words()).toContain("Transcribing");
    await dock.voice({ type: "final", text: "Fix the tests" });
    expect(dock.state()).toBe("idle");
    expect(dock.drafted).toEqual(["Fix the tests"]);
  });

  it("is one wide Quiet button while it speaks, and Space quiets outside fields", async () => {
    const dock = await mount();
    expect(dock.find("button.voice-quiet")).toBeNull();
    await dock.voice({
      type: "speaker",
      speaker: { running: true, playing: true, paused: false, queued: 0 },
    });
    expect(dock.state()).toBe("speaking");
    expect(dock.words()).toContain("Speaking");
    const quiet = dock.find("button.voice-quiet")!;
    expect(quiet.getAttribute("aria-label")).toMatch(/^Quiet/);
    // The orb and the words are inside it: the whole row is the target.
    expect(quiet.querySelector(".voice-orb")).not.toBeNull();
    expect(quiet.querySelector(".voice-dock-text")).not.toBeNull();
    // Stop hands-free stays a separate button beside it.
    expect(quiet.querySelector("[data-voice-hands-free]")).toBeNull();
    expect(dock.find("[data-voice-hands-free]")).not.toBeNull();
    await dock.click(quiet);
    expect(dock.speakerOps).toEqual(["silence"]);
    // Space in a text field types a space.
    await dock.space(dock.field);
    expect(dock.speakerOps).toEqual(["silence"]);
    // Space on a control presses it.
    await dock.space(quiet);
    expect(dock.speakerOps).toEqual(["silence"]);
    // Space anywhere else quiets.
    await dock.space(dock.document.body as unknown as FakeElement);
    expect(dock.speakerOps).toEqual(["silence", "silence"]);
    // Not speaking: Space does nothing.
    await dock.voice({
      type: "speaker",
      speaker: { running: true, playing: false, paused: false, queued: 0 },
    });
    expect(dock.state()).toBe("idle");
    await dock.space(dock.document.body as unknown as FakeElement);
    expect(dock.speakerOps).toEqual(["silence", "silence"]);
  });

  it("waits for a confirmation with its countdown and buttons (Confirming)", async () => {
    const onConfirm = vi.fn();
    const onCancel = vi.fn();
    const dock = await mount({
      what: "Allow web to run git push",
      closesAt: Date.now() + 7_000,
      windowMs: 10_000,
      confirmLabel: "Confirm allow",
      onConfirm,
      onCancel,
    });
    expect(dock.state()).toBe("confirming");
    expect(dock.words()).toContain("Waiting for confirmation");
    expect(dock.words()).toContain("Allow web to run git push");
    expect(dock.find(".voice-dock-countdown")!.textContent).toContain("7s");
    expect(
      dock.find('[role="progressbar"]')!.getAttribute("aria-valuenow"),
    ).toBe("7");
    const buttons = dock
      .find(".voice-dock-confirm")!
      .querySelectorAll("button");
    expect(buttons.map((b) => b.textContent)).toEqual([
      "Confirm allow",
      "Never mind",
    ]);
    await dock.click(buttons[0] as FakeElement);
    expect(onConfirm).toHaveBeenCalledTimes(1);
    await dock.click(buttons[1] as FakeElement);
    expect(onCancel).toHaveBeenCalledTimes(1);
    // Without one, the dock is idle again.
    await dock.render(undefined);
    expect(dock.state()).toBe("idle");
  });
});

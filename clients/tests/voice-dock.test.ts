import { afterEach, describe, expect, it, vi } from "vitest";
import type { DesktopAPI, DesktopEvent, Json } from "../shared/types";
import type { NativeVoiceEvent } from "../shared/voice";
import {
  confirmListening,
  dockAnnouncement,
  dockModel,
  handsFreeHint,
  headphonesFrom,
  spaceQuiets,
  takesSpace,
  voiceShortcut,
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
  it("says it isn't listening while something plays in a spoken approval's window", () => {
    expect(confirmListening("confirm allow")).toBe(
      "Listening for “confirm allow” or “never mind”",
    );
    expect(confirmListening("confirm allow", true)).toBe(
      "Not listening while something plays; then “confirm allow” or “never mind”",
    );
    const model = dockModel(base);
    expect(dockAnnouncement(model, "open")).toBe(
      "Waiting for your confirmation",
    );
    expect(dockAnnouncement(model, "open", false, true)).toBe(
      "Not listening while something plays",
    );
  });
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

/** A spoken approval as App hands it to the dock: its state, and the controller's cancel. */
function approvalProps(confirm: DockConfirm) {
  const approval = {
    proposal: {
      token: "t".repeat(32),
      attn_id: "perm-3",
      revision: 42,
      thread: "web",
      thread_name: "web",
      reason: "permission",
      option: "allow",
      verb: "allow",
      readback:
        "web wants to run git push origin twr/web. Say confirm allow, or never mind.",
      confirm_phrase: "confirm allow",
      expires_at: new Date(Date.now() + 60_000).toISOString(),
      window_ms: 60_000,
    },
    heard: confirm.heard || "allow web to push",
    phase: confirm.closesAt === undefined ? "reading" : "open",
    closesAt: confirm.closesAt,
    windowMs: confirm.windowMs,
  };
  return {
    approval,
    approvals: {
      state: approval,
      cancel: async () => confirm.onCancel(),
      forget: () => {},
      prepare: () => {},
      handBack: () => undefined,
      heard: async () => false,
      suppress: () => {},
      setCapture: () => {},
      speaker: () => {},
      unheld: () => {},
    },
  };
}

describe("the dock on screen", () => {
  let unmount: (() => Promise<void>) | undefined;
  afterEach(async () => {
    await unmount?.();
    unmount = undefined;
  });

  async function mount(
    confirming?: DockConfirm,
    options: {
      /** Replaces or adds to the phone-like host (a desktop's bridge, `voiceArm`). */
      host?: Record<string, unknown>;
      /** The dock's props beyond the defaults. */
      props?: Record<string, unknown>;
      rpc?: (method: string, params: Json) => Json | undefined;
      /** Runs once the fake DOM is in place, before the dock mounts. */
      before?: () => void;
    } = {},
  ) {
    const document = installFakeDOM();
    (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
    options.before?.();
    const { act, createElement } = await import("react");
    const { createRoot } = await import("react-dom/client");
    const { VoiceDock } = await import("../shared/VoiceDock");
    const voiceListeners = new Set<(event: NativeVoiceEvent) => void>();
    const desktopListeners = new Set<(event: DesktopEvent) => void>();
    const speakerOps: string[] = [];
    const holds: boolean[] = [];
    const calls: { method: string; params: Json }[] = [];
    const errors: unknown[] = [];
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
        holdSpeech: (held: boolean) => void holds.push(held),
      },
      onEvent: (callback: (event: DesktopEvent) => void) => {
        desktopListeners.add(callback);
        return () => desktopListeners.delete(callback);
      },
      configSet: async () => {},
      ...options.host,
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
    const rpc = async (method: string, params: Json = {}) => {
      calls.push({ method, params });
      return (options.rpc?.(method, params) ?? {}) as Json;
    };
    let props: Record<string, unknown> = { ...options.props };
    const render = (
      confirm?: DockConfirm,
      more: Record<string, unknown> = {},
    ) => {
      props = { ...props, ...more };
      return act(async () =>
        root.render(
          createElement(VoiceDock, {
            host,
            context: "default:orchestrator",
            workspace: "default",
            rpc,
            connected: true,
            allowed: true,
            conversationAllowed: true,
            submit: async () => ({ action: "sent" }),
            draft: (text: string) => drafted.push(text),
            hint: [],
            spoken: () => [],
            edit: () => {},
            onError: (error: unknown) => {
              errors.push(error);
            },
            ...(confirm ? approvalProps(confirm) : {}),
            ...props,
          } as any),
        ),
      );
    };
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
    const key = async (
      target: FakeElement,
      code: string,
      init: Record<string, unknown> = {},
    ) => {
      await act(
        async () =>
          void press(target, code === "Space" ? " " : code.slice(-1), {
            code,
            ctrlKey: true,
            shiftKey: true,
            ...init,
          }),
      );
      await settle();
    };
    const desktop = async (event: DesktopEvent) => {
      await act(async () => desktopListeners.forEach((l) => l(event)));
      await settle();
    };
    return {
      document,
      find,
      voice,
      desktop,
      click,
      space,
      key,
      render,
      settle,
      act,
      calls,
      errors,
      field: field as FakeElement,
      speakerOps,
      holds,
      drafted,
      state: () => find(".voice-dock")!.getAttribute("data-state"),
      // The state's row shows only while something goes on: idle, none.
      words: () => find(".voice-dock-text")?.textContent ?? "",
    };
  }

  it("goes idle → listening → thinking → idle as you dictate", async () => {
    const dock = await mount();
    expect(dock.state()).toBe("idle");
    // Idle, no row: the orb says what a press does.
    expect(dock.find(".voice-dock-row")).toBeNull();
    // The orb is push to talk.
    const orb = dock.find("[data-voice-push]")!;
    expect(orb.getAttribute("aria-label")).toBe("Dictate a message");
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
    // The state's sign and the words are inside it: the whole row is the target.
    expect(quiet.querySelector(".voice-dock-icon")).not.toBeNull();
    expect(quiet.querySelector(".voice-dock-text")).not.toBeNull();
    // The orb (beside Send in the message box) is Quiet too.
    const orb = dock.find("[data-voice-orb-quiet]")!;
    expect(orb.getAttribute("aria-label")).toBe("Quiet: stop reading aloud");
    // Quiet stops playback: a stop icon, not a mute one.
    expect(
      quiet.querySelector(".voice-dock-key svg.lucide-square"),
    ).not.toBeNull();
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

  it("waits for a confirmation with its countdown and Never mind (Confirming)", async () => {
    const onCancel = vi.fn();
    const dock = await mount({
      what: "Listening for “confirm allow” or “never mind”",
      closesAt: Date.now() + 7_000,
      windowMs: 10_000,
      onCancel,
    });
    expect(dock.state()).toBe("confirming");
    expect(dock.words()).toContain("Waiting for confirmation");
    expect(dock.words()).toContain("confirm allow");
    // The phrase is on screen, never in what is announced: a screen reader's voice saying
    // it could answer the request.
    const live = dock.find('[aria-live="polite"]');
    expect(live!.textContent).toBe("Waiting for your confirmation");
    expect(dock.find(".voice-dock-countdown")!.textContent).toContain("7s");
    expect(
      dock.find('[role="progressbar"]')!.getAttribute("aria-valuenow"),
    ).toBe("7");
    const buttons = dock
      .find(".voice-dock-confirm")!
      .querySelectorAll("button");
    // Confirm is the request card's, under its arming: the dock has Never mind.
    expect(buttons.map((b) => b.textContent)).toEqual(["Never mind"]);
    await dock.click(buttons[0] as FakeElement);
    expect(onCancel).toHaveBeenCalledTimes(1);
    // Without one, the dock is idle again.
    await dock.render(undefined);
    expect(dock.state()).toBe("idle");
  });

  it("takes the microphone back each way it stops listening", async () => {
    const armed: boolean[] = [];
    const dock = await mount(undefined, {
      host: {
        voiceArm: async (on: boolean) => void armed.push(on),
      },
    });
    const last = () => armed[armed.length - 1];
    // Dictation, cancelled while it records.
    await dock.click(dock.find("[data-voice-push]")!);
    expect(dock.state()).toBe("listening");
    expect(last()).toBe(true);
    await dock.click(dock.find('[aria-label="Cancel dictation"]')!);
    expect(dock.state()).toBe("idle");
    expect(last()).toBe(false);
    // Dictation dropped by the pointer (the system took it).
    await dock.click(dock.find("[data-voice-push]")!);
    expect(last()).toBe(true);
    await dock.act(async () => {
      dock
        .find("[data-voice-push]")!
        .dispatchEvent(new FakeEvent("pointercancel", { bubbles: true }));
    });
    await dock.settle();
    expect(last()).toBe(false);
    // Hands-free, ended by saying so.
    await dock.click(dock.find("[data-voice-hands-free]")!);
    expect(last()).toBe(true);
    await dock.voice({ type: "speechStart" });
    await dock.voice({ type: "final", text: "stop listening" });
    expect(
      dock.find(".voice-dock")!.getAttribute("data-hands-free"),
    ).toBeNull();
    expect(last()).toBe(false);
    // Hands-free that failed: no longer armed, before Dismiss too.
    await dock.click(dock.find("[data-voice-hands-free]")!);
    expect(last()).toBe(true);
    await dock.voice({ type: "error", message: "The recognizer stopped" });
    expect(dock.find(".voice-bar")!.textContent).toContain(
      "The recognizer stopped",
    );
    expect(last()).toBe(false);
    await dock.click(dock.find(".voice-bar button")!);
    expect(last()).toBe(false);
  });

  it("keeps its shortcuts out of dialogs, terminals, input methods and other chords", async () => {
    const dock = await mount();
    const body = dock.document.body as unknown as FakeElement;
    // Ctrl+Shift+L starts hands-free.
    await dock.key(body, "KeyL");
    expect(dock.find(".voice-dock")!.getAttribute("data-hands-free")).toBe(
      "true",
    );
    // Held down, it does not toggle it off and on.
    await dock.key(body, "KeyL", { repeat: true });
    expect(dock.find(".voice-dock")!.getAttribute("data-hands-free")).toBe(
      "true",
    );
    await dock.key(body, "KeyL");
    expect(
      dock.find(".voice-dock")!.getAttribute("data-hands-free"),
    ).toBeNull();
    // With Alt, or Meta too, it is another shortcut.
    await dock.key(body, "KeyL", { altKey: true });
    await dock.key(body, "KeyL", { metaKey: true });
    // Composing with an input method.
    await dock.key(body, "KeyL", { isComposing: true });
    await dock.key(body, "KeyL", { keyCode: 229 });
    // In a terminal.
    const terminal = dock.document.createElement("div");
    terminal.className = "terminal-surface";
    dock.document.body.appendChild(terminal);
    await dock.key(terminal as unknown as FakeElement, "KeyL");
    expect(
      dock.find(".voice-dock")!.getAttribute("data-hands-free"),
    ).toBeNull();
    // A dialog open over the page: Ctrl+Shift+Space does not dictate either.
    const dialog = dock.document.createElement("div");
    dialog.setAttribute("role", "dialog");
    dock.document.body.appendChild(dialog);
    await dock.key(body, "KeyL");
    await dock.key(body, "Space");
    expect(
      dock.find(".voice-dock")!.getAttribute("data-hands-free"),
    ).toBeNull();
    expect(dock.state()).toBe("idle");
    dialog.remove();
    await dock.key(body, "Space");
    expect(dock.state()).toBe("listening");
  });

  it("holds the speaker for a spoken approval, playing or not, until it ends", async () => {
    const { OwnVoice } = await import("../shared/ownVoice");
    const { UtteranceStore } = await import("../shared/readingHighlight");
    let said: (() => void) | undefined;
    const ownVoice = new OwnVoice({
      say: () =>
        new Promise<"completed">((resolve) => {
          said = () => resolve("completed");
        }),
      stop: () => {},
    });
    const approvals = {
      state: undefined,
      cancel: async () => {},
      forget: () => {},
      prepare: () => {},
      handBack: () => undefined,
      heard: async () => false,
      suppress: () => {},
      setCapture: () => {},
      speaker: vi.fn(),
      unheld: vi.fn(),
      onEnd: undefined as (() => void) | undefined,
    };
    // Idle: nothing plays, but a reply could start during the read-back.
    const localSpeaker = {
      info: { running: true, active: true, playing: false, paused: false },
      mark: () => 0,
      seed: () => {},
      utterance: new UtteranceStore(),
    };
    const dock = await mount(undefined, {
      props: { ownVoice, approvals, localSpeaker },
    });
    const reading = ownVoice.say("web wants to run ls.", "readback");
    await dock.settle();
    expect(dock.speakerOps).toEqual(["pause"]);
    expect(dock.holds).toEqual([true]);
    said!();
    await expect(reading).resolves.toBe("completed");
    await dock.settle();
    // Read: still held, through the window.
    expect(dock.speakerOps).toEqual(["pause"]);
    expect(dock.holds).toEqual([true]);
    // The approval ends: it goes on.
    await dock.act(async () => approvals.onEnd?.());
    await dock.settle();
    expect(dock.speakerOps).toEqual(["pause", "resume"]);
    expect(dock.holds).toEqual([true, false]);
    expect(approvals.unheld).not.toHaveBeenCalled();
  });

  it("ends a spoken approval whose speaker can't be held", async () => {
    const { OwnVoice } = await import("../shared/ownVoice");
    const { UtteranceStore } = await import("../shared/readingHighlight");
    const ownVoice = new OwnVoice({
      say: async () => "completed" as const,
      stop: () => {},
    });
    const approvals = {
      state: undefined,
      cancel: async () => {},
      forget: () => {},
      prepare: () => {},
      handBack: () => undefined,
      heard: async () => false,
      suppress: () => {},
      setCapture: () => {},
      speaker: vi.fn(),
      unheld: vi.fn(),
    };
    // Another speaker of this computer (the TUI's) speaks for it: reached through the hub,
    // which refuses.
    const localSpeaker = {
      info: { running: true, active: false, playing: false, paused: false },
      mark: () => 0,
      seed: () => {},
      utterance: new UtteranceStore(),
    };
    const dock = await mount(undefined, {
      props: { ownVoice, approvals, localSpeaker },
      rpc: (method) => {
        if (method === "speech.control") throw new Error("no speaker");
        return undefined;
      },
    });
    await ownVoice.say("web wants to run ls.", "readback");
    await dock.settle();
    expect(dock.calls.map((c) => c.method)).toContain("speech.control");
    expect(approvals.unheld).toHaveBeenCalledTimes(1);
  });

  it("tells a spoken approval when its speaker starts playing", async () => {
    const { UtteranceStore } = await import("../shared/readingHighlight");
    const approvals = {
      state: undefined,
      cancel: async () => {},
      forget: () => {},
      prepare: () => {},
      handBack: () => undefined,
      heard: async () => false,
      suppress: () => {},
      setCapture: () => {},
      speaker: vi.fn(),
      unheld: vi.fn(),
    };
    const speaker = (playing: boolean, paused = false) => ({
      info: { running: true, active: true, playing, paused },
      mark: () => 0,
      seed: () => {},
      utterance: new UtteranceStore(),
    });
    const dock = await mount(undefined, {
      props: { approvals, localSpeaker: speaker(false) },
    });
    await dock.render(undefined, { localSpeaker: speaker(true) });
    await dock.render(undefined, { localSpeaker: speaker(true, true) });
    expect(approvals.speaker.mock.calls.map((c) => c[0])).toEqual([
      false,
      true,
      false,
    ]);
  });

  it("starts from what the speaker does: Quiet, and a hands-free session deaf at once", async () => {
    const { useLocalSpeaker } = await import("../shared/useLocalSpeaker");
    const { UtteranceStore } = await import("../shared/readingHighlight");
    // App's speaker, as it was while another page showed: a reply is being read, and the
    // speaker reported it before this dock was there to hear.
    const speaker = (playing: boolean) =>
      ({
        info: {
          running: true,
          active: true,
          playing,
          paused: false,
          queued: 0,
        },
        mark: () => 0,
        seed: () => {},
        utterance: new UtteranceStore(),
      }) as ReturnType<typeof useLocalSpeaker>;
    const dock = await mount(undefined, {
      props: { localSpeaker: speaker(true) },
    });
    expect(dock.state()).toBe("speaking");
    expect(dock.find("button.voice-quiet")).not.toBeNull();
    // Hands-free begun now doesn't hear it: as it ends, the echo tail is still deaf.
    await dock.click(dock.find("[data-voice-hands-free]")!);
    expect(dock.words()).toContain("Speaking");
    await dock.render(undefined, { localSpeaker: speaker(false) });
    expect(dock.words()).toContain("Listening again in a moment");
  });

  it("announces from one live region beside the row, not inside Quiet", async () => {
    const dock = await mount();
    const region = () => dock.find('.voice-dock .sr-only[role="status"]');
    const before = region()!;
    expect(before.textContent).toContain("Hold to talk");
    expect(dock.find('.voice-dock-row [role="status"]')).toBeNull();
    await dock.voice({
      type: "speaker",
      speaker: { running: true, playing: true, paused: false, queued: 0 },
    });
    expect(dock.find("button.voice-quiet [role=status]")).toBeNull();
    // The same node, now saying it speaks.
    expect(region()).toBe(before);
    expect(region()!.textContent).toContain("Speaking");
  });

  it("waits for the workspace to connect before the tray's Start hands-free", async () => {
    const handled = vi.fn();
    const dock = await mount(undefined, {
      props: { connected: false, onHandsFreeRequest: handled },
    });
    await dock.render(undefined, { handsFreeRequest: 1 });
    expect(handled).not.toHaveBeenCalled();
    expect(dock.errors).toEqual([]);
    expect(
      dock.find(".voice-dock")!.getAttribute("data-hands-free"),
    ).toBeNull();
    await dock.render(undefined, { connected: true });
    expect(handled).toHaveBeenCalledTimes(1);
    expect(dock.find(".voice-dock")!.getAttribute("data-hands-free")).toBe(
      "true",
    );
  });
});

describe("the desktop dock's speaker and settings", () => {
  let unmount: (() => Promise<void>) | undefined;
  afterEach(async () => {
    await unmount?.();
    unmount = undefined;
  });
  const closeDock = async () => {
    await unmount?.();
    unmount = undefined;
  };

  /** The desktop's bridge: `twr speak` through the host, and a speech.status that says
   * whether live reading is on. */
  async function desktopDock(options: {
    screenReader?: boolean;
    live?: boolean;
    listenWhileSpeaking?: boolean;
    devices?: () => { kind: string; deviceId: string; label: string }[];
  }) {
    const document = installFakeDOM();
    (globalThis as any).IS_REACT_ACT_ENVIRONMENT = true;
    let live = !!options.live;
    const calls: { method: string; params: Json }[] = [];
    const enumerations: number[] = [];
    // A web capture needs the browser's media devices; this one has no microphone.
    Object.defineProperty(globalThis.navigator, "mediaDevices", {
      configurable: true,
      value: {
        enumerateDevices: async () => {
          enumerations.push(Date.now());
          return options.devices?.() ?? [];
        },
        getUserMedia: async () => {
          throw new Error("No microphone in tests");
        },
        addEventListener() {},
        removeEventListener() {},
      },
    });
    const listeners = new Set<(event: DesktopEvent) => void>();
    const speaker = {
      running: true,
      active: true,
      device: "computer",
      name: "desktop",
      playing: false,
      paused: false,
      queued: 0,
    };
    const host = {
      voiceStatus: async () => ({
        available: true,
        local: true,
        listenWhileSpeaking: !!options.listenWhileSpeaking,
      }),
      voiceTranscribe: async () => ({ text: "" }),
      voiceArm: async () => {},
      voiceSpeaker: async () => speaker,
      screenReader: async () => !!options.screenReader,
      onEvent: (callback: (event: DesktopEvent) => void) => {
        listeners.add(callback);
        return () => listeners.delete(callback);
      },
      configSet: async () => {},
    } as unknown as DesktopAPI;
    const rpc = async (method: string, params: Json = {}) => {
      calls.push({ method, params });
      if (method === "speech.status")
        return { speakers: [{ device: "computer", live }] } as Json;
      if (method === "speech.control" && params.op === "live") {
        live = params.value;
        return { speakers: 1 } as Json;
      }
      return {} as Json;
    };
    const { act, createElement } = await import("react");
    const { createRoot } = await import("react-dom/client");
    const { VoiceDock } = await import("../shared/VoiceDock");
    const container = document.createElement("div");
    document.body.appendChild(container);
    const root = createRoot(container as unknown as Element);
    const settle = () =>
      act(async () => {
        for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
      });
    await act(async () =>
      root.render(
        createElement(VoiceDock, {
          host,
          context: "default:orchestrator",
          workspace: "default",
          rpc,
          connected: true,
          allowed: true,
          conversationAllowed: true,
          submit: async () => ({ action: "sent" }),
          draft: () => {},
          hint: [],
          spoken: () => [],
          edit: () => {},
          onError: () => {},
          openSettings: () => {},
        }),
      ),
    );
    await settle();
    unmount = async () => {
      await act(async () => root.unmount());
      delete (globalThis.navigator as any).mediaDevices;
    };
    const find = (selector: string) =>
      container.querySelector(selector) as FakeElement | null;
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
    const emit = async (event: DesktopEvent) => {
      await act(async () => listeners.forEach((l) => l(event)));
      await settle();
    };
    return {
      document,
      find,
      click,
      emit,
      settle,
      calls,
      enumerations,
      live: () => live,
      speaker,
    };
  }

  const liveCalls = (calls: { method: string; params: Json }[]) =>
    calls
      .filter((c) => c.method === "speech.control" && c.params.op === "live")
      .map((c) => c.params.value);

  it("turns live reading on for hands-free, and off again under a screen reader only if it did", async () => {
    localStorage.clear();
    // No screen reader: hands-free turns it on, by itself.
    const first = await desktopDock({});
    await first.click(first.find("[data-voice-hands-free]")!);
    expect(liveCalls(first.calls)).toEqual([true]);
    expect(first.live()).toBe(true);
    await closeDock();
    // A screen reader now: the next session turns off what the last one turned on.
    const { autoLive, setAutoLive } = await import("../shared/voiceDockState");
    expect(autoLive("default")).toBe(true);
    const second = await desktopDock({ screenReader: true, live: true });
    // The flag lives in this device's storage: put it back after the fresh DOM.
    setAutoLive("default", true);
    await second.click(second.find("[data-voice-hands-free]")!);
    expect(liveCalls(second.calls)).toEqual([false]);
    expect(second.live()).toBe(false);
    await closeDock();
    // Turned on by the user (not by hands-free): it stays on under a screen reader.
    const third = await desktopDock({ screenReader: true, live: true });
    setAutoLive("default", false);
    await third.click(third.find("[data-voice-hands-free]")!);
    expect(liveCalls(third.calls)).toEqual([]);
    expect(third.live()).toBe(true);
  });

  it("leaves the user's own live reading unmarked when hands-free finds it on", async () => {
    const dock = await desktopDock({ live: true });
    const { autoLive, setAutoLive } = await import("../shared/voiceDockState");
    setAutoLive("default", false);
    await dock.click(dock.find("[data-voice-hands-free]")!);
    expect(liveCalls(dock.calls)).toEqual([]);
    expect(autoLive("default")).toBe(false);
  });

  it("offers Listen while speaking from the start, without headphones or a session", async () => {
    const dock = await desktopDock({ listenWhileSpeaking: false });
    await dock.click(dock.find(".voice-dock-menu summary")!);
    const item = dock
      .find(".voice-dock-menu")!
      .querySelectorAll("button")
      .find((b) => b.textContent.includes("Listen while speaking"))!;
    expect(item.hasAttribute("disabled")).toBe(false);
  });

  it("reads the devices again once the microphone is armed, and so sees headphones", async () => {
    let labels = false;
    const dock = await desktopDock({
      devices: () => [
        {
          kind: "audiooutput",
          deviceId: "default",
          label: labels ? "Default - AirPods Pro" : "",
        },
      ],
    });
    expect(dock.enumerations).toHaveLength(1);
    // A reply plays: no offer, the output has no name yet.
    await dock.emit({
      type: "voice-speaker",
      speaker: { ...dock.speaker, playing: true },
    } as DesktopEvent);
    expect(dock.find(".voice-dock-offer")).toBeNull();
    // Dictating arms the microphone: the browser names the devices now.
    labels = true;
    await dock.click(dock.find(".voice-quiet")!);
    await dock.emit({
      type: "voice-speaker",
      speaker: { ...dock.speaker, playing: false },
    } as DesktopEvent);
    await dock.click(dock.find("[data-voice-push]")!);
    expect(dock.enumerations.length).toBeGreaterThan(1);
    await dock.emit({
      type: "voice-speaker",
      speaker: { ...dock.speaker, playing: true },
    } as DesktopEvent);
    expect(dock.find(".voice-dock-offer")!.textContent).toContain(
      "Let me talk over replies",
    );
  });
});

describe("the words read aloud", () => {
  it("finds the message by its seq, or the one being written, never a later one", async () => {
    const { readingWords } = await import("../shared/transcript");
    const event = (seq: number, data: Json, turn = 1) => ({
      id: "e" + seq,
      thread: "orch",
      seq,
      turn,
      ts: "2026-11-17T12:00:00Z",
      kind: "agent.text",
      data,
    });
    const events = [
      event(5, { text: "The api tests pass.", final: true }),
      event(6, { text: "Docs ", delta: true }, 2),
      event(7, { text: "are merged.", delta: true }, 2),
      event(8, { text: "Docs are merged.", final: true }, 2),
    ] as any[];
    expect(readingWords(events, "orch", 5)).toBe("“The api tests pass.”");
    expect(readingWords(events, "orch", 8)).toBe("“Docs are merged.”");
    // A part of the second, as a follow reads it.
    expect(readingWords(events, "orch", 7)).toBe("“Docs are merged.”");
    // A message after these, not on screen yet: not the last one shown.
    expect(readingWords(events, "orch", 12)).toBeUndefined();
    // Being written: from its first part on.
    const writing = events.slice(0, 3);
    expect(readingWords(writing, "orch", 9)).toBe("“Docs are merged.”");
    expect(readingWords(events, "other", 5)).toBeUndefined();
  });
});

describe("the dock's shortcuts", () => {
  it("are Mod+Shift+Space and Mod+Shift+L alone, outside dialogs and terminals", () => {
    const where = { mac: true, inTerminal: false, modal: false };
    const chord = { metaKey: true, shiftKey: true };
    expect(voiceShortcut({ ...chord, code: "Space" }, where)).toBe("push");
    expect(voiceShortcut({ ...chord, code: "KeyL" }, where)).toBe("hands-free");
    expect(voiceShortcut({ ...chord, code: "KeyK" }, where)).toBeUndefined();
    for (const extra of [
      { repeat: true },
      { isComposing: true },
      { keyCode: 229 },
      { altKey: true },
      { ctrlKey: true },
      { defaultPrevented: true },
    ])
      expect(
        voiceShortcut({ ...chord, code: "KeyL", ...extra }, where),
        JSON.stringify(extra),
      ).toBeUndefined();
    expect(
      voiceShortcut({ ...chord, code: "KeyL" }, { ...where, modal: true }),
    ).toBeUndefined();
    expect(
      voiceShortcut({ ...chord, code: "KeyL" }, { ...where, inTerminal: true }),
    ).toBeUndefined();
    // Ctrl elsewhere; ⌘ there is another chord.
    const linux = { ...where, mac: false };
    expect(
      voiceShortcut({ ctrlKey: true, shiftKey: true, code: "KeyL" }, linux),
    ).toBe("hands-free");
    expect(
      voiceShortcut(
        { ctrlKey: true, metaKey: true, shiftKey: true, code: "KeyL" },
        linux,
      ),
    ).toBeUndefined();
  });
});

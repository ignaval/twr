// The voice dock's words and state (VoiceDock.tsx): pure, so they are tested without a DOM.
// The dock is one surface for voice mode (docs/voice.md) and reading aloud (docs/read-aloud.md):
// idle, listening, thinking, speaking, confirming. Each state has a word and a shape of its
// own (the orb's ring), never a colour alone.
import type { VoicePhase, VoiceMode, VoiceSessionState } from "./voice";

export type DockState =
  "idle" | "listening" | "thinking" | "speaking" | "confirming";

/**
 * A spoken approval the dock waits for (Confirming; shared/spokenApprovals.ts). The words are
 * the hub's own read-back, never text an agent wrote, and the answer is bound to the
 * request's revision. Its Confirm button is the request card's (VoiceConfirmCard.tsx), under
 * the card's arming; the dock has Never mind.
 */
export interface DockConfirm {
  /** The dock's second line: what it listens for ("Listening for “confirm allow” or
   * “never mind”"), or on a phone's sheet the read-back itself. */
  what: string;
  /** What was heard that raised it. */
  heard?: string;
  /** When the window closes (ms since the epoch); none while the read-back is said. */
  closesAt?: number;
  windowMs: number;
  onCancel(): void;
}

export interface DockInput {
  phase: VoicePhase;
  mode: VoiceMode;
  partial: string;
  /** Hands-free is not listening: this device's voice plays (or just did). */
  deaf?: boolean;
  heard?: VoiceSessionState["heard"];
  /** This device reads a reply aloud now (playing, not paused). */
  speaking: boolean;
  /** The words being read, when the speaker says which message it is. */
  reading?: string;
  /** A spoken message that was sent, whose reply has not started yet. */
  awaiting?: string;
  /** A spoken approval waits; `seconds`: what is left of its window, said in the title
   * (the phone's sheet), once it opened. */
  confirming?: Pick<DockConfirm, "what"> & { seconds?: number };
  /** Idle's second line: how to start hands-free ("⌘⇧L hands-free"). */
  hint: string;
}

export interface DockModel {
  state: DockState;
  /** The state in a word or two, shown in capitals: "Listening". */
  title: string;
  /** What goes with it: the words heard, the sentence read, how to start. */
  detail: string;
}

/** A transcript's fate, in the words the voice bar used. */
function heardWords(heard: NonNullable<VoiceSessionState["heard"]>) {
  switch (heard.outcome) {
    case "echo":
      return "Ignored its own voice";
    case "control":
      return `“${heard.text}”`;
    case "draft":
      return "Added to message box · edit, then Send";
    case "confirm":
      return `Not sent yet: “${heard.text}”`;
    case "sent":
      return `Sent “${heard.text}”`;
    case "answer":
      return `Heard “${heard.text}”`;
    default:
      return "";
  }
}

/**
 * Which of the five states the dock shows, and its words. A confirmation waiting comes first;
 * then the user talking (they are never talked over on screen); then this device's voice;
 * then what was said being recognized, sent or answered; then hands-free listening; idle last.
 */
export function dockModel(input: DockInput): DockModel {
  const { phase, mode } = input;
  if (input.confirming)
    return {
      state: "confirming",
      title:
        input.confirming.seconds === undefined
          ? "Waiting for confirmation"
          : `Waiting for confirmation · ${input.confirming.seconds}s`,
      detail: input.confirming.what,
    };
  if (mode === "push" && phase === "hearing")
    return {
      state: "listening",
      title: "Listening",
      detail:
        input.partial || "Tap again, or let go, to add it to the message box",
    };
  if (mode === "hands-free" && phase === "hearing")
    return { state: "listening", title: "Hearing you", detail: input.partial };
  if (input.speaking)
    return {
      state: "speaking",
      title: "Speaking",
      detail: input.reading || "Reading a reply aloud",
    };
  if (phase === "transcribing")
    return { state: "thinking", title: "Transcribing", detail: input.partial };
  if (phase === "sending")
    return {
      state: "thinking",
      title: "Sending to orchestrator",
      detail: input.partial,
    };
  if (mode === "hands-free" && input.awaiting && phase === "listening")
    return {
      state: "thinking",
      title: "Thinking",
      detail: `Sent “${input.awaiting}”`,
    };
  if (mode === "hands-free" && phase === "listening")
    return {
      state: "listening",
      title: input.deaf ? "Listening again in a moment" : "Listening",
      detail: input.heard
        ? heardWords(input.heard)
        : "Talk to the orchestrator · each pause sends",
    };
  return {
    state: "idle",
    title: "Hold to talk",
    detail: input.heard ? heardWords(input.heard) : input.hint,
  };
}

/** The hands-free shortcut in this platform's words: ⌘⇧L on a Mac, Ctrl+Shift+L elsewhere.
 * A phone has none: tap Hands-free. */
export function handsFreeHint(platform: string, phone: boolean): string {
  if (phone) return "The wave button: hands-free";
  return ["darwin", "ios"].includes(platform)
    ? "⌘⇧L hands-free"
    : "Ctrl+Shift+L hands-free";
}

const SPACE_ROLES = new Set([
  "button",
  "checkbox",
  "combobox",
  "link",
  "menuitem",
  "menuitemcheckbox",
  "menuitemradio",
  "option",
  "radio",
  "slider",
  "spinbutton",
  "switch",
  "tab",
  "textbox",
]);
const SPACE_TAGS = new Set([
  "a",
  "button",
  "input",
  "option",
  "select",
  "summary",
  "textarea",
]);

interface SpaceTarget {
  tagName?: string;
  isContentEditable?: boolean;
  getAttribute?(name: string): string | null;
}

/** Whether Space already means something where focus is: typing in a field, or pressing the
 * focused control. The dock's Quiet key leaves those alone. */
export function takesSpace(target: SpaceTarget | null | undefined): boolean {
  if (!target) return false;
  if (target.isContentEditable) return true;
  if (SPACE_TAGS.has(String(target.tagName || "").toLowerCase())) return true;
  const role = target.getAttribute?.("role");
  return !!role && SPACE_ROLES.has(role);
}

/** Whether a key press is the dock's Quiet key: Space alone, focus outside text fields and
 * controls (which keep their own Space). */
export function spaceQuiets(
  event: {
    code?: string;
    key?: string;
    ctrlKey?: boolean;
    metaKey?: boolean;
    altKey?: boolean;
    shiftKey?: boolean;
    repeat?: boolean;
    defaultPrevented?: boolean;
  },
  focused: SpaceTarget | null | undefined,
): boolean {
  if (event.code !== "Space" && event.key !== " ") return false;
  if (
    event.ctrlKey ||
    event.metaKey ||
    event.altKey ||
    event.shiftKey ||
    event.repeat ||
    event.defaultPrevented
  )
    return false;
  return !takesSpace(focused);
}

/** What covers the page and takes every key: a modal dialog (the palette, a form, a picker),
 * the sidebar drawer. The dock's own "Confirm spoken message" is not one. */
export const MODAL_OPEN =
  '[role="dialog"], [role="alertdialog"]:not(.voice-confirm), [aria-modal="true"], dialog[open]';

interface ShortcutEvent {
  code?: string;
  key?: string;
  keyCode?: number;
  ctrlKey?: boolean;
  metaKey?: boolean;
  altKey?: boolean;
  shiftKey?: boolean;
  repeat?: boolean;
  isComposing?: boolean;
  defaultPrevented?: boolean;
}

/**
 * Which of the dock's shortcuts a key press is: Mod+Shift+Space (`push`: dictate, then
 * transcribe) or Mod+Shift+L (`hands-free`: a session on or off), Mod being ⌘ on a Mac and
 * Ctrl elsewhere, with nothing else held. None while a key repeats, an input method composes,
 * focus is in a terminal or a modal dialog is open, as the app's own shortcuts
 * (useAppShortcuts.ts).
 */
export function voiceShortcut(
  event: ShortcutEvent,
  where: { mac: boolean; inTerminal: boolean; modal: boolean },
): "push" | "hands-free" | undefined {
  if (event.defaultPrevented || event.repeat) return undefined;
  if (event.isComposing || event.keyCode === 229) return undefined;
  if (where.inTerminal || where.modal) return undefined;
  const mod = where.mac ? event.metaKey : event.ctrlKey;
  const other = where.mac ? event.ctrlKey : event.metaKey;
  if (!mod || other || event.altKey || !event.shiftKey) return undefined;
  if (event.code === "Space") return "push";
  if (event.code === "KeyL") return "hands-free";
  return undefined;
}

/**
 * Live reading that hands-free turned on by itself (each session does, docs/voice.md), as
 * against the read-aloud switch or `/read on`: the speaker keeps the setting, so with a screen
 * reader running a later session turns off what an earlier one turned on, and leaves alone
 * what the user chose. Kept per workspace on this device.
 */
const AUTO_LIVE = "twr.voice.autoLive:";
export function autoLive(workspace: string): boolean {
  try {
    return localStorage.getItem(AUTO_LIVE + workspace) === "1";
  } catch {
    return false;
  }
}
export function setAutoLive(workspace: string, on: boolean) {
  try {
    if (on) localStorage.setItem(AUTO_LIVE + workspace, "1");
    else localStorage.removeItem(AUTO_LIVE + workspace);
  } catch {}
}

/**
 * The dock's line while a spoken approval's window is open: what it listens for, or, while
 * hands-free is deaf (something plays on this device, and its echo after), that it doesn't
 * listen now. The window runs on meanwhile.
 */
export function confirmListening(phrase: string, deaf?: boolean): string {
  return deaf
    ? `Not listening while something plays; then “${phrase}” or “never mind”`
    : `Listening for “${phrase}” or “never mind”`;
}

/**
 * What the dock's (and the hands-free sheet's) live region announces: the dock's words, but
 * while a spoken approval is under way (`approval`: its phase) or its read-back is said, a
 * neutral sentence with no answer word in it. A screen reader's voice saying "confirm allow"
 * aloud could answer the request; the phrase stays on screen, out of any live region.
 */
export function dockAnnouncement(
  model: DockModel,
  approval?: "reading" | "open" | "answering",
  readback = false,
  deaf = false,
): string {
  if (approval === "open")
    return deaf
      ? "Not listening while something plays"
      : "Waiting for your confirmation";
  if (approval === "answering") return "Answering";
  if (approval === "reading" || readback) return "Reading the request back";
  return model.detail ? `${model.title}: ${model.detail}` : model.title;
}

/** The words of an output device that is worn: no sound comes back to the microphone. */
const WORN =
  /head(?:phone|set)|ear(?:phone|bud|pod)|airpods|buds\b|beats|bluetooth|hands-?free/i;

/**
 * Whether the system's audio goes to headphones, as the browser names its default output
 * (`navigator.mediaDevices.enumerateDevices`: "Default - AirPods Pro"). Undefined when it
 * can't tell: no labels (before the microphone was allowed), or no default output listed.
 * A heuristic: a speaker named "Bluetooth" counts as worn.
 */
export function headphonesFrom(
  devices: readonly { kind: string; deviceId: string; label: string }[],
): boolean | undefined {
  const outputs = devices.filter((d) => d.kind === "audiooutput");
  const chosen =
    outputs.find((d) => d.deviceId === "default") ||
    (outputs.length === 1 ? outputs[0] : undefined);
  if (!chosen?.label) return undefined;
  return WORN.test(chosen.label);
}

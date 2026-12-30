import { useSyncExternalStore } from "react";

export interface LayoutPreferences {
  sidebar: number;
  inspector: number;
  density: "compact" | "comfortable";
  textSize: number;
  codeSize: number;
  /** Where the crew shows (CrewStrip.tsx): a row of chips under the header, or pinned as a
   * narrow rail at the left of the conversation (wide windows only). */
  crew: "auto" | "strip" | "rail";
  autoRecap: boolean;
}
export const defaultLayout: LayoutPreferences = {
  sidebar: 260,
  inspector: 320,
  density: "comfortable",
  textSize: 13,
  codeSize: 13,
  crew: "auto",
  autoRecap: true,
};
const storageKey = "twr.layout.v1";
/** The narrowest the conversation gets beside the worker panel (the inspector), which can
 * otherwise be dragged as wide as the window allows; style.css keeps the same room. */
export const MIN_CONVERSATION = 360;
/** The widths each pane may be saved at; the window may allow less (`paneMaximum`). */
export const PANE_LIMITS = {
  sidebar: { min: 200, max: 440 },
  inspector: { min: 280, max: 1600 },
} as const;
/**
 * The widest a pane can be dragged in this window: the sidebar a third of it or so; the
 * worker panel, beside the conversation, all of the work area (`workArea`) but a pinned crew
 * rail (`rail`) and the conversation's `MIN_CONVERSATION`, and over the conversation (1100 px
 * and less, where it lies over the rail too) nine tenths of the work area, as style.css
 * allows. Never under the pane's minimum.
 */
export function paneMaximum(
  pane: "sidebar" | "inspector",
  windowWidth: number,
  workArea: number,
  rail = 0,
) {
  const { min, max } = PANE_LIMITS[pane];
  const room =
    pane === "sidebar"
      ? windowWidth * (windowWidth <= 1100 ? 0.34 : 0.38)
      : windowWidth <= 1100
        ? workArea * 0.9
        : workArea - rail - MIN_CONVERSATION;
  return Math.max(min, Math.floor(Math.min(max, room)));
}
/** A pane's width after a key on its focused edge: ←/→ move the edge 10 px (50 with Shift),
 * Home and End go to the limits; undefined for any other key, or a step that moves nothing. */
export function paneWidthForKey(
  pane: "sidebar" | "inspector",
  key: string,
  shift: boolean,
  width: number,
  minimum: number,
  maximum: number,
): number | undefined {
  if (key === "Home") return minimum;
  if (key === "End") return maximum;
  if (key !== "ArrowLeft" && key !== "ArrowRight") return;
  // The sidebar's edge is at its right, the worker panel's at its left.
  const wider = (key === "ArrowRight") === (pane === "sidebar");
  const value = Math.max(
    minimum,
    Math.min(maximum, width + (wider ? 1 : -1) * (shift ? 50 : 10)),
  );
  return Math.abs(value - width) < 1 ? undefined : value;
}
const clamp = (value: unknown, fallback: number, min: number, max: number) =>
  typeof value === "number" && Number.isFinite(value)
    ? Math.max(min, Math.min(max, Math.round(value)))
    : fallback;
export function validateLayout(value: unknown): LayoutPreferences {
  const v =
    value && typeof value === "object"
      ? (value as Partial<LayoutPreferences>)
      : {};
  return {
    sidebar: clamp(
      v.sidebar,
      260,
      PANE_LIMITS.sidebar.min,
      PANE_LIMITS.sidebar.max,
    ),
    inspector: clamp(
      v.inspector,
      320,
      PANE_LIMITS.inspector.min,
      PANE_LIMITS.inspector.max,
    ),
    density: v.density === "compact" ? "compact" : "comfortable",
    textSize: clamp(v.textSize, 13, 12, 22),
    codeSize: clamp(v.codeSize, 13, 11, 24),
    crew: v.crew === "rail" || v.crew === "strip" ? v.crew : "auto",
    autoRecap: v.autoRecap !== false,
  };
}
function load() {
  try {
    return validateLayout(
      JSON.parse(localStorage.getItem(storageKey) || "null"),
    );
  } catch {
    return { ...defaultLayout };
  }
}
let current = load();
let systemScale = 1;
try {
  systemScale = Math.max(
    0.8,
    Math.min(3, Number(localStorage.getItem("twr.text-scale")) || 1),
  );
} catch {}
const subscribers = new Set<() => void>();
function apply() {
  const root = document.documentElement;
  root.dataset.density = current.density;
  root.style.setProperty("--sidebar-width", `${current.sidebar}px`);
  root.style.setProperty("--inspector-width", `${current.inspector}px`);
  root.style.setProperty(
    "--text-size",
    `${Math.min(44, current.textSize * Math.min(systemScale, 2.25))}px`,
  );
  root.style.setProperty(
    "--code-size",
    `${Math.min(32, current.codeSize * Math.min(systemScale, 2))}px`,
  );
  root.style.setProperty(
    "--reading-size",
    `${current.textSize * systemScale}px`,
  );
  window.dispatchEvent(new Event("twr:typography"));
}
export function initializeLayout() {
  apply();
}
export function setSystemTextScale(scale: number) {
  systemScale = Number.isFinite(scale) ? Math.max(0.8, Math.min(3, scale)) : 1;
  try {
    localStorage.setItem("twr.text-scale", String(systemScale));
  } catch {}
  apply();
}
export function updateLayout(patch: Partial<LayoutPreferences>) {
  current = validateLayout({ ...current, ...patch });
  try {
    localStorage.setItem(storageKey, JSON.stringify(current));
  } catch {
    /* Session preferences still apply. */
  }
  apply();
  subscribers.forEach((fn) => fn());
}
export function useLayoutPreferences() {
  return useSyncExternalStore(
    (callback) => {
      subscribers.add(callback);
      return () => {
        subscribers.delete(callback);
      };
    },
    () => current,
  );
}

/** Settings › Layout & text's sizes, before system scaling: the defaults are the second,
 * the largest the most each setting allows. */
export const TEXT_SIZE_PRESETS = {
  textSize: [12, 13, 16, 22],
  codeSize: [11, 13, 16, 24],
} as const;
const SIZE_NAMES = ["Small", "Default", "Large", "Extra large"];

/** A text size select's choices: the presets in words, and a size set another way (an
 * earlier version's slider) as "Custom (N px)" so it still shows. */
export function textSizeChoices(
  kind: keyof typeof TEXT_SIZE_PRESETS,
  current: number,
): { value: string; label: string }[] {
  const presets: readonly number[] = TEXT_SIZE_PRESETS[kind];
  const choices = presets.map((size, i) => ({
    value: String(size),
    label: SIZE_NAMES[i],
  }));
  if (presets.includes(current)) return choices;
  const custom = { value: String(current), label: `Custom (${current} px)` };
  const at = presets.findIndex((size) => size > current);
  return at < 0
    ? [...choices, custom]
    : [...choices.slice(0, at), custom, ...choices.slice(at)];
}

export type TextSizeStep = "larger" | "smaller" | "reset";

/** Ctrl (⌘ on Apple) with + or = (the + key without Shift), - or 0: a step of the text
 * size shortcuts, or undefined for any other key. */
export function textSizeShortcut(
  event: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "altKey">,
  mac: boolean,
): TextSizeStep | undefined {
  if (event.altKey || !(mac ? event.metaKey : event.ctrlKey)) return;
  if (event.key === "+" || event.key === "=") return "larger";
  if (event.key === "-" || event.key === "_") return "smaller";
  if (event.key === "0") return "reset";
}

/** One step of the shortcuts: interface and code text each move a pixel within the
 * bounds validateLayout keeps, so their difference holds until one reaches its end;
 * reset returns both to the defaults. */
export function steppedLayout(
  prefs: LayoutPreferences,
  step: TextSizeStep,
): Pick<LayoutPreferences, "textSize" | "codeSize"> {
  if (step === "reset")
    return {
      textSize: defaultLayout.textSize,
      codeSize: defaultLayout.codeSize,
    };
  const by = step === "larger" ? 1 : -1;
  const next = validateLayout({
    ...prefs,
    textSize: prefs.textSize + by,
    codeSize: prefs.codeSize + by,
  });
  return { textSize: next.textSize, codeSize: next.codeSize };
}

/** On the desktop one key press can reach both the window's keydown handler and the
 * View menu's accelerator, depending on the platform; a step from the other source
 * within this window of the last one is that same press, not a second. */
const SAME_PRESS_MS = 250;
export function textSizeStepGate(now: () => number = Date.now) {
  let last: { at: number; step: TextSizeStep; source: string } | undefined;
  return (step: TextSizeStep, source: "keyboard" | "menu") => {
    const at = now();
    const duplicate =
      last !== undefined &&
      last.source !== source &&
      last.step === step &&
      at - last.at < SAME_PRESS_MS;
    // A duplicate leaves the press it repeats as the one to compare with, so a held key
    // that both sources see keeps stepping once per repeat.
    if (!duplicate) last = { at, step, source };
    return !duplicate;
  };
}
const stepGate = textSizeStepGate();

export function stepTextSize(step: TextSizeStep, source: "keyboard" | "menu") {
  if (stepGate(step, source)) updateLayout(steppedLayout(current, step));
}

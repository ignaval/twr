import { describe, expect, it } from "vitest";
import {
  defaultLayout,
  MIN_CONVERSATION,
  paneMaximum,
  paneWidthForKey,
  steppedLayout,
  textSizeShortcut,
  textSizeStepGate,
  validateLayout,
} from "../shared/layoutPreferences";

describe("layout preferences", () => {
  it("lets the worker panel grow until the conversation beside it would be too narrow", () => {
    // Beside the conversation: all of the work area but the conversation's minimum.
    expect(paneMaximum("inspector", 1440, 1440)).toBe(1440 - MIN_CONVERSATION);
    // A pinned crew rail keeps its width beside it…
    expect(paneMaximum("inspector", 1440, 1440, 176)).toBe(
      1440 - 176 - MIN_CONVERSATION,
    );
    // …but not under it: over the conversation the drawer lies over the rail too.
    expect(paneMaximum("inspector", 1000, 1000, 176)).toBe(900);
    // Never past what can be saved, nor under the panel's minimum.
    expect(paneMaximum("inspector", 4000, 4000)).toBe(1600);
    expect(paneMaximum("inspector", 1101, 500)).toBe(280);
    // Over the conversation (1100 px and less): nine tenths of it.
    expect(paneMaximum("inspector", 1000, 1000)).toBe(900);
    // The sidebar keeps its own bounds.
    expect(paneMaximum("sidebar", 900, 900)).toBe(306);
    expect(paneMaximum("sidebar", 2000, 2000)).toBe(440);
  });

  it("moves a pane's focused edge with the arrow keys, Shift, Home and End", () => {
    const key = (
      pane: "sidebar" | "inspector",
      name: string,
      shift = false,
      width = 400,
    ) => paneWidthForKey(pane, name, shift, width, 280, 800);
    // The worker panel's edge is at its left: ← widens it, → narrows it.
    expect(key("inspector", "ArrowLeft")).toBe(410);
    expect(key("inspector", "ArrowRight")).toBe(390);
    expect(key("inspector", "ArrowLeft", true)).toBe(450);
    expect(key("inspector", "ArrowRight", true)).toBe(350);
    // The sidebar's is at its right.
    expect(key("sidebar", "ArrowRight")).toBe(410);
    expect(key("sidebar", "ArrowLeft", true)).toBe(350);
    // Within the limits; a step that moves nothing saves nothing.
    expect(key("inspector", "ArrowLeft", true, 780)).toBe(800);
    expect(key("inspector", "ArrowLeft", false, 800)).toBeUndefined();
    expect(key("inspector", "ArrowRight", true, 300)).toBe(280);
    expect(key("inspector", "Home")).toBe(280);
    expect(key("inspector", "End")).toBe(800);
    expect(key("inspector", "Enter")).toBeUndefined();
  });

  it("recovers malformed saved preferences and bounds pane/text sizes", () => {
    expect(validateLayout(null)).toEqual(defaultLayout);
    expect(
      validateLayout({
        sidebar: Infinity,
        inspector: 9999,
        textSize: 0,
        codeSize: NaN,
        density: "dense",
      }),
    ).toEqual({ ...defaultLayout, inspector: 1600, textSize: 12 });
    expect(
      validateLayout({
        sidebar: 0,
        inspector: -1,
        textSize: 99,
        codeSize: 99,
        density: "compact",
        crew: "rail",
      }),
    ).toEqual({
      sidebar: 200,
      inspector: 280,
      textSize: 22,
      codeSize: 24,
      density: "compact",
      crew: "rail",
      autoRecap: true,
    });
  });

  it("defaults to responsive navigation and keeps explicit choices", () => {
    expect(defaultLayout.crew).toBe("auto");
    expect(validateLayout({ crew: "strip", autoRecap: false })).toMatchObject({
      crew: "strip",
      autoRecap: false,
    });
    expect(validateLayout({ crew: "sidebar" }).crew).toBe("auto");
    expect(validateLayout({ crew: "rail" }).crew).toBe("rail");
    // No layout setting brings back a sidebar open by default: the drawer starts closed.
    expect(Object.keys(defaultLayout)).not.toContain("sidebarOpen");
  });

  it("reads Ctrl/⌘ with +, =, - and 0 as text size steps", () => {
    const key = (key: string, mods: Partial<KeyboardEvent> = {}) => ({
      key,
      ctrlKey: false,
      metaKey: false,
      altKey: false,
      ...mods,
    });
    const ctrl = { ctrlKey: true };
    expect(textSizeShortcut(key("+", ctrl), false)).toBe("larger");
    expect(textSizeShortcut(key("=", ctrl), false)).toBe("larger");
    expect(textSizeShortcut(key("-", ctrl), false)).toBe("smaller");
    expect(textSizeShortcut(key("0", ctrl), false)).toBe("reset");
    expect(textSizeShortcut(key("=", { metaKey: true }), true)).toBe("larger");
    // The other platform's modifier, Alt, no modifier, or another key: not a step.
    expect(
      textSizeShortcut(key("=", { metaKey: true }), false),
    ).toBeUndefined();
    expect(textSizeShortcut(key("-", ctrl), true)).toBeUndefined();
    expect(
      textSizeShortcut(key("=", { ctrlKey: true, altKey: true }), false),
    ).toBeUndefined();
    expect(textSizeShortcut(key("="), false)).toBeUndefined();
    expect(textSizeShortcut(key("k", ctrl), false)).toBeUndefined();
  });

  it("steps interface and code text a pixel at a time within bounds", () => {
    expect(steppedLayout(defaultLayout, "larger")).toEqual({
      textSize: 14,
      codeSize: 14,
    });
    expect(steppedLayout(defaultLayout, "smaller")).toEqual({
      textSize: 12,
      codeSize: 12,
    });
    // At an end a size stays put while the other keeps moving.
    const small = { ...defaultLayout, textSize: 12, codeSize: 12 };
    expect(steppedLayout(small, "smaller")).toEqual({
      textSize: 12,
      codeSize: 11,
    });
    const large = { ...defaultLayout, textSize: 22, codeSize: 20 };
    expect(steppedLayout(large, "larger")).toEqual({
      textSize: 22,
      codeSize: 21,
    });
    expect(steppedLayout(large, "reset")).toEqual({
      textSize: defaultLayout.textSize,
      codeSize: defaultLayout.codeSize,
    });
  });

  it("counts one press once when both the keydown and the menu see it", () => {
    let now = 1000;
    const gate = textSizeStepGate(() => now);
    expect(gate("larger", "keyboard")).toBe(true);
    now += 5;
    expect(gate("larger", "menu")).toBe(false);
    // A held key both see: each repeat counts once.
    now += 30;
    expect(gate("larger", "keyboard")).toBe(true);
    now += 1;
    expect(gate("larger", "menu")).toBe(false);
    // Repeats from one source alone all count.
    now += 30;
    expect(gate("larger", "keyboard")).toBe(true);
    now += 30;
    expect(gate("larger", "keyboard")).toBe(true);
    // The other source later, or a different step, is a new press.
    now += 1000;
    expect(gate("larger", "keyboard")).toBe(true);
    now += 5;
    expect(gate("smaller", "menu")).toBe(true);
  });
});

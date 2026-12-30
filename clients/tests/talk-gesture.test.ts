import { describe, expect, it } from "vitest";
import {
  TALK_CLICK_MS,
  TALK_SLOP,
  talkCancel,
  talkClick,
  talkContextChanged,
  talkDown,
  talkHold,
  talkMove,
  talkUp,
  type TalkContext,
  type TalkEffect,
  type TalkGesture,
  type TalkStep,
} from "../shared/talkGesture";

/* The phone's Talk button (shared/talkGesture.ts): every way a touch can go, step by step.
 * A gesture runs through the machine the way PhoneTalk drives it, and what it asked
 * VoiceDock for is collected. */

const idle: TalkContext = {
  speaking: false,
  recording: false,
  thinking: false,
  busy: false,
  canTalk: true,
  canHandsFree: true,
};

/** Drives one button: its gesture, and every effect asked for so far. */
function button(start: TalkContext = idle) {
  let gesture: TalkGesture | undefined;
  let ctx = start;
  let now = 0;
  let timer = false;
  const effects: TalkEffect[] = [];
  const apply = (step: TalkStep) => {
    gesture = step.gesture;
    for (const effect of step.effects) {
      if (effect === "startTimer") timer = true;
      else if (effect === "clearTimer") timer = false;
      else effects.push(effect);
    }
  };
  return {
    effects,
    get gesture() {
      return gesture;
    },
    get timer() {
      return timer;
    },
    set(next: Partial<TalkContext>) {
      ctx = { ...ctx, ...next };
      apply(talkContextChanged(gesture, ctx, now));
    },
    down(x = 0, y = 0, pointerId = 1, mouseButton = 0) {
      apply(talkDown(gesture, { pointerId, x, y, button: mouseButton }, ctx));
    },
    /** `ms` pass; the hold timer fires if it is set and that is long enough. */
    wait(ms: number) {
      now += ms;
      if (timer && ms >= 350) {
        timer = false;
        apply(talkHold(gesture, ctx, now));
      }
    },
    move(x: number, y: number, inside = true, pointerId = 1) {
      apply(talkMove(gesture, { pointerId, x, y, inside }, now));
    },
    up(inside = true, pointerId = 1) {
      apply(talkUp(gesture, { pointerId, inside }, ctx, now));
    },
    cancel(pointerId?: number) {
      apply(talkCancel(gesture, now, pointerId));
    },
    click() {
      apply(talkClick(gesture, ctx, now));
    },
  };
}

describe("the Talk button's gestures", () => {
  it("starts hands-free at a tap that comes down and lifts on it, once", () => {
    const talk = button();
    talk.down();
    expect(talk.timer).toBe(true);
    talk.wait(100);
    talk.up();
    expect(talk.timer).toBe(false);
    // Its click, a task later, is the same tap.
    talk.wait(20);
    talk.click();
    expect(talk.effects).toEqual(["handsFree"]);
  });

  it("dictates where hands-free can't start", () => {
    const talk = button({ ...idle, canHandsFree: false });
    talk.down();
    talk.up();
    talk.click();
    expect(talk.effects).toEqual(["press"]);
  });

  it("is push to talk once held, transcribing as it lifts on the button", () => {
    const talk = button();
    talk.down();
    talk.wait(350);
    expect(talk.effects).toEqual(["press"]);
    expect(talk.gesture?.phase).toBe("holding");
    // The finger drifts while it talks: still a hold.
    talk.move(30, 30, true);
    talk.up(true);
    talk.click();
    expect(talk.effects).toEqual(["press", "release"]);
  });

  it("cancels a hold that lifts off the button", () => {
    const talk = button();
    talk.down();
    talk.wait(400);
    talk.move(0, -120, false);
    talk.up(false);
    talk.click();
    expect(talk.effects).toEqual(["press", "cancel"]);
  });

  it("does nothing for a press dragged off before it held, or that wandered", () => {
    const off = button();
    off.down();
    off.move(2, 2, false);
    expect(off.timer).toBe(false);
    off.wait(400);
    off.up(true);
    off.click();
    expect(off.effects).toEqual([]);
    // A slow drag, a few points at a time past the slop, never becomes dictation.
    const slow = button();
    slow.down(100, 100);
    slow.move(100 + TALK_SLOP / 2, 100);
    slow.move(100 + TALK_SLOP + 1, 100);
    slow.wait(400);
    slow.up(true);
    slow.click();
    expect(slow.effects).toEqual([]);
    // Within the slop, it is still a tap.
    const steady = button();
    steady.down(100, 100);
    steady.move(100 + TALK_SLOP - 1, 100);
    steady.up(true);
    steady.click();
    expect(steady.effects).toEqual(["handsFree"]);
  });

  it("never starts hands-free from a touch that came down while it spoke", () => {
    const talk = button({ ...idle, speaking: true });
    talk.down();
    // No hold: the touch is a Quiet.
    expect(talk.timer).toBe(false);
    // The reply ends before the finger lifts: nothing to quiet, and nothing else.
    talk.set({ speaking: false });
    talk.wait(500);
    talk.up();
    talk.click();
    expect(talk.effects).toEqual([]);
    // While it still speaks, the tap is Quiet.
    const still = button({ ...idle, speaking: true });
    still.down();
    still.up();
    still.click();
    expect(still.effects).toEqual(["quiet"]);
  });

  it("does nothing for a tap that began idle but lifts as it speaks", () => {
    const talk = button();
    talk.down();
    talk.set({ speaking: true });
    expect(talk.timer).toBe(false);
    talk.wait(400);
    talk.up();
    talk.click();
    expect(talk.effects).toEqual([]);
  });

  it("ends a dictation that was recording at a tap", () => {
    const talk = button({ ...idle, recording: true });
    talk.down();
    expect(talk.timer).toBe(false);
    talk.up();
    talk.click();
    expect(talk.effects).toEqual(["release"]);
  });

  it("cancels on pointercancel, lost capture or unmount, with no timer left behind", () => {
    const pressing = button();
    pressing.down();
    pressing.cancel();
    expect(pressing.timer).toBe(false);
    pressing.wait(400);
    pressing.click();
    expect(pressing.effects).toEqual([]);
    const holding = button();
    holding.down();
    holding.wait(400);
    holding.cancel(1);
    expect(holding.effects).toEqual(["press", "cancel"]);
    // Another pointer's cancel is not this press's.
    const other = button();
    other.down();
    other.wait(400);
    other.cancel(2);
    expect(other.effects).toEqual(["press"]);
    // After the lift, a late lost capture changes nothing.
    other.up();
    other.cancel(1);
    expect(other.effects).toEqual(["press", "release"]);
  });

  it("drops a press whose hold the button can no longer give, and a hold the hub can't take", () => {
    const busy = button();
    busy.down();
    busy.set({ busy: true });
    expect(busy.timer).toBe(false);
    busy.wait(400);
    busy.set({ busy: false });
    busy.up();
    busy.click();
    expect(busy.effects).toEqual([]);
    // Thinking began before the hold: the timer leaves no stale press behind.
    const raced = button();
    raced.down();
    raced.set({ thinking: true });
    expect(raced.effects).toEqual([]);
    // Disconnected mid-hold: the dictation is cancelled.
    const gone = button();
    gone.down();
    gone.wait(400);
    gone.set({ canTalk: false });
    expect(gone.effects).toEqual(["press", "cancel"]);
    gone.up();
    expect(gone.effects).toEqual(["press", "cancel"]);
  });

  it("follows one finger: a second's down and up are not the first's", () => {
    const talk = button();
    talk.down(0, 0, 1);
    talk.wait(400);
    talk.down(5, 5, 2);
    talk.move(80, 80, false, 2);
    talk.up(false, 2);
    expect(talk.effects).toEqual(["press"]);
    talk.up(true, 1);
    expect(talk.effects).toEqual(["press", "release"]);
    // Only the main button.
    const right = button();
    right.down(0, 0, 1, 2);
    expect(right.gesture).toBeUndefined();
  });

  it("takes a click with no press of its own (Enter, Space, a screen reader) as a tap", () => {
    const talk = button();
    talk.click();
    expect(talk.effects).toEqual(["handsFree"]);
    // A click long after a press that never lifted on the button is a key's.
    const late = button();
    late.down();
    late.move(0, 0, false);
    late.wait(TALK_CLICK_MS + 10);
    late.click();
    expect(late.effects).toEqual(["handsFree"]);
    // Nothing while it thinks or is busy.
    const thinking = button({ ...idle, thinking: true });
    thinking.click();
    expect(thinking.effects).toEqual([]);
  });
});

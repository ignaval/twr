/* The phone's Talk button (PhoneVoice.tsx) as a pure state machine, so each way a touch can
 * go is tested without a DOM. One pointer at a time: a press that lasts TALK_HOLD_MS without
 * wandering is push to talk (dictation) until it lifts; lifted over the button it transcribes,
 * dragged off first it is cancelled. A shorter press lifted over the button, where it came
 * down, is a tap: Quiet while this device spoke when it came down, the end of a dictation
 * that was recording, else hands-free (or dictation where hands-free can't start). A press
 * that came down while this device spoke never starts anything else, whatever it does by the
 * time it lifts. A press that wanders, leaves the button, is cancelled by the system or
 * outlives the button (an unmount) does nothing, and a dictation it began is cancelled.
 * A click with no press of its own (Enter, Space, a screen reader's activation) is a tap. */

/** How long a press must last to be push to talk rather than a tap (as the dock's orb). */
export const TALK_HOLD_MS = 350;
/** How far a press may wander (CSS pixels) before it is no tap and no hold. */
export const TALK_SLOP = 12;
/** How long after a press ends its click (which follows in a task of its own) is still its
 * own, swallowed: a later click is a key's or an assistive technology's. */
export const TALK_CLICK_MS = 1000;

/** What the button can do now, as VoiceDock reports it. */
export interface TalkContext {
  speaking: boolean;
  recording: boolean;
  thinking: boolean;
  /** A recording is being opened, recognized or sent. */
  busy: boolean;
  /** The microphone can be used (connected, allowed, not hands-free). */
  canTalk: boolean;
  /** Hands-free can start (there is an orchestrator to talk to). */
  canHandsFree: boolean;
}

/** What a tap does, decided as the press came down. */
type TapKind = "quiet" | "release" | "talk" | "none";

export interface TalkGesture {
  pointerId: number;
  x: number;
  y: number;
  tap: TapKind;
  /** pressing: down, not yet a hold; holding: push to talk began; ended: up, cancelled or
   * abandoned (its click, if any, is swallowed). */
  phase: "pressing" | "holding" | "ended";
  /** When it ended (ms), for its click. */
  endedAt?: number;
}

export type TalkEffect =
  | "startTimer"
  | "clearTimer"
  | "press"
  | "release"
  | "cancel"
  | "quiet"
  | "handsFree";

export interface TalkStep {
  gesture?: TalkGesture;
  effects: TalkEffect[];
}

const same = (gesture: TalkGesture | undefined): TalkStep => ({
  gesture,
  effects: [],
});

function tapKind(ctx: TalkContext): TapKind {
  if (ctx.speaking) return "quiet";
  if (ctx.recording) return "release";
  if (ctx.thinking || ctx.busy || !ctx.canTalk) return "none";
  return "talk";
}

/** A tap's effect, by what it was when it came down and what can be done now. */
function tapEffects(tap: TapKind, ctx: TalkContext): TalkEffect[] {
  switch (tap) {
    case "quiet":
      // Came down while this device spoke: Quiet, or nothing once it stopped by itself.
      return ctx.speaking ? ["quiet"] : [];
    case "release":
      return ctx.recording ? ["release"] : [];
    case "talk":
      if (ctx.speaking || ctx.recording || ctx.thinking || ctx.busy) return [];
      if (!ctx.canTalk) return [];
      return [ctx.canHandsFree ? "handsFree" : "press"];
    default:
      return [];
  }
}

/** A pointer came down on the button. */
export function talkDown(
  gesture: TalkGesture | undefined,
  pointer: { pointerId: number; x: number; y: number; button: number },
  ctx: TalkContext,
): TalkStep {
  // A second finger while one is down is not a gesture of its own.
  if (gesture && gesture.phase !== "ended") return same(gesture);
  if (pointer.button !== 0) return same(gesture);
  const tap = tapKind(ctx);
  return {
    gesture: {
      pointerId: pointer.pointerId,
      x: pointer.x,
      y: pointer.y,
      tap,
      phase: "pressing",
    },
    effects: tap === "talk" ? ["startTimer"] : [],
  };
}

/** The hold timer fired: push to talk begins, if the press is still one that can. */
export function talkHold(
  gesture: TalkGesture | undefined,
  ctx: TalkContext,
  now: number,
): TalkStep {
  if (!gesture || gesture.phase !== "pressing" || gesture.tap !== "talk")
    return same(gesture);
  if (ctx.speaking || ctx.recording || ctx.thinking || ctx.busy || !ctx.canTalk)
    return {
      gesture: { ...gesture, phase: "ended", endedAt: now },
      effects: [],
    };
  return { gesture: { ...gesture, phase: "holding" }, effects: ["press"] };
}

/** The pointer moved: a press that wanders or leaves the button before it holds is over. */
export function talkMove(
  gesture: TalkGesture | undefined,
  pointer: { pointerId: number; x: number; y: number; inside: boolean },
  now: number,
): TalkStep {
  if (
    !gesture ||
    gesture.pointerId !== pointer.pointerId ||
    gesture.phase !== "pressing"
  )
    return same(gesture);
  const wandered =
    Math.hypot(pointer.x - gesture.x, pointer.y - gesture.y) > TALK_SLOP;
  if (!wandered && pointer.inside) return same(gesture);
  return {
    gesture: { ...gesture, phase: "ended", endedAt: now },
    effects: ["clearTimer"],
  };
}

/** The pointer lifted: a hold transcribes (or, lifted off the button, is cancelled), a press
 * lifted over the button is a tap. */
export function talkUp(
  gesture: TalkGesture | undefined,
  pointer: { pointerId: number; inside: boolean },
  ctx: TalkContext,
  now: number,
): TalkStep {
  if (!gesture || gesture.pointerId !== pointer.pointerId) return same(gesture);
  const ended: TalkGesture = { ...gesture, phase: "ended", endedAt: now };
  if (gesture.phase === "holding")
    return {
      gesture: ended,
      effects: [pointer.inside ? "release" : "cancel"],
    };
  if (gesture.phase === "pressing")
    return {
      gesture: ended,
      effects: [
        "clearTimer",
        ...(pointer.inside ? tapEffects(gesture.tap, ctx) : []),
      ],
    };
  return same(gesture);
}

/** The press is over without a lift of its own: pointercancel, lost capture, the button
 * unmounted, or what it could do changed under it (speaking began, the hub went away). A
 * dictation it began is cancelled. `pointerId` limits it to that pointer's press. */
export function talkCancel(
  gesture: TalkGesture | undefined,
  now: number,
  pointerId?: number,
): TalkStep {
  if (
    !gesture ||
    gesture.phase === "ended" ||
    (pointerId !== undefined && gesture.pointerId !== pointerId)
  )
    return same(gesture);
  return {
    gesture: { ...gesture, phase: "ended", endedAt: now },
    effects: gesture.phase === "holding" ? ["cancel"] : ["clearTimer"],
  };
}

/** What changed under a press: one that has not held yet and could no longer hold (or
 * whose tap would now do something else) is abandoned; a hold the hub can't take is
 * cancelled. */
export function talkContextChanged(
  gesture: TalkGesture | undefined,
  ctx: TalkContext,
  now: number,
): TalkStep {
  if (!gesture || gesture.phase === "ended") return same(gesture);
  if (gesture.phase === "holding")
    return ctx.canTalk ? same(gesture) : talkCancel(gesture, now);
  if (gesture.tap === "talk" && tapKind(ctx) !== "talk")
    return talkCancel(gesture, now);
  return same(gesture);
}

/** A click reached the button. One that follows a press is that press's, already handled;
 * one without (a key, a screen reader's activation) is a tap of its own, from what the
 * button does now. */
export function talkClick(
  gesture: TalkGesture | undefined,
  ctx: TalkContext,
  now: number,
): TalkStep {
  if (gesture) {
    if (gesture.phase !== "ended") return same(gesture);
    if (now - (gesture.endedAt ?? now) < TALK_CLICK_MS)
      return { gesture: undefined, effects: [] };
  }
  return { gesture: undefined, effects: tapEffects(tapKind(ctx), ctx) };
}

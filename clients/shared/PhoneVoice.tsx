// The phone's thumb zone (docs/mobile.md › Voice): voice is the phone's default input. Under
// the attention card sits one row, Catch me up (or Dictate), the Talk button and ⌨ Type:
// hold Talk to dictate (push to talk, into the message box, as the dock's microphone does),
// tap it for hands-free (which opens HandsFreeSheet); Dictate dictates by a plain tap, for
// whoever can't hold. ⌨ Type shows the message box with the keyboard,
// and the full voice dock above it, whose ⌨̸ comes back here; the choice is this device's.
// The button is the voice dock's state too: a ring that follows your voice while it
// listens, a dashed ring while it thinks, a filled disc while it speaks (then a tap is
// Quiet), each with its word under it. No speech code of its own: VoiceDock hands it the
// session's calls.
import { useCallback, useEffect, useRef, type ReactNode } from "react";
import {
  AudioLines,
  Keyboard,
  Loader,
  Mic,
  ShieldQuestion,
  VolumeX,
} from "lucide-react";
import { handsFreeHint, type DockModel } from "./voiceDockState";
import {
  TALK_HOLD_MS,
  talkCancel,
  talkClick,
  talkContextChanged,
  talkDown,
  talkHold,
  talkMove,
  talkUp,
  type TalkContext,
  type TalkGesture,
  type TalkStep,
} from "./talkGesture";

/** Where this device keeps its choice of input on a phone: the Talk button or the keyboard. */
export const PHONE_INPUT_KEY = "twr.phone.input";
export type PhoneInput = "voice" | "type";

/** This device's last choice: the Talk button unless it chose the keyboard. */
export function readPhoneInput(): PhoneInput {
  try {
    return localStorage.getItem(PHONE_INPUT_KEY) === "type" ? "type" : "voice";
  } catch {
    return "voice";
  }
}

export function savePhoneInput(input: PhoneInput) {
  try {
    localStorage.setItem(PHONE_INPUT_KEY, input);
  } catch {
    // A choice not kept is asked again next time; nothing else depends on it.
  }
}

/** What the phone's voice dock is given by App (VoiceDock's `phone`). */
export interface PhoneVoiceProps {
  /** ⌨ Type was chosen: the message box and the full dock, not the Talk button. */
  typing: boolean;
  setTyping(typing: boolean): void;
  /** Hands-free's sheet opened or closed: what it covers answers nothing meanwhile. */
  onSheet?(open: boolean): void;
  /** The request the hands-free sheet shows, as one large card. */
  attention?: ReactNode;
  /** A spoken approval's card (VoiceConfirmCard), shown in the sheet in place of the
   * request while it waits. */
  confirm?: ReactNode;
  /** The workspace, named in the hands-free sheet's title. */
  place?: string;
}

const icons: Record<DockModel["state"], ReactNode> = {
  idle: <Mic size={28} aria-hidden="true" />,
  listening: <Mic size={28} aria-hidden="true" />,
  thinking: <Loader size={28} aria-hidden="true" />,
  speaking: <AudioLines size={28} aria-hidden="true" />,
  confirming: <ShieldQuestion size={28} aria-hidden="true" />,
};

/**
 * The Talk row. A press that lasts `TALK_HOLD_MS` starts dictation and letting go over the
 * button transcribes it into the message box (dragged off first, it is cancelled); a
 * shorter tap (or Enter/Space) starts hands-free, or, where hands-free can't start (no
 * orchestrator here), dictates until the next tap. While this device reads aloud the tap is
 * Quiet; while it thinks the button waits. The gestures are talkGesture.ts's. Dictate (beside
 * it) starts and ends a dictation by an ordinary activation, for a keyboard, a switch or a
 * screen reader that can't hold.
 */
export function PhoneTalk({
  model,
  level,
  recording,
  canTalk,
  canHandsFree,
  busy,
  press,
  release,
  cancel,
  handsFree,
  quiet,
  catchUp,
  briefing,
  confirm,
  onType,
  problem,
  review,
}: {
  model: DockModel;
  level: number;
  /** Push to talk is recording. */
  recording: boolean;
  /** The microphone can be used now (connected, allowed, idle or dictating). */
  canTalk: boolean;
  /** Hands-free can start now (there is an orchestrator to talk to). */
  canHandsFree: boolean;
  /** A recording is being opened, recognized or sent. */
  busy: boolean;
  press(): void;
  release(): void;
  cancel(): void;
  handsFree(): void;
  quiet(): void;
  catchUp?: () => void;
  /** A briefing being read aloud: the line said, where it is, and Skip. The row is then a
   * mini voice bar (Quiet, Skip). */
  briefing?: {
    text: string;
    at: number;
    of: number;
    skip(): void;
    /** Hands-free hears its words ("skip", "repeat", "stop") now; else only taps work. */
    listening?: boolean;
  };
  /** Confirming: what is confirmed, its countdown and its buttons (VoiceDock's). */
  confirm?: ReactNode;
  onType(): void;
  problem?: ReactNode;
  review?: ReactNode;
}) {
  const speaking = model.state === "speaking";
  const thinking = model.state === "thinking";
  const ctx: TalkContext = {
    speaking,
    recording,
    thinking,
    busy,
    canTalk,
    canHandsFree,
  };
  const latest = useRef({ ctx, press, release, cancel, handsFree, quiet });
  latest.current = { ctx, press, release, cancel, handsFree, quiet };
  const gesture = useRef<TalkGesture>(undefined);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const apply = useCallback((step: TalkStep) => {
    gesture.current = step.gesture;
    const run = latest.current;
    for (const effect of step.effects)
      switch (effect) {
        case "startTimer":
          clearTimeout(timer.current);
          timer.current = setTimeout(() => {
            timer.current = undefined;
            apply(
              talkHold(gesture.current, latest.current.ctx, performance.now()),
            );
          }, TALK_HOLD_MS);
          break;
        case "clearTimer":
          clearTimeout(timer.current);
          timer.current = undefined;
          break;
        case "press":
          run.press();
          break;
        case "release":
          run.release();
          break;
        case "cancel":
          run.cancel();
          break;
        case "quiet":
          run.quiet();
          break;
        case "handsFree":
          run.handsFree();
          break;
      }
  }, []);
  // What the button can do changed under a press (speaking began, the hub went away).
  useEffect(() => {
    apply(talkContextChanged(gesture.current, ctx, performance.now()));
  }, [speaking, recording, thinking, busy, canTalk, canHandsFree, apply]);
  // Gone mid-press (turned past 800 points, ⌨ Type, another page): no timer outlives it,
  // and a dictation it held open is cancelled.
  useEffect(
    () => () => {
      clearTimeout(timer.current);
      timer.current = undefined;
      apply(talkCancel(gesture.current, performance.now()));
    },
    [apply],
  );
  const inside = (event: React.PointerEvent<HTMLButtonElement>) => {
    const box = event.currentTarget.getBoundingClientRect();
    return (
      event.clientX >= box.left &&
      event.clientX <= box.right &&
      event.clientY >= box.top &&
      event.clientY <= box.bottom
    );
  };
  const down = (event: React.PointerEvent<HTMLButtonElement>) => {
    const before = gesture.current;
    apply(
      talkDown(
        before,
        {
          pointerId: event.pointerId,
          x: event.clientX,
          y: event.clientY,
          button: event.button,
        },
        ctx,
      ),
    );
    if (gesture.current !== before)
      event.currentTarget.setPointerCapture?.(event.pointerId);
  };
  const label = speaking
    ? `Quiet: stop reading aloud. ${model.detail}`
    : recording
      ? "Stop and add what you said to the message box"
      : canHandsFree
        ? "Talk: tap for hands-free, hold to dictate"
        : "Talk: dictate a message";
  // Idle says what a press does here (the dock's own words name its wave button).
  // A live region: while a spoken approval waits, never its phrase (a screen reader saying
  // it could answer the request); the confirm row shows it.
  const hint =
    model.state === "confirming"
      ? "Waiting for your confirmation"
      : model.state === "idle" && model.detail === handsFreeHint("", true)
        ? canHandsFree
          ? "Hold to talk · tap for hands-free"
          : "Hold to talk · tap to dictate"
        : model.detail;
  // Dictation by an ordinary activation: Talk's tap is hands-free here, its hold needs a
  // finger that can stay down.
  const dictate = canHandsFree && (
    <button
      type="button"
      className={`phone-voice-side phone-voice-dictate ${catchUp ? "sr-only-focusable" : ""}`}
      aria-label={
        recording
          ? "Stop dictating: add it to the message box"
          : "Dictate a draft"
      }
      title="Dictate into the message box, to send as typed"
      aria-pressed={recording}
      disabled={!recording && (speaking || thinking || busy || !canTalk)}
      onClick={() => (recording ? release() : press())}
    >
      <Mic size={16} aria-hidden="true" />
      {recording ? "Done" : "Dictate"}
    </button>
  );
  return (
    <section
      className="voice-dock phone-voice"
      data-state={model.state}
      aria-label="Voice"
    >
      {problem}
      {review}
      {confirm}
      {briefing ? (
        <>
          <div className="phone-mini-voice" data-state="speaking">
            <span className="voice-orb" aria-hidden="true">
              <AudioLines size={18} aria-hidden="true" />
            </span>
            <span className="phone-mini-words">
              <span className="phone-mini-state">
                Speaking · {briefing.at}/{briefing.of}
              </span>
              <span className="phone-mini-line">“{briefing.text}”</span>
            </span>
            <button
              type="button"
              className="phone-voice-side"
              aria-label="Quiet: stop reading the briefing"
              onClick={quiet}
            >
              <VolumeX size={15} aria-hidden="true" /> Quiet
            </button>
            <button
              type="button"
              className="phone-voice-side ghost"
              aria-label="Skip to the next line"
              onClick={briefing.skip}
            >
              Skip ›
            </button>
          </div>
          <p className="phone-voice-hint" role="status" aria-live="polite">
            <span className="phone-voice-detail">
              {briefing.listening
                ? "Say “skip”, “repeat” or “stop”"
                : "Tap Quiet or Skip"}
            </span>
          </p>
        </>
      ) : (
        <>
          <div className="phone-voice-row">
            {catchUp ? (
              <button
                type="button"
                className="phone-voice-side"
                onClick={catchUp}
              >
                Catch me up
              </button>
            ) : (
              dictate || (
                <span className="phone-voice-side spacer" aria-hidden="true" />
              )
            )}
            <button
              type="button"
              className={`phone-talk ${recording ? "recording" : ""}`}
              style={{ "--voice-level": String(level) } as React.CSSProperties}
              aria-label={label}
              aria-describedby="twr-phone-voice-hint"
              aria-pressed={recording || undefined}
              // Not `disabled`: a button disabled mid-press (busy as dictation opens) would lose
              // the press. What it can do now is the gesture's to tell (talkGesture.ts).
              aria-disabled={
                (!speaking && !recording && (thinking || busy || !canTalk)) ||
                undefined
              }
              onPointerDown={down}
              onPointerMove={(event) =>
                apply(
                  talkMove(
                    gesture.current,
                    {
                      pointerId: event.pointerId,
                      x: event.clientX,
                      y: event.clientY,
                      inside: inside(event),
                    },
                    performance.now(),
                  ),
                )
              }
              onPointerUp={(event) =>
                apply(
                  talkUp(
                    gesture.current,
                    { pointerId: event.pointerId, inside: inside(event) },
                    ctx,
                    performance.now(),
                  ),
                )
              }
              onPointerCancel={(event) =>
                apply(
                  talkCancel(
                    gesture.current,
                    performance.now(),
                    event.pointerId,
                  ),
                )
              }
              onLostPointerCapture={(event) =>
                apply(
                  talkCancel(
                    gesture.current,
                    performance.now(),
                    event.pointerId,
                  ),
                )
              }
              onContextMenu={(event) => event.preventDefault()}
              onClick={() =>
                apply(talkClick(gesture.current, ctx, performance.now()))
              }
              data-voice-talk
            >
              {speaking ? (
                <VolumeX size={28} aria-hidden="true" />
              ) : (
                icons[model.state]
              )}
            </button>
            <button
              type="button"
              className="phone-voice-side"
              aria-label="Type a message"
              title="Type: show the message box and the keyboard"
              onClick={onType}
            >
              <Keyboard size={16} aria-hidden="true" />
              Type
            </button>
          </div>
          <p
            className="phone-voice-hint"
            id="twr-phone-voice-hint"
            role="status"
            aria-live="polite"
          >
            {model.state !== "idle" && (
              <span className="phone-voice-state">
                {speaking ? "Speaking · tap to quiet" : model.title}
              </span>
            )}
            <span className="phone-voice-detail">{hint}</span>
          </p>
          {catchUp && dictate}
        </>
      )}
    </section>
  );
}

// The phone's thumb zone (docs/mobile.md › Voice): voice is the phone's default input. Under
// the attention card sits one row, Catch me up, the Talk button and ⌨ Type: hold Talk to
// dictate (push to talk, into the message box, as the dock's microphone does), tap it for
// hands-free (which opens HandsFreeSheet). ⌨ Type shows the message box with the keyboard,
// and the full voice dock above it, whose ⌨̸ comes back here; the choice is this device's.
// The button is the voice dock's state too: a ring that follows your voice while it
// listens, a dashed ring while it thinks, a filled disc while it speaks (then a tap is
// Quiet), each with its word under it. No speech code of its own: VoiceDock hands it the
// session's calls.
import { useRef, type ReactNode } from "react";
import {
  AudioLines,
  Keyboard,
  Loader,
  Mic,
  ShieldQuestion,
  VolumeX,
} from "lucide-react";
import { handsFreeHint, type DockModel } from "./voiceDockState";

/** How long a press must last to be push to talk rather than a tap (as the dock's orb). */
export const TALK_HOLD_MS = 350;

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
 * The Talk row. A press that lasts `TALK_HOLD_MS` starts dictation and letting go
 * transcribes it into the message box; a shorter tap (or Enter/Space) starts hands-free,
 * or, where hands-free can't start (no orchestrator here), dictates until the next tap.
 * While this device reads aloud the tap is Quiet; while it thinks the button waits.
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
  /** Confirming: what is confirmed, its countdown and its buttons (VoiceDock's). */
  confirm?: ReactNode;
  onType(): void;
  problem?: ReactNode;
  review?: ReactNode;
}) {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  // The press became push to talk: its click (as the finger lifts) is not a tap.
  const held = useRef(false);
  const speaking = model.state === "speaking";
  const thinking = model.state === "thinking";
  const tap = () => {
    if (speaking) quiet();
    else if (recording) release();
    else if (thinking || busy || !canTalk) return;
    else if (canHandsFree) handsFree();
    else press();
  };
  const down = (event: React.PointerEvent<HTMLButtonElement>) => {
    held.current = false;
    if (event.button !== 0 || speaking || recording || busy || !canTalk) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      timer.current = undefined;
      held.current = true;
      press();
    }, TALK_HOLD_MS);
  };
  const up = () => {
    clearTimeout(timer.current);
    timer.current = undefined;
    if (held.current) release();
  };
  const label = speaking
    ? `Quiet: stop reading aloud. ${model.detail}`
    : recording
      ? "Stop and add what you said to the message box"
      : canHandsFree
        ? "Talk: tap for hands-free, hold to dictate"
        : "Talk: dictate a message";
  // Idle says what a press does here (the dock's own words name its wave button).
  const hint =
    model.state === "idle" && model.detail === handsFreeHint("", true)
      ? canHandsFree
        ? "Hold to talk · tap for hands-free"
        : "Hold to talk · tap to dictate"
      : model.detail;
  return (
    <section
      className="voice-dock phone-voice"
      data-state={model.state}
      aria-label="Voice"
    >
      {problem}
      {review}
      {confirm}
      <div className="phone-voice-row">
        {catchUp ? (
          <button type="button" className="phone-voice-side" onClick={catchUp}>
            Catch me up
          </button>
        ) : (
          <span className="phone-voice-side spacer" aria-hidden="true" />
        )}
        <button
          type="button"
          className={`phone-talk ${recording ? "recording" : ""}`}
          style={{ "--voice-level": String(level) } as React.CSSProperties}
          aria-label={label}
          aria-describedby="twr-phone-voice-hint"
          aria-pressed={recording || undefined}
          disabled={!speaking && !recording && (thinking || busy || !canTalk)}
          onPointerDown={down}
          onPointerUp={up}
          onPointerCancel={() => {
            clearTimeout(timer.current);
            timer.current = undefined;
            if (held.current) cancel();
            held.current = false;
          }}
          onContextMenu={(event) => event.preventDefault()}
          onClick={() => {
            if (held.current) {
              held.current = false;
              return;
            }
            tap();
          }}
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
    </section>
  );
}

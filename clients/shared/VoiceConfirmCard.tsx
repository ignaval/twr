// A spoken approval waiting for its confirmation (docs/voice.md, "Confirming a spoken
// answer"), as the attention dock shows it in place of the request's card (Confirm by voice)
// and as the hands-free sheet's card: what was heard, the hub's read-back, the time left, and
// the two buttons. Confirm is a tap on the request's own answer, under the same rules as
// every request card: it counts only once the buttons have been on screen for 600 ms, from
// a press that began then, while nothing covers them, at the revision that was read back.
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Lock, Volume2 } from "lucide-react";
import { mayAnswer, pressAllows, type Press } from "./arming";
import { canRespond } from "./attention";
import { errorMessage } from "./errors";
import {
  confirmLabel,
  neutralReadback,
  type ApprovalState,
} from "./spokenApprovals";
import { useSheetCovered } from "./sheetCovered";
import { uncovered, useArming } from "./useArming";
import type { Attention } from "./types";

/** Now, again every quarter second while `on`: a countdown's clock. */
export function useTicking(on: boolean) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!on) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 250);
    return () => clearInterval(timer);
  }, [on]);
  return now;
}

/** The seconds left to say the confirmation, and the share of the window left (0 to 1);
 * undefined while the read-back is said (the window has not opened). */
export function confirmTimeLeft(approval: ApprovalState, now: number) {
  if (approval.closesAt === undefined) return undefined;
  const left = Math.max(0, approval.closesAt - now);
  return {
    seconds: Math.ceil(left / 1000),
    share: approval.windowMs > 0 ? Math.min(1, left / approval.windowMs) : 0,
  };
}

/** The read-back with its two phrases in bold: "Say **confirm allow**, or **never mind**." */
export function readbackParts(readback: string, phrase: string): ReactNode[] {
  const marks = [phrase, "never mind"].filter(Boolean);
  const out: ReactNode[] = [];
  let rest = readback;
  let key = 0;
  while (rest) {
    let at = -1;
    let found = "";
    for (const mark of marks) {
      const i = rest.toLowerCase().indexOf(mark.toLowerCase());
      if (i >= 0 && (at < 0 || i < at)) {
        at = i;
        found = mark;
      }
    }
    if (at < 0) {
      out.push(rest);
      break;
    }
    if (at > 0) out.push(rest.slice(0, at));
    out.push(<b key={key++}>{rest.slice(at, at + found.length)}</b>);
    rest = rest.slice(at + found.length);
  }
  return out;
}

/** 🔒 Screen only: a request no spoken answer may answer, with the hub's reason. */
export function ScreenOnlyBadge({ reason }: { reason: string }) {
  return (
    <span
      className="screen-only-badge"
      title={`Answered on screen only: ${reason}`}
      aria-label={`Screen only: ${reason}`}
      role="img"
    >
      <Lock size={11} aria-hidden="true" />
      <span aria-hidden="true">Screen only</span>
    </span>
  );
}

export function VoiceConfirmCard({
  approval,
  item,
  threadName,
  readOnly,
  obscured = false,
  variant,
  onConfirm,
  onCancel,
}: {
  approval: ApprovalState;
  /** The request as it is open now (by its id); none once it went. */
  item?: Attention;
  threadName: string;
  readOnly: boolean;
  /** Something covers the card: it answers nothing, and arms afresh once uncovered. */
  obscured?: boolean;
  /** `dock`: the attention dock's card, read-back included; `sheet`: the hands-free
   * sheet's, whose large words say the read-back already. */
  variant: "dock" | "sheet";
  /** Answers the request at the proposal's revision (SpokenApprovals.confirmByButton). */
  onConfirm(item: Attention): Promise<void>;
  onCancel(): void;
}) {
  const { proposal } = approval;
  // On the hands-free sheet, a dialog over it covers the card too.
  obscured = useSheetCovered() || obscured;
  const ids = useId();
  const now = useTicking(true);
  const time = confirmTimeLeft(approval, now);
  const identity = `${proposal.attn_id}:${proposal.revision}:${proposal.token}`;
  const buttons = useRef<HTMLDivElement>(null);
  const arming = useArming(buttons, identity, obscured);
  const press = useRef<Press<Element>>(undefined);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const pending = useRef(false);
  // The request changed (answered, raised again) since it was read back: Confirm answers
  // nothing; the dock's request card comes back once this ends.
  const current =
    !!item &&
    item.attn_id === proposal.attn_id &&
    item.revision === proposal.revision;
  const answering = approval.phase === "answering";
  const locked = readOnly || busy || answering || !current;
  const confirm = async (button: Element | null) => {
    const pressed = press.current;
    press.current = undefined;
    if (
      !item ||
      !current ||
      pending.current ||
      obscured ||
      !canRespond(item, busy) ||
      !pressAllows<Element | null>(pressed, button, identity) ||
      !mayAnswer({
        arming: arming.state(button),
        now: performance.now(),
        busy,
        sent: answering,
        readOnly,
      }) ||
      !uncovered(button)
    )
      return;
    pending.current = true;
    setBusy(true);
    setError("");
    try {
      await onConfirm(item);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  const kind = proposal.reason === "question" ? "question" : "permission";
  const waiting = !locked && !arming.armed;
  return (
    <article
      className={`voice-confirm-card ${variant}`}
      aria-labelledby={`${ids}-tag ${ids}-thread`}
      aria-describedby={`${ids}-readback`}
      data-phase={approval.phase}
    >
      {/* On the sheet its large words and title say all this already. */}
      <header
        className={`voice-confirm-head ${variant === "sheet" ? "sr-only" : ""}`}
      >
        <span className="voice-confirm-tag" id={`${ids}-tag`}>
          Confirm by voice
        </span>
        <span className="voice-confirm-thread" id={`${ids}-thread`}>
          {threadName}
        </span>
        <span className="voice-confirm-kind">· {kind}</span>
        <span className="voice-confirm-time" aria-live="off">
          {answering ? (
            "Answering…"
          ) : time ? (
            <>
              closes in <b>{time.seconds}s</b>
            </>
          ) : (
            "Reading it back…"
          )}
        </span>
      </header>
      <p className="voice-confirm-heard">Heard: “{approval.heard}”</p>
      {kind === "question" && item?.summary && (
        // A question's read-back never says its text (the agent wrote it): it is here.
        <p className="voice-confirm-question">
          <span className="muted">The question: </span>
          {item.summary}
        </p>
      )}
      {/* A screen reader is given the read-back without the phrase: its voice saying it
          could answer the request. */}
      <p className="sr-only" id={`${ids}-readback`}>
        {neutralReadback(proposal)}
      </p>
      {variant !== "sheet" && (
        <p className="voice-confirm-readback" aria-hidden="true">
          <Volume2 size={13} aria-hidden="true" /> “
          {readbackParts(proposal.readback, proposal.confirm_phrase)}”
        </p>
      )}
      <span
        className="voice-confirm-bar"
        role="progressbar"
        aria-label="Time left to confirm"
        aria-valuemin={0}
        aria-valuemax={Math.round(approval.windowMs / 1000)}
        aria-valuenow={time?.seconds ?? Math.round(approval.windowMs / 1000)}
        aria-valuetext={
          time ? `${time.seconds} seconds left` : "Opens once it is read back"
        }
      >
        <i style={{ width: `${Math.round((time?.share ?? 1) * 100)}%` }} />
      </span>
      <div
        ref={buttons}
        className={`voice-confirm-buttons ${waiting ? "arming" : ""}`}
        data-armed={arming.armed && !locked ? "true" : "false"}
        onPointerDownCapture={(event) => {
          const button =
            event.target instanceof Element
              ? event.target.closest("button")
              : null;
          press.current = button
            ? {
                button,
                identity,
                armed:
                  !obscured &&
                  mayAnswer({
                    arming: arming.state(button),
                    now: performance.now(),
                    busy,
                    sent: answering,
                    readOnly,
                  }),
              }
            : undefined;
        }}
        onKeyDownCapture={() => {
          // What a key activates goes by the arming alone, never an earlier tap's press.
          press.current = undefined;
        }}
      >
        <button
          type="button"
          className="voice-confirm-yes"
          disabled={locked}
          aria-disabled={waiting || undefined}
          // Its name for a screen reader never is the phrase itself.
          aria-label={`${proposal.verb.charAt(0).toUpperCase()}${proposal.verb.slice(1)} by tap`}
          data-voice-confirm
          onClick={(event) => void confirm(event.currentTarget)}
        >
          {confirmLabel(proposal)}
        </button>
        <button
          type="button"
          disabled={answering}
          data-voice-never-mind
          onClick={onCancel}
        >
          Never mind
        </button>
        {variant === "dock" && (
          <span className="voice-confirm-hint">
            Answers request {threadName}·{proposal.attn_id} @ rev{" "}
            {proposal.revision} only
          </span>
        )}
      </div>
      {!current && !answering && (
        <p className="voice-confirm-changed" role="status">
          That request changed; look at the screen.
        </p>
      )}
      {readOnly && <p className="muted">This device has read-only access.</p>}
      {error && (
        <p role="alert" className="error-text">
          {error} Review the current request before trying again.
        </p>
      )}
    </article>
  );
}

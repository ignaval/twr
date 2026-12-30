// Hands-free on a phone (docs/mobile.md › Voice): a full-screen sheet for walking, shown while
// a hands-free session runs. A large orb with the state in words, one thing to read in large
// type (what you are saying, or what is being read aloud), one request as one large card
// (its buttons; a spoken answer is never an answer), and while this device speaks the whole
// sheet is Quiet. ✕, Esc and Android's back leave hands-free. A modal dialog: focus stays in
// it and the app behind is inert. It asks the screen to stay awake while it shows, where
// the web view can (the Screen Wake Lock API).
import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { AudioLines, Loader, Mic, ShieldQuestion, X } from "lucide-react";
import { useCoveredModal, useModal } from "./a11y";
import { AttentionCard } from "./AttentionViews";
import { SheetCovered, useSheetCovered } from "./sheetCovered";
import { dockIndex, dockOrder } from "./crew";
import type { DockModel } from "./voiceDockState";
import type { Attention, Json, Thread } from "./types";

/** Controls inside the sheet keep their own taps: only a tap elsewhere is Quiet. */
const OWN_TAP =
  "button, a, input, textarea, select, summary, label, [role=button], [role=link]";

/** A screen wake lock as the web view hands it out (`navigator.wakeLock`). */
export interface WakeLockSentinelLike {
  readonly released?: boolean;
  release(): Promise<void>;
}
export interface WakeLockLike {
  request(type: "screen"): Promise<WakeLockSentinelLike>;
}

/**
 * Holds one screen wake lock while the page shows, from now until the returned function is
 * called. The system lets go of it when the app leaves the screen; it is asked for again on
 * return, one request at a time: a lock that arrives once another is held, the page has
 * gone or the keeper stopped is let go at once, so none is left behind.
 */
export function keepScreenOn(
  wakeLock: WakeLockLike,
  doc: Pick<
    Document,
    "visibilityState" | "addEventListener" | "removeEventListener"
  > = document,
) {
  let live = true;
  let asking = false;
  let lock: WakeLockSentinelLike | undefined;
  const drop = (sentinel: WakeLockSentinelLike | undefined) =>
    void sentinel?.release().catch(() => {});
  const take = () => {
    if (!live || asking || doc.visibilityState !== "visible") return;
    if (lock && !lock.released) return;
    asking = true;
    wakeLock.request("screen").then(
      (taken) => {
        asking = false;
        if (!live || doc.visibilityState !== "visible") drop(taken);
        else if (lock && !lock.released) drop(taken);
        else lock = taken;
      },
      () => {
        asking = false;
      },
    );
  };
  const changed = () => {
    if (doc.visibilityState === "visible") take();
    else {
      // The system has let go of it already; its sentinel is not used again.
      drop(lock);
      lock = undefined;
    }
  };
  take();
  doc.addEventListener("visibilitychange", changed);
  return () => {
    live = false;
    doc.removeEventListener("visibilitychange", changed);
    drop(lock);
    lock = undefined;
  };
}

/** Keeps the screen on while `on`, where the web view offers a wake lock; nothing elsewhere. */
function useWakeLock(on: boolean) {
  useEffect(() => {
    const wakeLock = (navigator as Navigator & { wakeLock?: WakeLockLike })
      .wakeLock;
    if (!on || !wakeLock) return;
    return keepScreenOn(wakeLock);
  }, [on]);
}

const orbIcons: Record<DockModel["state"], ReactNode> = {
  idle: <Mic size={44} aria-hidden="true" />,
  listening: <Mic size={44} aria-hidden="true" />,
  thinking: <Loader size={44} aria-hidden="true" />,
  speaking: <AudioLines size={44} aria-hidden="true" />,
  confirming: <ShieldQuestion size={44} aria-hidden="true" />,
};

export function HandsFreeSheet({
  model,
  level,
  place,
  problem,
  attention,
  confirm,
  headset,
  announce,
  onQuiet,
  onLeave,
}: {
  model: DockModel;
  /** What its live region announces (VoiceDock's `dockAnnouncement`): while a spoken approval
   * is under way, a neutral sentence; the large words (the read-back) are then not read out,
   * since a screen reader saying the phrase could answer the request. */
  announce?: string;
  /** The microphone's level, 0 to 1: the listening ring grows with it. */
  level: number;
  /** The workspace, beside the title. */
  place?: string;
  /** A problem the session goes on with (the dock's bar). */
  problem?: ReactNode;
  /** The request to answer, as one large card (App's SheetAttention). */
  attention?: ReactNode;
  /** Confirming's card: what is confirmed, its countdown and buttons. Shown in place of the
   * request while given. */
  confirm?: ReactNode;
  /** Headphones are on: a word on talking over replies. Omitted where it can't be told. */
  headset?: string;
  onQuiet(): void;
  onLeave(): void;
}) {
  const ids = useId();
  const root = useRef<HTMLDivElement>(null);
  const close = useRef<HTMLButtonElement>(null);
  useModal(root, {
    onClose: onLeave,
    initialFocus: () => close.current,
  });
  useWakeLock(true);
  // A dialog opened from the sheet (a link's confirmation, a loop's setup) lies over it.
  const covered = useCoveredModal(root);
  const speaking = model.state === "speaking";
  const sheet = (
    <div
      ref={root}
      className="hands-free-sheet"
      role="dialog"
      aria-modal="true"
      aria-labelledby={`${ids}-title`}
      data-state={model.state}
      onClick={(event) => {
        if (
          speaking &&
          !(event.target as Element).closest?.(OWN_TAP) &&
          !window.getSelection?.()?.toString()
        )
          onQuiet();
      }}
    >
      <header className="hands-free-head">
        <h2 id={`${ids}-title`}>
          Hands-free
          {place && <span className="hands-free-place"> · {place}</span>}
        </h2>
        <button
          ref={close}
          type="button"
          className="icon-button hands-free-close"
          aria-label="Stop hands-free voice"
          title="Leave hands-free (Esc)"
          onClick={onLeave}
        >
          <X size={20} aria-hidden="true" />
        </button>
      </header>
      <div className="hands-free-body">
        <div
          className="hands-free-orb"
          style={
            {
              "--voice-level": String(Math.max(0, Math.min(1, level))),
            } as React.CSSProperties
          }
          aria-hidden="true"
        >
          {orbIcons[model.state]}
        </div>
        <span className="sr-only" role="status" aria-live="polite">
          {announce ??
            (model.detail ? `${model.title}: ${model.detail}` : model.title)}
        </span>
        <div
          className="hands-free-words"
          aria-hidden={model.state === "confirming" || undefined}
        >
          <p className="hands-free-state">{model.title}</p>
          {model.detail && <p className="hands-free-say">{model.detail}</p>}
        </div>
        {problem}
        {confirm ? (
          <div className="hands-free-card hands-free-confirm">
            <SheetCovered.Provider value={covered}>
              {confirm}
            </SheetCovered.Provider>
          </div>
        ) : (
          attention && (
            <div className="hands-free-card">
              <SheetCovered.Provider value={covered}>
                {attention}
              </SheetCovered.Provider>
            </div>
          )
        )}
        {headset && <p className="hands-free-headset">{headset}</p>}
      </div>
      <footer className="hands-free-foot">
        {speaking ? (
          <button type="button" className="hands-free-quiet" onClick={onQuiet}>
            Tap anywhere: <b>Quiet</b>
          </button>
        ) : (
          <p className="hands-free-hint">
            Talk any time · each pause sends · ✕ stops
          </p>
        )}
      </footer>
    </div>
  );
  return typeof document !== "undefined" && document.body
    ? createPortal(sheet, document.body)
    : sheet;
}

/**
 * The hands-free sheet's request: one at a time, as the attention dock shows them (the most
 * urgent and then the longest waiting first), staying on screen until it goes (one that
 * arrives never swaps it out). Its buttons keep the 600 ms guard of every request card, a
 * tap counts only from a press that began once they were armed, and while a dialog lies over
 * the sheet they answer nothing (arming afresh once it closes). No number keys answer it.
 */
export function SheetAttention({
  items,
  threads,
  readOnly,
  onRespond,
  onDismiss,
  rpc,
  fail,
}: {
  items: Attention[];
  threads: Thread[];
  readOnly: boolean;
  onRespond: (
    item: Attention,
    answer: string,
    message?: string,
  ) => Promise<void>;
  onDismiss: (item: Attention) => Promise<void>;
  rpc: (method: string, params?: Json) => Promise<Json>;
  fail: (e: unknown) => void;
}) {
  const covered = useSheetCovered();
  const ordered = useMemo(() => dockOrder(items), [items]);
  const [shownId, setShownId] = useState<string>();
  const lastIndex = useRef(0);
  const index = dockIndex(ordered, shownId, lastIndex.current);
  lastIndex.current = index;
  const shown = ordered[index];
  if (shown && shown.attn_id !== shownId) setShownId(shown.attn_id);
  if (!shown) return null;
  return (
    <section className="hands-free-request" aria-label="Needs you">
      {ordered.length > 1 && (
        <p className="hands-free-count">
          {index + 1} of {ordered.length} waiting
        </p>
      )}
      <AttentionCard
        key={shown.attn_id + ":" + shown.revision}
        item={shown}
        thread={threads.find((t) => t.id === shown.thread)}
        readOnly={readOnly}
        onRespond={onRespond}
        onDismiss={onDismiss}
        rpc={rpc}
        fail={fail}
        obscured={covered}
        numberKeys={false}
      />
    </section>
  );
}

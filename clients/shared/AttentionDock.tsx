import {
  memo,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { ChevronLeft, ChevronRight, Maximize2, Minimize2 } from "lucide-react";
import { AttentionCard, typingTarget } from "./AttentionViews";
import { dockIndex, dockOrder } from "./crew";
import { scrollCue } from "./scrollCue";
import type { Attention, Json, Thread } from "./types";

/**
 * The attention dock, above the message box: every open request in the workspace (the
 * hub's and every thread's, not only the conversation shown), one at a time, the most
 * urgent and then the longest waiting first, with a "‹ 1 of N ›" stepper. The card is the
 * same one Needs you and the inspector show (AttentionCard), with its 600 ms guard and its
 * revision; here 1 and 2 also answer it while focus is outside a field. Expanded, it holds
 * `expandedView`: Needs you, every workspace's requests as cards. With nothing to show and
 * not expanded it draws nothing but its live region.
 */
export const AttentionDock = memo(function AttentionDock({
  items,
  threads,
  readOnly,
  onRespond,
  onDismiss,
  rpc,
  fail,
  expanded,
  setExpanded,
  expandedView,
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
  expanded: boolean;
  setExpanded: (expanded: boolean) => void;
  /** Rendered only while expanded. */
  expandedView?: () => ReactNode;
}) {
  const ordered = useMemo(() => dockOrder(items), [items]);
  const [shownId, setShownId] = useState<string>();
  const lastIndex = useRef(0);
  const index = dockIndex(ordered, shownId, lastIndex.current);
  lastIndex.current = index;
  const shown = ordered[index];
  const ids = useId();
  const count = ordered.length;
  // Said once the count settles, not as each request comes and goes in a burst.
  const [said, setSaid] = useState("");
  useEffect(() => {
    const timer = setTimeout(
      () =>
        setSaid(
          count
            ? `${count} ${count === 1 ? "request needs" : "requests need"} you`
            : "",
        ),
      400,
    );
    return () => clearTimeout(timer);
  }, [count]);
  const step = (delta: number) => {
    const next = ordered[index + delta];
    if (next) setShownId(next.attn_id);
  };
  const live = (
    <span className="visually-hidden" role="status">
      {said}
    </span>
  );
  if (!expanded && !shown) return live;
  const stepper = (
    <span className="attention-dock-controls">
      {count > 1 && !expanded && (
        <span
          className="attention-dock-stepper"
          role="group"
          aria-label="Requests in this workspace"
        >
          <button
            type="button"
            className="icon-button"
            aria-label="Previous request"
            title="Previous request (←)"
            disabled={index === 0}
            onClick={() => step(-1)}
          >
            <ChevronLeft size={15} aria-hidden="true" />
          </button>
          <span className="attention-dock-position">
            <b>{index + 1}</b> of {count}
          </span>
          <button
            type="button"
            className="icon-button"
            aria-label="Next request"
            title="Next request (→)"
            disabled={index === count - 1}
            onClick={() => step(1)}
          >
            <ChevronRight size={15} aria-hidden="true" />
          </button>
        </span>
      )}
      <button
        type="button"
        className="icon-button attention-dock-expand"
        aria-expanded={expanded}
        aria-controls={expanded ? `${ids}-all` : undefined}
        aria-label={expanded ? "Collapse Needs you" : "Show all requests"}
        title={
          expanded ? "Collapse Needs you (Esc)" : "Show all requests as cards"
        }
        onClick={() => setExpanded(!expanded)}
      >
        {expanded ? (
          <Minimize2 size={15} aria-hidden="true" />
        ) : (
          <Maximize2 size={15} aria-hidden="true" />
        )}
      </button>
    </span>
  );
  return (
    <section
      className={`attention-dock ${expanded ? "expanded" : ""}`}
      aria-label="Needs you"
      onKeyDown={(event) => {
        if (
          expanded ||
          event.altKey ||
          event.ctrlKey ||
          event.metaKey ||
          typingTarget(event.target) ||
          (event.key !== "ArrowLeft" && event.key !== "ArrowRight")
        )
          return;
        const next = ordered[index + (event.key === "ArrowLeft" ? -1 : 1)];
        if (!next) return;
        event.preventDefault();
        setShownId(next.attn_id);
      }}
    >
      {live}
      {expanded ? (
        <>
          {/* Needs you's own heading names it: the control floats at its top right. */}
          <div className="attention-dock-bar floating">{stepper}</div>
          <div className="attention-dock-all" id={`${ids}-all`}>
            {expandedView?.()}
          </div>
        </>
      ) : (
        <div className="attention-dock-item" ref={scrollCue}>
          {shown.loop_setup && (
            <div className="attention-dock-bar">{stepper}</div>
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
            globalKeys
            accessory={shown.loop_setup ? undefined : stepper}
          />
        </div>
      )}
    </section>
  );
});

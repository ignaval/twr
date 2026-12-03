import { memo } from "react";
import {
  AlertCircle,
  ArrowUpRight,
  CheckCircle2,
  Circle,
  GitBranch,
  Pin,
} from "lucide-react";
import { LoopChip, LoopEndedLine, ReviewLoopOffer } from "./LoopViews";
import { auditingWords, endedLately, requestLine } from "./loops";
import { threadStyle } from "./threadColor";
import type { Attention, Thread } from "./types";

export const statusIcon = (status: string) =>
  status === "running" || status === "background" ? (
    <span className="working-dot" />
  ) : status === "waiting" ? (
    <AlertCircle size={12} />
  ) : status === "done" ? (
    <CheckCircle2 size={12} />
  ) : (
    <Circle size={10} />
  );

/** Memoized, with stable `onSelect`/`onOpen` taking the thread's id and `items` shared
 * per thread: typing and streaming don't redraw every card. */
export const ThreadCard = memo(function ThreadCard({
  thread,
  items,
  selected,
  dived = false,
  pinned,
  onSelect,
  onOpen,
  onLoop,
  offer = false,
  large = false,
  listItem = false,
}: {
  thread: Thread;
  items: Attention[];
  selected: boolean;
  dived?: boolean;
  pinned: boolean;
  onSelect: (id: string) => void;
  onOpen: (id: string) => void;
  /** The loop chip's click: the sidebar's cards show the chip, and so do the grid's in a
   * narrow window (a phone), where the grid is the thread list. */
  onLoop?: (id: string) => void;
  /** Offer a Review loop on the thread's finished turn with changes (where the chip shows). */
  offer?: boolean;
  large?: boolean;
  listItem?: boolean;
}) {
  const card = (
    <ThreadCardButton
      thread={thread}
      items={items}
      selected={selected}
      dived={dived}
      pinned={pinned}
      onSelect={() => onSelect(thread.id)}
      onOpen={() => onOpen(thread.id)}
      onLoop={onLoop && (() => onLoop(thread.id))}
      large={large}
    />
  );
  const item = offer ? (
    <>
      {card}
      <ReviewLoopOffer thread={thread} className="thread-card-offer" />
    </>
  ) : (
    card
  );
  return listItem ? (
    <div role="listitem" className={`thread-item ${offer ? "has-offer" : ""}`}>
      {item}
    </div>
  ) : (
    item
  );
});
function ThreadCardButton({
  thread,
  items,
  selected,
  dived,
  pinned,
  onSelect,
  onOpen,
  onLoop,
  large,
}: {
  thread: Thread;
  items: Attention[];
  selected: boolean;
  dived: boolean;
  pinned: boolean;
  onSelect: () => void;
  onOpen: () => void;
  onLoop?: () => void;
  large: boolean;
}) {
  const git = thread.git || thread.git_snapshot;
  const report = thread.last_report;
  const mobile = document.documentElement.dataset.mobile === "true";
  return (
    <button
      className={`thread-card ${selected ? "selected" : ""} ${dived ? "dived" : ""} ${large ? "large" : ""}`}
      aria-current={dived ? "location" : undefined}
      aria-describedby={mobile && selected ? "twr-thread-open-hint" : undefined}
      style={threadStyle(thread.accent)}
      onClick={(event) => {
        // A click on the loop chip opens the inspector at the loop's progress.
        if (
          onLoop &&
          event.target instanceof Element &&
          event.target.closest(".loop-chip")
        )
          onLoop();
        else onSelect();
      }}
      onDoubleClick={mobile ? onOpen : undefined}
      onKeyDown={(e) => {
        if (e.key === "Enter" && selected) {
          e.preventDefault();
          onOpen();
        }
      }}
    >
      <div className="thread-card-title">
        <span className="thread-color-dot" aria-hidden="true" />
        <b>{thread.name}</b>
        {dived && (
          <ArrowUpRight
            size={13}
            className="dive-marker thread-ink"
            role="img"
            aria-label="Current destination"
          />
        )}
        {pinned && <Pin size={11} role="img" aria-label="Pinned" />}
        <span className="visually-hidden">, </span>
        <span className={`thread-status status-${thread.status}`}>
          {statusIcon(thread.status)}
          <span className="thread-status-label">
            {thread.status_label || thread.status}
          </span>
        </span>
      </div>

      {onLoop && thread.loop_line && (
        <>
          <span className="visually-hidden">. </span>
          <LoopChip thread={thread} />
        </>
      )}
      {onLoop && !thread.loop_line && endedLately(thread) && (
        <>
          <span className="visually-hidden">. </span>
          <LoopEndedLine thread={thread} />
        </>
      )}
      <span className="visually-hidden">. </span>
      {items[0] ? (
        <span className="thread-card-request">
          <AlertCircle size={12} />
          <span className="visually-hidden">Request: </span>
          {requestLine(items[0])}
        </span>
      ) : report && ["done", "idle", "parked"].includes(thread.status) ? (
        <span className="thread-card-summary">{report.summary}</span>
      ) : (
        <span className="thread-card-summary">
          {auditingWords(thread) ||
            thread.activity ||
            (thread.background_tasks &&
              Object.values(thread.background_tasks)
                .map((t: any) => t.description)
                .join(" · ")) ||
            thread.project ||
            "Ready for a task"}
        </span>
      )}
      <span className="visually-hidden">. </span>
      <span className="thread-card-runtime">
        {thread.runtime}
        {thread.box_name !== "local" ? " @" + thread.box_name : ""} ·{" "}
        {thread.model_actual || thread.model || "default model"}
        {git && (
          <>
            {" "}
            · <GitBranch size={11} />
            {git.branch || "detached"}
            {git.dirty_files ? " *" : ""}
            {git.ahead ? ` +${git.ahead}` : ""}
            {git.behind ? ` −${git.behind}` : ""}
          </>
        )}
      </span>
    </button>
  );
}

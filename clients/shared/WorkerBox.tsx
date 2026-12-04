// Workers as participants in the orchestrator's conversation: a worker's box (ThreadBox, and
// an orchestrator reply's `<thread>` section) opens its drawer (Inspector.tsx) with ⤢ or a
// click, and the latest box of each worker says what it is doing now. App provides what they
// need through a context, so the conversation (memoized) takes no new props: a status change
// redraws only the boxes' status lines, and their clocks tick on their own.
import {
  createContext,
  useContext,
  useEffect,
  useState,
  type MouseEvent,
} from "react";
import { Maximize2 } from "lucide-react";
import { crewState, elapsedWords, stateSince } from "./crew";
import { crewIcon } from "./threadStatus";
import type { Attention, Thread } from "./types";

export interface WorkerBoxes {
  /** Opens the worker's drawer beside the conversation; `from` gets focus back as it closes. */
  open(id: string, from?: HTMLElement | null): void;
  attentionFor(id: string): readonly Attention[];
  /** The workspace's threads, by id: a `<thread>` section names its thread by id. */
  thread(id: string): Thread | undefined;
}

export const WorkerBoxContext = createContext<WorkerBoxes | null>(null);

/** The workers whose latest box in the conversation is in the reply drawn under it (an
 * orchestrator reply's `<thread>` sections): its last section of each ends with their status. */
export const LatestBoxes = createContext<readonly string[]>([]);

/** A box's click opens the drawer, unless it was on a link or a control, or selected text. */
export function openFromBox(
  open: (id: string, from?: HTMLElement | null) => void,
  id: string,
) {
  return (event: MouseEvent) => {
    const target = event.target as Element | null;
    if (
      event.defaultPrevented ||
      target?.closest?.("a, button, summary, details, input, textarea, select")
    )
      return;
    if (String(window.getSelection?.() ?? "").trim()) return;
    // Focus comes back to the box's ⤢ as the drawer closes.
    open(
      id,
      (event.currentTarget as Element).querySelector<HTMLElement>(
        ":scope > .worker-open",
      ),
    );
  };
}

/** ⤢: the worker's drawer, beside the conversation. */
export function WorkerOpenButton({
  thread,
  open,
}: {
  thread: Thread;
  open: (id: string, from?: HTMLElement | null) => void;
}) {
  return (
    <button
      type="button"
      className="icon-button worker-open"
      data-thread={thread.id}
      aria-label={`Open ${thread.name} beside the conversation`}
      title={`Open ${thread.name} beside the conversation`}
      aria-controls="twr-inspector"
      onClick={(event) => {
        event.preventDefault();
        open(thread.id, event.currentTarget);
      }}
    >
      <Maximize2 size={13} aria-hidden="true" />
    </button>
  );
}

/** What a worker is doing and for how long, in the crew's words: "working · 4m",
 * "needs you: permission · now", "done · 12m ago". Its clock ticks on its own. */
export function WorkerStatus({
  thread,
  items,
  className = "",
}: {
  thread: Thread;
  items: readonly Attention[];
  className?: string;
}) {
  const state = crewState(thread, items);
  const since = stateSince(thread, state.kind);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 15_000);
    return () => clearInterval(timer);
  }, []);
  const age = elapsedWords(Math.max(0, now - since));
  const rest = ["done", "idle", "failed", "parked"].includes(state.kind);
  return (
    <span
      className={`worker-status crew-${state.kind} ${className}`}
      title={state.label}
    >
      <span className="crew-icon" aria-hidden="true">
        {crewIcon(state)}
      </span>
      <span className="worker-status-words">{state.short}</span>
      <span aria-hidden="true">·</span>
      <time dateTime={new Date(since).toISOString()}>
        {rest && age !== "now" ? `${age} ago` : age}
      </time>
    </span>
  );
}

/** The latest box of a worker: its live status, under what it says. */
export function WorkerBoxStatus({ thread }: { thread: Thread }) {
  const boxes = useContext(WorkerBoxContext);
  if (!boxes) return null;
  // The workspace's view of it now, not the one the box was drawn with.
  const current = boxes.thread(thread.id) || thread;
  return (
    <footer className="worker-box-status">
      <WorkerStatus thread={current} items={boxes.attentionFor(thread.id)} />
    </footer>
  );
}

/** An orchestrator reply's `<thread>` section (ThreadMessage.tsx): opens with ⤢ or a click
 * when it names a thread of the workspace, and, as the worker's latest box in the
 * conversation (its reply's last section of it), ends with what the worker does now. */
export function ThreadSection({
  thread: id,
  last = false,
  className,
  style,
  "aria-label": label,
  children,
}: {
  thread?: string;
  /** The reply's last section of this thread. */
  last?: boolean;
  className?: string;
  style?: React.CSSProperties;
  "aria-label"?: string;
  children?: React.ReactNode;
}) {
  const boxes = useContext(WorkerBoxContext);
  const latest = useContext(LatestBoxes);
  const thread = id ? boxes?.thread(id) : undefined;
  const live = !!thread && last && latest.includes(thread.id);
  return (
    <section
      className={className}
      style={style}
      aria-label={label}
      onClick={boxes && thread ? openFromBox(boxes.open, thread.id) : undefined}
      data-opens={boxes && thread ? "drawer" : undefined}
    >
      {boxes && thread && (
        <WorkerOpenButton thread={thread} open={boxes.open} />
      )}
      {children}
      {live && <WorkerBoxStatus thread={thread} />}
    </section>
  );
}

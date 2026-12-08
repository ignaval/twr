import { memo, useMemo } from "react";
import { crewOrder, type CrewEntry } from "./crew";
import { threadStyle } from "./threadColor";
import { crewIcon } from "./threadStatus";
import type { Attention, Thread } from "./types";

/**
 * The crew: a chip per worker thread of the workspace (never the orchestrator), each with
 * its colour, name and state in a few words (crew.ts), the ones waiting on you first, then
 * working, then failed, then the rest; idle and long-finished threads fold into a `+N`
 * chip that opens the thread list (`onMore`). A row under the header that scrolls sideways,
 * or (`rail`, Settings › Layout & text) a narrow column at the left.
 *
 * A chip's click is `onOpen` with the thread's id: App keeps what that opens in one place.
 * Its double click is `onTalk`: the thread's whole conversation, as the drawer's "Talk to
 * this thread" opens it. Memoized: `attentionFor`, `onOpen` and `onTalk` are stable while
 * nothing they read changes.
 */
export const CrewStrip = memo(function CrewStrip({
  workers,
  attentionFor,
  selected,
  destination,
  onOpen,
  onTalk,
  onMore,
  rail = false,
}: {
  workers: Thread[];
  attentionFor: (id: string) => Attention[];
  /** The thread whose details are open. */
  selected?: string;
  /** The thread whose conversation is open. */
  destination?: string;
  onOpen: (id: string) => void;
  /** Opens the thread full screen, to talk to it. */
  onTalk: (id: string) => void;
  onMore: () => void;
  rail?: boolean;
}) {
  const { shown, folded } = useMemo(
    () => crewOrder(workers, attentionFor),
    [workers, attentionFor],
  );
  if (!workers.length) return null;
  const foldedWords =
    folded.length === 1
      ? `1 more thread, ${folded[0].state.kind}`
      : `${folded.length} more threads, idle or finished`;
  return (
    <nav
      className={rail ? "crew crew-rail" : "crew"}
      aria-label="Crew"
      data-count={shown.length}
    >
      <span className="crew-label" aria-hidden="true">
        Crew
      </span>
      <ul className="crew-chips">
        {shown.map((entry) => (
          <li key={entry.thread.id}>
            <CrewChip
              entry={entry}
              selected={selected === entry.thread.id}
              current={destination === entry.thread.id}
              onOpen={onOpen}
              onTalk={onTalk}
            />
          </li>
        ))}
        {folded.length > 0 && (
          <li>
            <button
              type="button"
              className="crew-chip crew-more"
              aria-label={`${foldedWords}: show the thread list`}
              aria-haspopup="dialog"
              aria-controls="twr-sidebar"
              title={folded.map((entry) => entry.state.label).join("\n")}
              onClick={onMore}
            >
              +{folded.length}
              <span className="crew-state">
                {folded.every((entry) => entry.state.kind === "idle")
                  ? "idle"
                  : "more"}
              </span>
            </button>
          </li>
        )}
      </ul>
    </nav>
  );
});

function CrewChip({
  entry: { thread, state },
  selected,
  current,
  onOpen,
  onTalk,
}: {
  entry: CrewEntry;
  selected: boolean;
  current: boolean;
  onOpen: (id: string) => void;
  onTalk: (id: string) => void;
}) {
  return (
    <button
      type="button"
      className={`crew-chip crew-${state.kind} ${selected ? "selected" : ""} ${current ? "current" : ""}`}
      data-thread={thread.id}
      style={threadStyle(thread.accent)}
      aria-label={state.label}
      aria-expanded={selected}
      aria-controls={selected ? "twr-inspector" : undefined}
      aria-current={current ? "location" : undefined}
      title={state.label}
      onClick={(event) => {
        // A double click's second click: its first opened the drawer, and the double
        // click (below) takes it from there, so the drawer isn't toggled shut and open again.
        if (event.detail > 1) return;
        onOpen(thread.id);
      }}
      onDoubleClick={(event) => {
        // The drawer its first click opened took focus, and closes now: it stays here.
        event.currentTarget.focus({ preventScroll: true });
        onTalk(thread.id);
      }}
    >
      <span className="thread-color-dot" aria-hidden="true" />
      <span className="crew-name thread-ink">{thread.name}</span>
      <span className="crew-state">
        <span className="crew-icon" aria-hidden="true">
          {crewIcon(state)}
        </span>
        <span className="crew-words">{state.short}</span>
      </span>
    </button>
  );
}

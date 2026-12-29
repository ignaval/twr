import { Filter } from "lucide-react";
import type { Setter } from "./appHelpers";
import { offersReview } from "./loops";
import { ThreadCard } from "./ThreadCard";
import type { Attention, Thread, ViewState } from "./types";
import { Empty } from "./ui";

/** The Threads page: every worker's card, with the focus and parked filters. */
export function ThreadGrid({
  focus,
  setFocus,
  parked,
  setParked,
  visible,
  attentionFor,
  destination,
  selected,
  pins,
  selectThread,
  openThread,
  narrow,
  showLoop,
  offerReview,
  view,
}: {
  focus: boolean;
  setFocus: Setter<boolean>;
  parked: boolean;
  setParked: Setter<boolean>;
  visible: Thread[];
  attentionFor: (id: string) => Attention[];
  destination?: string;
  selected?: string;
  pins: string[];
  selectThread: (id: string) => void;
  openThread: (id: string) => void;
  narrow: boolean;
  showLoop: (id: string) => void;
  offerReview: boolean;
  view: ViewState;
}) {
  return (
    <div className="manager">
      <header className="section-heading">
        <div>
          <span className="eyebrow">This workspace</span>
          <h1>Threads</h1>
          <p>Live work, clear outcomes, and the things waiting on you.</p>
        </div>
      </header>
      <div className="manager-actions" role="group" aria-label="Thread filters">
        <button
          className={focus ? "active" : ""}
          aria-pressed={focus}
          onClick={() => setFocus((v) => !v)}
        >
          <Filter size={14} />
          Focus {focus ? "on" : "off"}
        </button>
        <button aria-pressed={parked} onClick={() => setParked((v) => !v)}>
          {parked ? "Hide" : "Show"} parked
        </button>
      </div>
      <div className="thread-grid" role="list" aria-label="Threads">
        {visible.map((t) => (
          <ThreadCard
            listItem
            key={t.id}
            thread={t}
            items={attentionFor(t.id)}
            dived={destination === t.id}
            selected={selected === t.id}
            pinned={pins.includes(t.id)}
            onSelect={selectThread}
            onOpen={openThread}
            // A narrow window (a phone) has no sidebar list beside the grid: the
            // grid is where its cards are, so they carry the loop chip and offer.
            onLoop={narrow ? showLoop : undefined}
            offer={narrow && offersReview(t, offerReview, view.attention)}
            large
          />
        ))}
      </div>
      {!visible.length && (
        <Empty
          title="A little room for parallel work"
          description="Start a thread on a repository, or ask your orchestrator to split up the work."
        />
      )}
    </div>
  );
}

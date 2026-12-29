import {
  AlertTriangle,
  CheckCircle2,
  CircleSlash,
  GitMerge,
} from "lucide-react";
import { landedCounts, requestEnding, type Outcome } from "./activity";
import { ThreadName } from "./ActivityFold";
import { aboutThread } from "./ThreadMessage";
import { messageTime } from "./transcript";
import type { HubRequest, RequestFact, Thread } from "./types";
import { Markdown } from "./ui";
import "./feed.css";

/** A list shows this many lines before the rest fold. */
const LINES = 5;

interface Folds {
  /** Whether a part of the card is unfolded, and the change of it: the conversation keeps
   * both, so a card scrolled away and back is as it was left. */
  isOpen: (part: string) => boolean;
  setOpen: (part: string, open: boolean) => void;
}

/** What finished, in the orchestrator's conversation: a thread's branch landed, in a line,
 * or a request closed, with what changed, what was checked, what is still open and what the
 * hub found of each thread. */
export function OutcomeCard({
  outcome,
  ts,
  threads,
  ...folds
}: {
  outcome: Outcome;
  ts: string;
  threads: Thread[];
} & Folds) {
  const time = (
    <time dateTime={ts} title={new Date(ts).toLocaleString()}>
      {messageTime(ts)}
    </time>
  );
  if (outcome.kind === "landed")
    return (
      <div className="outcome-card outcome-landed">
        <div className="outcome-head">
          <GitMerge size={15} aria-hidden="true" />
          <span className="outcome-title">
            <ThreadName
              thread={aboutThread(threads, outcome.thread)}
              name={outcome.name}
            />{" "}
            landed on <b>{outcome.base}</b>
          </span>
          <span className="outcome-counts">
            {landedCounts(outcome).join(" · ")}
          </span>
          {outcome.commit && (
            <code title={outcome.commit}>{outcome.commit.slice(0, 7)}</code>
          )}
          {time}
        </div>
      </div>
    );
  const { request } = outcome;
  return (
    <div className="outcome-card outcome-request" data-state={request.state}>
      <div className="outcome-head">
        {request.state === "done" ? (
          <CheckCircle2 size={15} aria-hidden="true" />
        ) : request.state === "open_points" ? (
          <AlertTriangle size={15} aria-hidden="true" />
        ) : (
          <CircleSlash size={15} aria-hidden="true" />
        )}
        <b className="outcome-title">{request.title}</b>
        <span className="outcome-state">{requestEnding(request.state)}</span>
        {time}
      </div>
      <RequestReport request={request} threads={threads} {...folds} />
    </div>
  );
}

/** What a closed request says of itself, under its title. */
function RequestReport({
  request,
  threads,
  ...folds
}: { request: HubRequest; threads: Thread[] } & Folds) {
  const facts = request.facts || [];
  return (
    <>
      {request.summary && <Markdown text={request.summary} />}
      <Lines name="Changed" lines={request.changed} {...folds} />
      <Lines name="Checked" lines={request.checked} {...folds} />
      <Lines name="Still open" lines={request.open} warning {...folds} />
      {facts.length > 0 && (
        <ul className="outcome-facts" aria-label="Threads">
          {facts.map((fact) => (
            <Fact key={fact.thread} fact={fact} threads={threads} />
          ))}
        </ul>
      )}
    </>
  );
}

const FACT_STATE: Record<RequestFact["state"], string> = {
  landed: "landed",
  committed: "committed, not landed",
  uncommitted: "uncommitted changes",
  no_changes: "no changes",
  unknown: "state unknown",
};

function Fact({ fact, threads }: { fact: RequestFact; threads: Thread[] }) {
  const risks = fact.open_risks || [];
  return (
    <li data-state={fact.state}>
      <span className="outcome-fact">
        <ThreadName
          thread={aboutThread(threads, fact.thread)}
          name={fact.name}
        />
        <span>{fact.detail || FACT_STATE[fact.state] || fact.state}</span>
        <span className="muted">
          {fact.review ? `review: ${fact.review}` : "not reviewed"}
        </span>
      </span>
      {risks.map((risk, i) => (
        <span className="outcome-risk" key={i}>
          <AlertTriangle size={12} aria-hidden="true" />
          <span>
            <span className="visually-hidden">Open risk: </span>
            {risk}
          </span>
        </span>
      ))}
    </li>
  );
}

function Lines({
  name,
  lines = [],
  warning = false,
  isOpen,
  setOpen,
}: { name: string; lines?: string[]; warning?: boolean } & Folds) {
  if (!lines.length) return null;
  // One line over is shown: "1 more" would take its place.
  const folds = lines.length > LINES + 1;
  const open = isOpen(name);
  const shown = folds && !open ? lines.slice(0, LINES) : lines;
  return (
    <section
      className={`outcome-lines ${warning ? "warning" : ""}`}
      aria-label={name}
    >
      <h4>{name}</h4>
      <ul>
        {shown.map((line, i) => (
          <li key={i}>
            <Markdown text={line} />
          </li>
        ))}
      </ul>
      {folds && (
        <button
          type="button"
          className="outcome-more"
          aria-expanded={open}
          onClick={() => setOpen(name, !open)}
        >
          {open ? "Show fewer" : `and ${lines.length - LINES} more`}
        </button>
      )}
    </section>
  );
}

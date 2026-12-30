import { useState } from "react";
import {
  AlertTriangle,
  ArrowRight,
  GitMerge,
  MessageSquare,
} from "lucide-react";
import { LAND_COMMITS, landCounts, landTitle, type LandRefusal } from "./land";
import type { LandBrief, LandItem } from "./types";
import { Dialog } from "./ui";
import "./feed.css";

/** A land card in short: its question, and per thread what the merge brings to which branch
 * and what its last review left open; the hub's whole summary behind Details. */
export function LandBriefView({
  brief,
  summary,
  id,
}: {
  brief: LandBrief;
  summary: string;
  id: string;
}) {
  return (
    <>
      <div className="land-brief" id={id}>
        <p className="land-title">{landTitle(brief)}</p>
        {brief.threads.map((item) => (
          <LandThread
            key={item.thread || item.name}
            item={item}
            named={brief.threads.length > 1}
          />
        ))}
      </div>
      <details className="delete-details">
        <summary>Details</summary>
        <pre className="attention-summary">{summary}</pre>
      </details>
    </>
  );
}

function LandThread({ item, named }: { item: LandItem; named: boolean }) {
  const [open, setOpen] = useState(false);
  const commits = item.commits || [];
  // One line over is shown: "and 1 more" would take its place.
  const folds = commits.length > LAND_COMMITS + 1;
  const shown = folds && !open ? commits.slice(0, LAND_COMMITS) : commits;
  /** What the card does not carry: the hub lists the newest 20. */
  const unlisted = Math.max(0, item.commit_count - commits.length);
  const risks = item.open_risks || [];
  return (
    <section className="land-thread" aria-label={item.name}>
      <p className="land-merge">
        {named && <b>{item.name}</b>}
        <code>{item.branch}</code>
        <ArrowRight size={12} aria-hidden="true" />
        <span className="visually-hidden"> into </span>
        <code>{item.base}</code>
        <span className="land-counts">
          {landCounts(item).join(", ")}
          {item.insertions != null && (
            <span className="land-added">
              {" +" + item.insertions}
              <span className="visually-hidden"> lines added</span>
            </span>
          )}
          {item.deletions != null && (
            <span className="land-removed">
              {" −" + item.deletions}
              <span className="visually-hidden"> lines removed</span>
            </span>
          )}
        </span>
      </p>
      {/* Before the commits: a card that scrolls shows them first. */}
      {risks.map((risk, i) => (
        <p className="outcome-risk" key={i}>
          <AlertTriangle size={12} aria-hidden="true" />
          <span>
            <span className="visually-hidden">Open risk: </span>
            {risk}
          </span>
        </p>
      ))}
      {shown.length > 0 && (
        <ul className="land-commits" aria-label="Commits, newest first">
          {shown.map((commit, i) => (
            <li key={commit.id || i} title={commit.id}>
              {commit.subject}
            </li>
          ))}
        </ul>
      )}
      {folds ? (
        <button
          type="button"
          className="outcome-more"
          aria-expanded={open}
          onClick={() => setOpen((value) => !value)}
        >
          {open ? "Show fewer" : `and ${item.commit_count - LAND_COMMITS} more`}
        </button>
      ) : null}
      {unlisted > 0 && (open || !folds) && (
        <p className="land-unlisted">
          {commits.length ? `and ${unlisted} older` : `${unlisted} commits`}
        </p>
      )}
    </section>
  );
}

/** That a thread's work is on its base: in its card where a Review loop would be offered. */
export function LandedLine({ base }: { base: string }) {
  return (
    <span className="landed-line">
      <GitMerge size={12} aria-hidden="true" />
      landed on {base}
    </span>
  );
}

/** Threads the hub would not land (`thread.land`), or did not once Land was answered: its
 * sentence for each, and a button that puts it in that thread's message box as a draft. */
export function LandRefusedDialog({
  refused,
  onSend,
  onClose,
}: {
  refused: LandRefusal[];
  /** Puts the sentence in the thread's message box; nothing is sent. */
  onSend: (refusal: LandRefusal) => void;
  onClose: () => void;
}) {
  return (
    <Dialog
      title={
        refused.length === 1
          ? `${refused[0].name} did not land`
          : `${refused.length} threads did not land`
      }
      onClose={onClose}
    >
      <div className="land-refused">
        {refused.map((refusal) => (
          <section key={refusal.thread} aria-label={refusal.name}>
            <p>
              {refused.length > 1 && <b>{refusal.name}: </b>}
              {refusal.why}
            </p>
            <button type="button" onClick={() => onSend(refusal)}>
              <MessageSquare size={14} aria-hidden="true" />
              {refused.length > 1
                ? `Send to ${refusal.name}`
                : "Send to thread"}
            </button>
          </section>
        ))}
      </div>
      <footer className="dialog-footer">
        <span className="muted">
          It goes into the thread's message box, for you to send.
        </span>
        <div>
          <button type="button" onClick={onClose}>
            Close
          </button>
        </div>
      </footer>
    </Dialog>
  );
}

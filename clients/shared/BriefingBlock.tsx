// A briefing in the orchestrator's conversation (docs/voice.md#briefings): "Catch me up" or
// "What needs me?", answered by the hub and kept for this session only. One row per worker,
// each with its state in an icon and a word, tappable to open that worker's drawer (a phone's
// peek); the row being read aloud is marked. Its own heading says what is being read, with
// Skip, Repeat and Quiet while it is, and Read aloud again after.
import {
  AlertCircle,
  CheckCircle2,
  CircleDashed,
  Loader,
  Moon,
  Newspaper,
  Play,
  Repeat2,
  SkipForward,
  Square,
  Volume2,
  XCircle,
} from "lucide-react";
import { createContext, useContext, type ReactNode } from "react";
import {
  briefingAsk,
  briefingStateWords,
  lineWords,
  type LocalBriefing,
} from "./briefing";
import { threadStyle } from "./threadColor";
import { messageTime } from "./transcript";
import type { OwnVoiceState } from "./ownVoice";
import type { BriefingState, Thread } from "./types";
import { Spinner } from "./ui";

const stateIcons: Record<BriefingState, ReactNode> = {
  waiting: <AlertCircle size={13} aria-hidden="true" />,
  working: <Loader size={13} aria-hidden="true" />,
  failed: <XCircle size={13} aria-hidden="true" />,
  finished: <CheckCircle2 size={13} aria-hidden="true" />,
  idle: <Moon size={13} aria-hidden="true" />,
};

/** What is being read of this briefing now: the line (`-1`: the summary), or none. */
export interface BriefingReading {
  line?: number;
  paused?: boolean;
  /** How far it is: "2 of 5", counting the summary as one. */
  at: number;
  of: number;
}

export function BriefingBlock({
  item,
  threads,
  reading,
  canRead,
  onOpenThread,
  onRead,
  onControl,
}: {
  item: LocalBriefing;
  threads: readonly Thread[];
  /** It is being read aloud now. */
  reading?: BriefingReading;
  /** This device can say it (else it is only shown). */
  canRead: boolean;
  onOpenThread(thread: string): void;
  /** Reads it aloud again from the start. */
  onRead(): void;
  onControl(control: "quiet" | "skip" | "repeat"): void;
}) {
  const briefing = item.briefing;
  const ask = briefingAsk[item.kind];
  const count = briefing
    ? briefing.lines.reduce(
        (n, line) => n + (line.thread ? 1 : (line.count ?? 0)),
        0,
      )
    : 0;
  return (
    <section
      className="briefing-block"
      aria-label={`Briefing: ${ask}`}
      data-reading={reading ? "true" : undefined}
    >
      <header className="briefing-head">
        <span className="briefing-tag">
          <Newspaper size={12} aria-hidden="true" /> Briefing
        </span>
        <span className="briefing-meta">
          {ask} · <time dateTime={item.at}>{messageTime(item.at)}</time>
          {briefing && ` · ${count} ${count === 1 ? "thread" : "threads"}`}
        </span>
        <span className="briefing-grow" />
        {reading ? (
          <span className="briefing-controls">
            <span className="briefing-progress" aria-live="off">
              <Volume2 size={12} aria-hidden="true" />
              {reading.paused ? "paused" : "reading"} {reading.at} of{" "}
              {reading.of}
            </span>
            <button
              type="button"
              className="icon-button"
              aria-label="Skip to the next line"
              title="Skip (say “skip”)"
              onClick={() => onControl("skip")}
            >
              <SkipForward size={14} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="icon-button"
              aria-label="Repeat this line"
              title="Repeat (say “repeat”)"
              onClick={() => onControl("repeat")}
            >
              <Repeat2 size={14} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="icon-button"
              aria-label="Quiet: stop reading the briefing"
              title="Quiet (say “stop”)"
              onClick={() => onControl("quiet")}
            >
              <Square size={14} aria-hidden="true" />
            </button>
          </span>
        ) : (
          briefing &&
          canRead && (
            <button
              type="button"
              className="icon-button"
              aria-label="Read the briefing aloud"
              title="Read it aloud again"
              onClick={onRead}
            >
              <Play size={14} aria-hidden="true" />
            </button>
          )
        )}
      </header>
      {!briefing && !item.error && (
        <p className="briefing-summary briefing-wait">
          <Spinner /> Asking the hub…
        </p>
      )}
      {item.error && (
        <p className="briefing-summary error-text" role="alert">
          No briefing: {item.error}
        </p>
      )}
      {briefing && (
        <>
          <p
            className={`briefing-summary ${reading?.line === -1 ? "reading" : ""}`}
            aria-current={reading?.line === -1 ? "true" : undefined}
          >
            {briefing.summary}
          </p>
          {briefing.lines.length > 0 && (
            <ul className="briefing-lines">
              {briefing.lines.map((line, i) => {
                const thread = line.thread
                  ? threads.find((t) => t.id === line.thread)
                  : undefined;
                const name =
                  thread?.name ||
                  line.thread_name ||
                  (line.thread
                    ? "a worker"
                    : `+${line.count ?? (/\d+/.exec(line.text)?.[0] || "")} more`);
                const current = reading?.line === i;
                const body = (
                  <>
                    <span
                      className={`briefing-name ${thread ? "thread-ink" : ""}`}
                      style={thread ? threadStyle(thread.accent) : undefined}
                    >
                      {name}
                    </span>
                    <span className={`briefing-state state-${line.state}`}>
                      {stateIcons[line.state]}
                      {briefingStateWords[line.state]}
                    </span>
                    {line.thread && (
                      <span className="briefing-text">{lineWords(line)}</span>
                    )}
                  </>
                );
                return (
                  <li
                    key={(line.thread || "idle") + ":" + i}
                    className={`briefing-row ${current ? "reading" : ""} ${line.thread ? "" : "folded"}`}
                    aria-current={current ? "true" : undefined}
                  >
                    {line.thread ? (
                      <button
                        type="button"
                        className="briefing-open"
                        title={`Open ${name}`}
                        onClick={() => onOpenThread(line.thread!)}
                      >
                        {body}
                      </button>
                    ) : (
                      <span className="briefing-open">{body}</span>
                    )}
                  </li>
                );
              })}
            </ul>
          )}
          {!briefing.lines.length && (
            <p className="briefing-empty">
              <CircleDashed size={13} aria-hidden="true" /> No workers yet.
            </p>
          )}
        </>
      )}
    </section>
  );
}

/** What a briefing in the conversation needs that changes often (the threads, what this
 * device reads): given by App around the conversation, so that it redraws the briefings
 * alone, never the whole (memoized) conversation. */
export interface BriefingEnv {
  threads: readonly Thread[];
  own: OwnVoiceState;
  canRead: boolean;
  onOpenThread(thread: string): void;
  onRead(item: LocalBriefing): void;
  onControl(control: "quiet" | "skip" | "repeat"): void;
}
export const BriefingContext = createContext<BriefingEnv | undefined>(
  undefined,
);

/** A briefing as the conversation shows it, with what this device reads of it now. */
export function LiveBriefing({ item }: { item: LocalBriefing }) {
  const env = useContext(BriefingContext);
  if (!env) return null;
  const { own } = env;
  const mine =
    own.kind === "briefing" &&
    own.id === item.id &&
    (own.playing || own.paused);
  return (
    <BriefingBlock
      item={item}
      threads={env.threads}
      canRead={env.canRead}
      reading={
        mine
          ? {
              line: (own.index ?? 0) - 1,
              paused: own.paused,
              at: (own.index ?? 0) + 1,
              of: own.count ?? 1,
            }
          : undefined
      }
      onOpenThread={env.onOpenThread}
      onRead={() => env.onRead(item)}
      onControl={env.onControl}
    />
  );
}

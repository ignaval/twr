import { useContext, type ReactNode } from "react";
import { activitySummaries, activityWords } from "./activity";
import type { Summary } from "./assistance";
import { plainText } from "./plainText";
import { threadStyle } from "./threadColor";
import { aboutThread } from "./ThreadMessage";
import { messageTime, type Block } from "./transcript";
import type { Thread } from "./types";
import { Markdown } from "./ui";
import { WorkerBoxContext } from "./WorkerBox";
import "./feed.css";

/** A thread's name in its colour; a button that opens its drawer where there is one. */
export function ThreadName({
  thread,
  name,
}: {
  thread?: Thread;
  /** Its name when the thread is gone (or not known here). */
  name?: string;
}) {
  const boxes = useContext(WorkerBoxContext);
  const words = thread?.name || name;
  if (!words) return null;
  if (!thread || !boxes) return <b className="feed-thread">{words}</b>;
  return (
    <button
      type="button"
      className="feed-thread thread-ink"
      style={threadStyle(thread.accent)}
      title={`Open ${words} beside the conversation`}
      aria-controls="twr-inspector"
      onClick={(event) => boxes.open(thread.id, event.currentTarget)}
    >
      {words}
    </button>
  );
}

/** One quiet line that opens to what it stands for. Open or not is the conversation's to
 * keep: a row scrolled out of the virtual list comes back as it was. */
export function QuietFold({
  words,
  ts,
  open,
  onOpenChange,
  className = "",
  children,
}: {
  words: string;
  ts: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  className?: string;
  /** Drawn only while open. */
  children: () => ReactNode;
}) {
  return (
    <details
      className={`quiet-fold ${className}`}
      open={open}
      onToggle={(event) => onOpenChange(event.currentTarget.open)}
    >
      <summary>
        <span className="quiet-fold-words">{words}</span>
        <time dateTime={ts} title={new Date(ts).toLocaleString()}>
          {messageTime(ts)}
        </time>
      </summary>
      {open && children()}
    </details>
  );
}

/** What follows the thread's name in an update that starts with it, as the hub's own do
 * ("api started: …", "api's request answered"): the name is said once. Undefined when it
 * doesn't, or when what follows has more than one line. */
function afterName(text: string, name: string) {
  if (!text.startsWith(name) || text.includes("\n")) return undefined;
  const rest = text.slice(name.length);
  return /^['’ :]/.test(rest)
    ? (rest.startsWith(" ") ? " " : "") + plainText(rest)
    : undefined;
}

/** A run of activity (activity.ts): how many updates and about which threads, and, open,
 * each update with its time and thread, under the threads' small-model summaries. */
export function ActivityFold({
  block,
  threads,
  summaries,
  conversation,
  open,
  onOpenChange,
}: {
  block: Block;
  threads: Thread[];
  summaries: Summary[];
  /** The conversation's thread (a summary covers updates of one conversation). */
  conversation?: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const lines = block.children || [];
  const named = (id: string | undefined) => aboutThread(threads, id);
  return (
    <QuietFold
      className="activity-fold"
      words={activityWords(lines, (id) => named(id)?.name)}
      ts={block.ts}
      open={open}
      onOpenChange={onOpenChange}
    >
      {() => (
        <>
          {activitySummaries(lines, summaries, conversation).map(
            ({ thread, summary }) => (
              <div className="activity-summary" key={thread}>
                <ThreadName thread={named(thread)} />
                <Markdown text={summary} />
              </div>
            ),
          )}
          <ul className="activity-lines">
            {lines.map((line) => {
              const thread = named(line.about);
              const rest = thread && afterName(line.text, thread.name);
              return (
                <li key={line.id}>
                  <time dateTime={line.ts}>{messageTime(line.ts)}</time>
                  {rest === undefined ? (
                    <>
                      <ThreadName thread={thread} />
                      <Markdown text={line.text} />
                    </>
                  ) : (
                    <p className="activity-line">
                      <ThreadName thread={thread} />
                      {rest}
                    </p>
                  )}
                </li>
              );
            })}
          </ul>
        </>
      )}
    </QuietFold>
  );
}

import { useEffect, useId, useState } from "react";
import { ChevronDown, ListChecks, XCircle } from "lucide-react";
import { ActionsMenu } from "./ActionsMenu";
import type { OpenRequest, RequestThread } from "./requests";
import { threadStyle } from "./threadColor";
import { statusIcon } from "./threadStatus";
import "./feed.css";

const statusWords = (thread: RequestThread) =>
  thread.thread?.status_label || thread.status;

/** What the user asked for and is still open, above the orchestrator's conversation: each
 * request's title with its threads' statuses. Pressing one shows its threads, each a button
 * that opens it, and a menu that drops the request. Nothing without an open request. */
export function RequestStrip({
  requests,
  openThread,
  onDrop,
}: {
  requests: OpenRequest[];
  openThread: (id: string, from: HTMLElement) => void;
  /** Asks, then drops it; absent where this device may not. */
  onDrop?: (request: OpenRequest) => void;
}) {
  const [shown, setShown] = useState<string>();
  const panel = useId();
  const current = requests.find((request) => request.id === shown);
  // Closed (or dropped) while shown: a request opened later is not shown in its place.
  useEffect(() => {
    if (shown && !current) setShown(undefined);
  }, [shown, current]);
  if (!requests.length) return null;
  return (
    <section className="request-strip" aria-label="Open requests">
      <ul className="request-list">
        {requests.map((request) => {
          const open = request === current;
          return (
            <li key={request.id}>
              <button
                type="button"
                className="request-chip"
                aria-expanded={open}
                aria-controls={open ? panel : undefined}
                title={request.title}
                onClick={() => setShown(open ? undefined : request.id)}
              >
                <ListChecks size={14} aria-hidden="true" />
                <span className="request-title">{request.title}</span>
                <span className="request-dots" aria-hidden="true">
                  {request.threads.map((thread) => (
                    <span
                      key={thread.id}
                      className={`request-dot status-${thread.status}`}
                      title={`${thread.name}: ${statusWords(thread)}`}
                    >
                      {statusIcon(thread.status)}
                    </span>
                  ))}
                </span>
                <span className="visually-hidden">
                  {", "}
                  {request.threads.length
                    ? request.threads
                        .map((t) => `${t.name} ${statusWords(t)}`)
                        .join(", ")
                    : "no threads yet"}
                </span>
                <ChevronDown
                  className="request-chevron"
                  size={13}
                  aria-hidden="true"
                />
              </button>
            </li>
          );
        })}
      </ul>
      {current && (
        <div
          className="request-panel"
          id={panel}
          role="group"
          aria-label={current.title}
        >
          <ul className="request-threads">
            {current.threads.map((thread) => (
              <li key={thread.id}>
                <button
                  type="button"
                  className="request-thread"
                  style={threadStyle(thread.thread?.accent)}
                  disabled={!thread.thread}
                  onClick={(event) =>
                    openThread(thread.id, event.currentTarget)
                  }
                >
                  <span className="thread-color-dot" aria-hidden="true" />
                  <span className="thread-ink">{thread.name}</span>
                  <span className={`thread-status status-${thread.status}`}>
                    {statusIcon(thread.status)}
                    {thread.thread ? statusWords(thread) : "removed"}
                  </span>
                </button>
              </li>
            ))}
            {!current.threads.length && (
              <li className="muted">No thread works on it yet.</li>
            )}
          </ul>
          {onDrop && (
            <ActionsMenu
              className="request-menu"
              label={`Actions for the request ${current.title}`}
              items={[
                {
                  key: "drop",
                  label: "Drop request…",
                  icon: <XCircle size={16} aria-hidden="true" />,
                  dialog: true,
                  danger: true,
                  onSelect: () => onDrop(current),
                },
              ]}
            />
          )}
        </div>
      )}
    </section>
  );
}

import {
  useEffect,
  useId,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import { AlertCircle, Check } from "lucide-react";
import { DeleteBriefView } from "./DeleteBrief";
import { NeedsYouInbox } from "./InboxSearch";
import { LoopSetupCard } from "./LoopViews";
import type { Section } from "./Managers";
import type { OfflineJournal } from "./offline";
import { mayAnswer } from "./arming";
import { approvalShortcut, canRespond } from "./attention";
import { attentionKindLabel } from "./connectivity";
import { errorMessage } from "./errors";
import { Markdown, Spinner } from "./ui";
import { useArming } from "./useArming";
import type { Permitted, Rpc, Setter } from "./appHelpers";
import type { Attention, InboxSource, Json, Thread, ViewState } from "./types";

type Respond = (
  item: Attention,
  answer: string,
  message?: string,
) => Promise<void>;
type Dismiss = (item: Attention) => Promise<void>;

/** Needs you: every workspace's requests, this one's live (or as last saved, offline). The
 * attention dock's expanded view (AttentionDock.tsx), and a phone's Needs you tab. */
export function NeedsYouView({
  hostId,
  connected,
  hasLiveSnapshot,
  journal,
  workspace,
  inboxSources,
  info,
  view,
  inboxRefreshing,
  refreshInboxSources,
  connect,
  setSection,
  permitted,
  respond,
  dismissAttention,
  rpc,
  fail,
}: {
  hostId: string;
  connected: boolean;
  hasLiveSnapshot: RefObject<boolean>;
  journal?: OfflineJournal;
  workspace: string;
  inboxSources: InboxSource[];
  info?: Json;
  view: ViewState;
  inboxRefreshing: boolean;
  refreshInboxSources: () => Promise<void>;
  connect: (selector: string, options?: { byId?: boolean }) => Promise<void>;
  setSection: Setter<Section>;
  permitted: Permitted;
  respond: Respond;
  dismissAttention: Dismiss;
  rpc: Rpc;
  fail: (e: unknown) => void;
}) {
  return (
    <NeedsYouInbox
      source={{
        hubId: hostId,
        cached: !connected,
        provisional:
          !connected &&
          !hasLiveSnapshot.current &&
          !journal?.snapshot.workspaces[workspace],
        updatedAt: !connected
          ? journal?.snapshot.workspaces[workspace]?.savedAt
          : undefined,
        hubName:
          hostId === "local"
            ? "This computer"
            : String(
                inboxSources.find((source) => source.hubId === hostId)
                  ?.hubName ||
                  info?.hostname ||
                  hostId,
              ),
        workspace,
        attention:
          !connected && !hasLiveSnapshot.current
            ? journal?.snapshot.workspaces[workspace]?.view.attention ||
              view.attention
            : view.attention,
        threads:
          !connected && !hasLiveSnapshot.current
            ? journal?.snapshot.workspaces[workspace]?.view.threads ||
              view.threads
            : view.threads,
      }}
      sources={inboxSources}
      embedded
      refreshing={inboxRefreshing}
      onRefresh={() => void refreshInboxSources()}
      onOpenSource={(source) => {
        if (source.hubId === hostId)
          void connect(source.workspace, { byId: true }).then(() =>
            setSection("attention"),
          );
        else
          window.dispatchEvent(
            new CustomEvent("twr:select-host", {
              detail: {
                hubId: source.hubId,
                workspace: source.workspace,
                attention: true,
              },
            }),
          );
      }}
      renderItem={(item) => (
        <AttentionCard
          key={item.attn_id + ":" + item.revision}
          item={item}
          thread={view.threads.find((thread) => thread.id === item.thread)}
          readOnly={!connected || !permitted("operate")}
          onRespond={respond}
          onDismiss={dismissAttention}
          rpc={rpc}
          fail={fail}
        />
      )}
    />
  );
}

/** Whether a key press lands where it types: a field, an editable area or the terminal. */
export function typingTarget(target: EventTarget | null) {
  return (
    target instanceof Element &&
    !!target.closest(
      'input, textarea, select, [contenteditable=""], [contenteditable="true"], [role="textbox"], .terminal-surface',
    )
  );
}

export function AttentionCard({
  item,
  readOnly = false,
  thread,
  onRespond,
  onDismiss,
  rpc,
  fail,
  globalKeys = false,
  accessory,
}: {
  item: Attention;
  readOnly?: boolean;
  thread?: Thread;
  /** The attention dock's one card: 1 answers its first option and 2 its second wherever
   * focus is, except in a field (or anything that types), another request or over a dialog
   * or an open menu. The same 600 ms guard applies as to a click. */
  globalKeys?: boolean;
  /** Drawn at the end of the card's header (the dock's stepper and expand control). */
  accessory?: ReactNode;
  /** Answers through App's live-view guard; rejects when it can't be answered now. */
  onRespond: (
    item: Attention,
    answer: string,
    message?: string,
  ) => Promise<void>;
  onDismiss: (item: Attention) => Promise<void>;
  rpc: (method: string, params?: Json) => Promise<Json>;
  fail: (e: unknown) => void;
}) {
  const [answer, setAnswer] = useState("");
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  // Once an answer is accepted the card stays answered until the next state removes it:
  // a second click would only meet the stale revision.
  const [sent, setSent] = useState(false);
  const [requestError, setRequestError] = useState("");
  const options = item.options || [];
  const ids = useId();
  const response = useRef<HTMLDivElement>(null);
  const arming = useArming(response, item.attn_id + ":" + item.revision);
  const pending = useRef(false);
  const answered = useRef(false);
  const settle = async (run: () => Promise<void>) => {
    // Clicks and keys that land before the options have been on screen for 600 ms were
    // meant for whatever was there before (a card that just slid away, the previous
    // revision): they answer nothing.
    if (
      pending.current ||
      answered.current ||
      !canRespond(item, busy) ||
      !mayAnswer({
        arming: arming.state(),
        now: performance.now(),
        busy,
        sent,
        readOnly,
      })
    )
      return;
    pending.current = true;
    setBusy(true);
    setRequestError("");
    try {
      await run();
      answered.current = true;
      setSent(true);
    } catch (e) {
      setRequestError(errorMessage(e));
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  const respond = (value: string) =>
    settle(() => onRespond(item, value, message || undefined));
  const locked = readOnly || busy || sent || !item.revision || item.incomplete;
  const waiting = !locked && !arming.armed;
  const card = useRef<HTMLElement>(null);
  // The latest render's answer for a number key anywhere (`globalKeys`), read by one window
  // listener: what the card shows now, never a request it showed before.
  const globalShortcut = useRef<(event: KeyboardEvent) => void>(() => {});
  globalShortcut.current = (event) => {
    if (
      event.defaultPrevented ||
      locked ||
      item.loop_setup ||
      event.repeat ||
      (event.key !== "1" && event.key !== "2") ||
      typingTarget(event.target) ||
      document.querySelector(
        '[role="dialog"], [aria-modal="true"], .actions-menu[open]',
      )
    )
      return;
    // A key in another request's card is that card's (the inspector's, Needs you's).
    const other =
      event.target instanceof Element &&
      event.target.closest(".attention-card");
    if (other && other !== card.current) return;
    const answer = approvalShortcut(item, busy, event);
    if (answer === undefined) return;
    event.preventDefault();
    void respond(answer);
  };
  useEffect(() => {
    if (!globalKeys) return;
    const listener = (event: KeyboardEvent) => globalShortcut.current(event);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, [globalKeys]);
  if (item.loop_setup)
    return (
      <LoopSetupCard
        item={item}
        thread={thread}
        readOnly={readOnly}
        onRespond={onRespond}
      />
    );
  return (
    <article
      ref={card}
      className={`attention-card attention-${item.reason}`}
      tabIndex={0}
      aria-labelledby={`${ids}-kind ${ids}-thread`}
      aria-describedby={`${ids}-summary`}
      aria-keyshortcuts={
        options.length && !readOnly
          ? options.map((_, i) => String(i + 1)).join(" ")
          : undefined
      }
      onKeyDown={(event) => {
        if (
          event.target !== event.currentTarget ||
          locked ||
          event.ctrlKey ||
          event.metaKey ||
          event.altKey
        )
          return;
        const answer = approvalShortcut(item, busy, event);
        if (answer !== undefined) {
          event.preventDefault();
          void respond(answer);
        }
      }}
    >
      <header>
        <span className="attention-kind" id={`${ids}-kind`}>
          <AlertCircle size={14} />
          {attentionKindLabel(item)}
        </span>
        <span id={`${ids}-thread`}>{thread?.name || "twr"}</span>
        {accessory}
      </header>
      <div className="attention-body">
        {item.incomplete && (
          <p className="error-text">
            The full request could not be loaded. Answering is disabled until it
            can be reviewed.
            <button
              type="button"
              onClick={() =>
                void rpc("desktop.retry_attention", {
                  attn_id: item.attn_id,
                }).catch(fail)
              }
            >
              Retry loading request
            </button>
          </p>
        )}
        {item.delete ? (
          <DeleteBriefView
            brief={item.delete}
            summary={item.summary}
            id={`${ids}-summary`}
          />
        ) : (
          <pre className="attention-summary" id={`${ids}-summary`}>
            {item.summary}
          </pre>
        )}
        {item.context?.task && (
          <details>
            <summary>Task</summary>
            <pre>{item.context.task}</pre>
          </details>
        )}
        {item.context?.why && <p>{item.context.why}</p>}
        {item.context?.cwd && (
          <code className="request-cwd">{item.context.cwd}</code>
        )}
        {item.context?.input && (
          <pre className="full-request">{item.context.input}</pre>
        )}
        {item.context?.said && (
          <details>
            <summary>What the agent said</summary>
            <Markdown text={item.context.said} />
          </details>
        )}
        {item.note && <p className="attention-note">{item.note}</p>}
      </div>
      {readOnly && <p className="muted">This device has read-only access.</p>}
      <div className="attention-response" ref={response}>
        <input
          aria-label="Optional message with your decision"
          aria-describedby={requestError ? `${ids}-error` : undefined}
          placeholder="Add a note (optional)…"
          value={message}
          onChange={(e) => setMessage(e.target.value)}
          disabled={readOnly || busy || sent}
        />
        <div
          className={`attention-options ${waiting ? "arming" : ""}`}
          data-armed={arming.armed && !locked ? "true" : "false"}
        >
          {options.map((option, i) => (
            <button
              disabled={locked}
              aria-disabled={waiting || undefined}
              key={option + ":" + i}
              aria-keyshortcuts={String(i + 1)}
              onClick={() => void respond(option)}
            >
              <kbd aria-hidden="true">{i + 1}</kbd>
              {option === "allow"
                ? "Allow"
                : option === "deny"
                  ? "Deny"
                  : item.loop_stuck
                    ? // A stuck loop's `resume` and `stop`, worded as the loop's
                      // own Resume and Stop.
                      option.charAt(0).toUpperCase() + option.slice(1)
                    : option}
            </button>
          ))}
          {!options.length &&
            ["question", "permission"].includes(item.reason) && (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  if (answer.trim()) void respond(answer);
                }}
              >
                <input
                  aria-label="Your answer"
                  aria-required="true"
                  aria-describedby={requestError ? `${ids}-error` : undefined}
                  aria-invalid={requestError ? true : undefined}
                  value={answer}
                  onChange={(e) => setAnswer(e.target.value)}
                  placeholder="Your answer…"
                  disabled={readOnly || busy || sent}
                />
                <button
                  disabled={locked || !answer.trim()}
                  aria-disabled={waiting || undefined}
                >
                  Answer
                </button>
              </form>
            )}
          {!["permission", "question"].includes(item.reason) &&
            !item.loop_stuck && (
              <button
                disabled={locked}
                aria-disabled={waiting || undefined}
                onClick={() => void settle(() => onDismiss(item))}
              >
                Dismiss
              </button>
            )}
          {busy && <Spinner />}
          {sent && (
            <span className="attention-sent" role="status">
              <Check size={14} aria-hidden="true" />
              Sent
            </span>
          )}
        </div>
        {requestError && (
          <p role="alert" className="error-text" id={`${ids}-error`}>
            {requestError} Review the current request before trying again.
          </p>
        )}
      </div>
    </article>
  );
}

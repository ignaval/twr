import {
  useEffect,
  useId,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type RefObject,
} from "react";
import { AlertCircle, Check } from "lucide-react";
import { DeleteBriefView } from "./DeleteBrief";
import { landOf } from "./land";
import { LandBriefView } from "./LandBrief";
import { NeedsYouInbox } from "./InboxSearch";
import { LoopSetupCard } from "./LoopViews";
import type { OfflineJournal } from "./offline";
import { mayAnswer, pressAllows, type Press } from "./arming";
import { approvalShortcut, canRespond } from "./attention";
import { threadStyle } from "./threadColor";
import { attentionKindLabel, HUB_THREAD } from "./connectivity";
import { errorMessage } from "./errors";
import { Markdown, Spinner } from "./ui";
import { uncovered, useArming } from "./useArming";
import { ScreenOnlyBadge } from "./VoiceConfirmCard";
import type { Permitted, Rpc } from "./appHelpers";
import type { Attention, InboxSource, Json, Thread, ViewState } from "./types";

type Respond = (
  item: Attention,
  answer: string,
  message?: string,
) => Promise<void>;
type Dismiss = (item: Attention) => Promise<void>;

/** Needs you: every workspace's requests, this one's live (or as last saved, offline). The
 * attention dock's expanded view (AttentionDock.tsx), and a phone's Needs you badge. */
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
  openNeedsYou,
  obscured = false,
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
  /** Shows Needs you again once `connect` has switched to the workspace opened from it. */
  openNeedsYou: () => void;
  /** Something covers Needs you (see AttentionCard's `obscured`). */
  obscured?: boolean;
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
          void connect(source.workspace, { byId: true }).then(openNeedsYou);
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
          obscured={obscured}
        />
      )}
    />
  );
}

/** Whether a key press lands where it types: a field, an editable area or the terminal. */
export function typingTarget(target: EventTarget | null) {
  return (
    target instanceof Element &&
    (!!target.closest(
      'input, textarea, select, [contenteditable=""], [contenteditable="true"], [role="textbox"], .terminal-surface',
    ) ||
      (target as HTMLElement).isContentEditable === true)
  );
}

/** Whether a bare number key belongs to something other than the attention dock: it is
 * typed (a field, an editor, an input method composing), it lands in the sidebar or the
 * inspector, or a dialog or a menu is open over the page. */
export function numberKeyElsewhere(event: KeyboardEvent) {
  return (
    event.isComposing ||
    typingTarget(event.target) ||
    (event.target instanceof Element &&
      !!event.target.closest("#twr-sidebar, #twr-inspector")) ||
    !!document.querySelector(
      '[role="dialog"], [aria-modal="true"], dialog[open], [role="menu"], .actions-menu[open]',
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
  keysEngaged,
  obscured = false,
  numberKeys = true,
}: {
  item: Attention;
  readOnly?: boolean;
  thread?: Thread;
  /** The attention dock's one card: 1 answers its first option and 2 its second outside a
   * field, once the person has engaged it (`keysEngaged`: focus went into it or its dock, or
   * they stepped to it, since it appeared), never from another request's card, the sidebar
   * or the inspector, nor over a dialog or an open menu. The same 600 ms guard applies as
   * to a click. */
  globalKeys?: boolean;
  /** For `globalKeys`: whether the person has engaged this card since it appeared. */
  keysEngaged?: () => boolean;
  /** Something covers the card (a dialog, the sidebar drawer, an inspector over it): it
   * answers nothing, and its 600 ms start again once it is uncovered. */
  obscured?: boolean;
  /** 1 and 2 answer the card while focus is on it (the hands-free sheet's card: none). */
  numberKeys?: boolean;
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
  // Only the hub can describe the actual grant. Screen-only requests may
  // have no structured read-back; always retain the original summary/input.
  const grant = item.reason === "permission" ? item.spoken : undefined;
  const cwd = item.context?.cwd || grant?.path;
  const ids = useId();
  // The decision buttons: what the guard watches, and what a click or key must reach.
  const decisions = useRef<HTMLDivElement>(null);
  const identity = item.attn_id + ":" + item.revision;
  const arming = useArming(decisions, identity, obscured);
  // The press a tap on a decision button began with: it answers only if that press came
  // down once the buttons were armed (pressAllows). A key clears it: what it activates is
  // the keyboard's, under the arming alone.
  const press = useRef<Press<Element>>(undefined);
  const optionButtons = useRef<(HTMLButtonElement | null)[]>([]);
  const answerButton = useRef<HTMLButtonElement>(null);
  const pending = useRef(false);
  const answered = useRef(false);
  const settle = async (
    run: () => Promise<void>,
    button: Element | null | undefined,
  ) => {
    // Clicks and keys that land before the options have been on screen for 600 ms were
    // meant for whatever was there before (a card that just slid away, the previous
    // revision): they answer nothing. Nor does one whose button is covered or off screen now,
    // nor a tap whose finger came down before they were armed.
    const pressed = press.current;
    press.current = undefined;
    if (
      !pressAllows<Element | null | undefined>(pressed, button, identity) ||
      pending.current ||
      answered.current ||
      obscured ||
      !canRespond(item, busy) ||
      !mayAnswer({
        arming: arming.state(button),
        now: performance.now(),
        busy,
        sent,
        readOnly,
      }) ||
      !uncovered(button)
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
  const respond = (value: string, button: Element | null | undefined) =>
    settle(() => onRespond(item, value, message || undefined), button);
  /** A number key's answer, and the button it presses. */
  const shortcut = (event: KeyboardEvent | ReactKeyboardEvent) => {
    const value = approvalShortcut(item, busy, event);
    if (value === undefined) return;
    press.current = undefined;
    return { value, button: optionButtons.current[Number(event.key) - 1] };
  };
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
      obscured ||
      item.loop_setup ||
      event.repeat ||
      (event.key !== "1" && event.key !== "2") ||
      numberKeyElsewhere(event)
    )
      return;
    // A key in another request's card is that card's (the inspector's, Needs you's).
    const other =
      event.target instanceof Element &&
      event.target.closest(".attention-card");
    if (other && other !== card.current) return;
    // Only a card the person has turned to since it appeared: one that slid in where another
    // was (that one answered elsewhere) waits until focus moves into it or they step to it.
    if (!keysEngaged?.()) return;
    const chosen = shortcut(event);
    if (!chosen) return;
    event.preventDefault();
    void respond(chosen.value, chosen.button);
  };
  useEffect(() => {
    if (!globalKeys) return;
    const listener = (event: KeyboardEvent) => globalShortcut.current(event);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, [globalKeys]);
  const land = landOf(item);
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
        numberKeys && options.length && !readOnly
          ? options.map((_, i) => String(i + 1)).join(" ")
          : undefined
      }
      onKeyDownCapture={() => {
        // What a key activates (Enter or Space on a button, Enter in the answer field)
        // goes by the arming alone, never by an earlier tap's press.
        press.current = undefined;
      }}
      onKeyDown={(event) => {
        if (
          !numberKeys ||
          event.target !== event.currentTarget ||
          locked ||
          event.nativeEvent.isComposing ||
          event.ctrlKey ||
          event.metaKey ||
          event.altKey
        )
          return;
        const chosen = shortcut(event);
        if (chosen) {
          event.preventDefault();
          void respond(chosen.value, chosen.button);
        }
      }}
    >
      <header>
        <span className="attention-kind" id={`${ids}-kind`}>
          <AlertCircle size={14} />
          <span className="attention-kind-words">
            {attentionKindLabel(item)}
            {grant?.tool && ` · ${grant.tool}`}
          </span>
        </span>
        <span
          className={thread ? "request-worker thread-ink" : undefined}
          style={threadStyle(thread?.accent)}
          id={`${ids}-thread`}
        >
          {thread?.name || (item.thread === "hub" ? "twr" : item.thread)}
        </span>
        {item.screen_only && <ScreenOnlyBadge reason={item.screen_only} />}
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
        ) : land ? (
          <LandBriefView
            // Another revision is another card: its folds start closed.
            key={item.revision}
            brief={land}
            summary={item.summary}
            id={`${ids}-summary`}
          />
        ) : item.reason === "question" && item.thread !== HUB_THREAD ? (
          // A thread's own words, as its replies are drawn; a permission's request stays exact.
          <div
            className="attention-summary attention-question-text"
            id={`${ids}-summary`}
          >
            <Markdown text={item.summary} />
          </div>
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
        {grant?.target &&
          grant.target !== item.summary &&
          grant.target !== item.context?.input && (
            <pre className="full-request">{grant.target}</pre>
          )}
        {cwd && <code className="request-cwd">In {cwd}</code>}
        {item.reason === "permission" && item.screen_only && (
          <p className="grant-warning">Screen only · {item.screen_only}</p>
        )}
        {item.reason === "permission" &&
          !grant?.target &&
          !item.context?.input && (
            <p>Scope not reported separately. Review the request above.</p>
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
      <div className="attention-response">
        <input
          aria-label="Optional message with your decision"
          aria-describedby={requestError ? `${ids}-error` : undefined}
          placeholder="Add a note (optional)…"
          value={message}
          onChange={(e) => setMessage(e.target.value)}
          disabled={readOnly || busy || sent}
        />
        {/* Above the answers, which stay last: the attention dock pins them to its bottom. */}
        {requestError && (
          <p role="alert" className="error-text" id={`${ids}-error`}>
            {requestError} Review the current request before trying again.
          </p>
        )}
        <div
          ref={decisions}
          className={`attention-options ${waiting ? "arming" : ""}`}
          data-armed={arming.armed && !locked ? "true" : "false"}
          onPointerDownCapture={(event) => {
            const button =
              event.target instanceof Element
                ? event.target.closest("button")
                : null;
            press.current = button
              ? {
                  button,
                  identity,
                  armed:
                    !obscured &&
                    mayAnswer({
                      arming: arming.state(button),
                      now: performance.now(),
                      busy,
                      sent,
                      readOnly,
                    }),
                }
              : undefined;
          }}
        >
          {options.map((option, i) => (
            <button
              disabled={locked}
              aria-disabled={waiting || undefined}
              key={option + ":" + i}
              ref={(node) => {
                optionButtons.current[i] = node;
              }}
              aria-keyshortcuts={numberKeys ? String(i + 1) : undefined}
              onClick={(event) => void respond(option, event.currentTarget)}
            >
              {numberKeys && <kbd aria-hidden="true">{i + 1}</kbd>}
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
                  if (answer.trim()) void respond(answer, answerButton.current);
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
                  ref={answerButton}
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
                onClick={(event) =>
                  void settle(() => onDismiss(item), event.currentTarget)
                }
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
      </div>
    </article>
  );
}

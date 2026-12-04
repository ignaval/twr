import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
  type RefObject,
} from "react";
import {
  ArrowUp,
  Check,
  GitBranch,
  Maximize2,
  MessageSquare,
  TerminalSquare,
  X,
} from "lucide-react";
import type { MenuItem } from "./ActionsMenu";
import type { Act, HostApi, Permitted, Rpc, Setter } from "./appHelpers";
import { AttentionCard } from "./AttentionViews";
import { useDraft, type Drafts } from "./Composer";
import { errorMessage } from "./errors";
import { PaneResize } from "./LayoutOptions";
import { LoopsSection, ReviewLoopOffer } from "./LoopViews";
import type { Section } from "./Managers";
import { openModelPicker } from "./ModelPicker";
import { gitWords, statusIcon } from "./threadStatus";
import { PermissionModePicker, ThreadActions } from "./ThreadActions";
import { threadStyle } from "./threadColor";
import { blocksOf, mergeEvents, messageTime } from "./transcript";
import type { Attention, DesktopAPI, HubEvent, Thread } from "./types";
import { DataView, Markdown, Spinner } from "./ui";
import { WorkerStatus } from "./WorkerBox";

/** The drawer's two tabs: what the worker says now, and what the inspector had. */
export type DrawerTab = "transcript" | "details";

/** How many of a worker's latest messages and tool rows the drawer's tail keeps. */
const TAIL_BLOCKS = 40;
/** The tail is read again this often while the worker works, and less often at rest. */
const TAIL_WORKING_MS = 2_000;
const TAIL_RESTING_MS = 10_000;

/**
 * A worker's latest turn as it goes on, for the drawer's Transcript tab. The conversation on
 * screen has the hub's one live subscription (a second would replace it), so the tail reads
 * `thread.transcript` from where it left off, every few seconds while the worker works.
 */
function useThreadTail(thread: Thread, rpc: Rpc, connected: boolean) {
  const [events, setEvents] = useState<HubEvent[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const working = useRef(false);
  working.current = ["running", "background", "attached"].includes(
    thread.status,
  );
  const id = thread.id;
  useEffect(() => {
    setEvents([]);
    setError("");
    setLoading(true);
    if (!connected) {
      setLoading(false);
      return;
    }
    let live = true;
    let cursor = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const keep = (incoming: HubEvent[]) => {
      if (!incoming.length) return;
      setEvents((old) => mergeEvents(old, incoming).slice(-600));
      cursor = Math.max(cursor, ...incoming.map((event) => event.seq));
    };
    const first = async () => {
      let page;
      try {
        page = await rpc("thread.transcript", { thread: id, limit: 300 });
      } catch (error) {
        // A worker with no turn yet: from its start.
        if (!/turn not found/i.test(String(error))) throw error;
        page = await rpc("thread.transcript", {
          thread: id,
          since_seq: 0,
          limit: 300,
        });
      }
      const all: HubEvent[] = [...(page.events || [])];
      // A long turn comes in pages from its start: read on to its end (the tail).
      for (let pages = 1; page.more && pages < 10 && live; pages++) {
        page = await rpc("thread.transcript", {
          thread: id,
          ...(page.turn !== undefined ? { turn: page.turn } : {}),
          since_seq: page.next,
          limit: 300,
        });
        all.push(...(page.events || []));
      }
      if (!live) return;
      keep(all.slice(-600));
      cursor = Math.max(cursor, Number(page.next) || 0);
    };
    const poll = async () => {
      const page = await rpc("thread.transcript", {
        thread: id,
        since_seq: cursor,
        limit: 300,
      });
      if (!live) return;
      keep(page.events || []);
      cursor = Math.max(cursor, Number(page.next) || 0);
    };
    const next = () => {
      if (!live) return;
      timer = setTimeout(
        () =>
          void poll()
            .then(() => live && setError(""))
            .catch((e) => live && setError(errorMessage(e)))
            .finally(next),
        working.current ? TAIL_WORKING_MS : TAIL_RESTING_MS,
      );
    };
    void first()
      .catch((e) => live && setError(errorMessage(e)))
      .finally(() => {
        if (!live) return;
        setLoading(false);
        next();
      });
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [id, connected, rpc]);
  return { events, loading, error };
}

/** The Transcript tab: the worker's latest messages and tool rows, newest at the bottom. */
function WorkerTail({
  thread,
  rpc,
  connected,
}: {
  thread: Thread;
  rpc: Rpc;
  connected: boolean;
}) {
  const { events, loading, error } = useThreadTail(thread, rpc, connected);
  const blocks = blocksOf(events)
    .filter((block) => block.kind !== "thinking")
    .slice(-TAIL_BLOCKS);
  const list = useRef<HTMLDivElement>(null);
  const stuck = useRef(true);
  // Follows the newest row while it is in view; scrolled up, it stays where it was.
  useLayoutEffect(() => {
    const node = list.current;
    if (node && stuck.current) node.scrollTop = node.scrollHeight;
  }, [blocks.length, blocks.at(-1)?.text]);
  return (
    <div
      className="worker-tail"
      ref={list}
      tabIndex={0}
      aria-label={`${thread.name}'s latest messages`}
      onScroll={(event) => {
        const node = event.currentTarget;
        stuck.current =
          node.scrollHeight - node.scrollTop - node.clientHeight < 24;
      }}
    >
      {loading && !blocks.length ? (
        <p className="worker-tail-empty">
          <Spinner /> Reading {thread.name}'s latest turn…
        </p>
      ) : !blocks.length ? (
        <p className="worker-tail-empty">
          {error ||
            (connected
              ? `${thread.name} has said nothing yet.`
              : "Reconnect to read what it says.")}
        </p>
      ) : (
        blocks.map((block) =>
          block.kind === "tool" ? (
            <div className="worker-tail-tool" key={block.id}>
              <span className="worker-tail-tool-name">{block.text}</span>{" "}
              {block.detail?.split("\n")[0]}
              {block.pending && <Spinner />}
            </div>
          ) : block.kind === "user" || block.kind === "notice" ? (
            <div className="worker-tail-prompt" key={block.id}>
              <span aria-hidden="true">›</span>
              <span className="worker-tail-prompt-text">
                {block.text.split("\n")[0]}
              </span>
              <time dateTime={block.ts}>{messageTime(block.ts)}</time>
            </div>
          ) : (
            <div className="worker-tail-text" key={block.id}>
              <Markdown text={block.text} />
            </div>
          ),
        )
      )}
      {blocks.length > 0 && error && (
        <p className="worker-tail-empty" role="status">
          {error}
        </p>
      )}
    </div>
  );
}

/** The drawer's direct reply: a message to the worker, as the message box sends one when it
 * is aimed at that worker (its draft is that conversation's draft). */
function DirectReply({
  thread,
  drafts,
  draftKey,
  send,
  disabled,
  sending,
}: {
  thread: Thread;
  drafts: Drafts;
  draftKey: string;
  send: (field: HTMLTextAreaElement | null) => Promise<void>;
  disabled: boolean;
  sending: boolean;
}) {
  const draft = useDraft(drafts, draftKey);
  const field = useRef<HTMLTextAreaElement>(null);
  const label = `Message ${thread.name} directly`;
  return (
    <form
      className="worker-reply"
      onSubmit={(event) => {
        event.preventDefault();
        void send(field.current);
      }}
    >
      <textarea
        ref={field}
        rows={1}
        value={draft}
        aria-label={label}
        placeholder={`${label}…`}
        disabled={disabled}
        onChange={(event) => drafts.set(draftKey, event.target.value)}
        onKeyDown={(event) => {
          if (
            event.key === "Enter" &&
            !event.shiftKey &&
            !event.nativeEvent.isComposing
          ) {
            event.preventDefault();
            void send(field.current);
          }
        }}
      />
      <button
        type="submit"
        className="send-button"
        aria-label={`Send to ${thread.name}`}
        title={`Send to ${thread.name}`}
        disabled={disabled || sending || !draft.trim()}
      >
        {sending ? <Spinner /> : <ArrowUp size={16} />}
      </button>
    </form>
  );
}

/**
 * A worker's drawer (`#twr-inspector`), beside the orchestrator's conversation, which stays
 * on screen: its colour, name, state and branch; ⤢ opens its whole conversation and ✕ (or
 * Esc) closes it, giving focus back to what opened it. Transcript shows what it says now and
 * takes a direct message; Details & loops holds its details, actions, requests and loops. On
 * a phone it is a sheet from the bottom, over a scrim (App's, which a tap closes it on): its
 * grab handle or header pulled down closes it as ✕ does.
 */
export function Inspector({
  selectedThread,
  setSelected,
  selected,
  destination,
  section,
  detailsToggle,
  notice,
  error,
  noticeInInspector,
  setNotice,
  setDestination,
  setSection,
  openTerminal,
  has,
  pins,
  togglePin,
  action,
  threadMenu,
  target,
  permitted,
  connected,
  rpc,
  fail,
  hostApi,
  attentionFor,
  respond,
  dismissAttention,
  loopFocus,
  setLoopFocus,
  tab,
  setTab,
  drafts,
  draftKey,
  sendDirect,
  sending,
  openFull,
  composerInput,
  returnFocus,
}: {
  selectedThread: Thread;
  setSelected: Setter<string | undefined>;
  selected?: string;
  destination?: string;
  section: Section;
  detailsToggle: RefObject<HTMLButtonElement | null>;
  notice: string;
  error: string;
  noticeInInspector: boolean;
  setNotice: Setter<string>;
  setDestination: Setter<string | undefined>;
  setSection: Setter<Section>;
  openTerminal: (
    request: Parameters<DesktopAPI["terminalOpen"]>[0],
  ) => Promise<unknown>;
  has: (id: string) => boolean;
  pins: string[];
  togglePin: (id: string) => void;
  action: Act;
  threadMenu: (thread: string, hints?: boolean) => MenuItem[];
  target?: Thread;
  permitted: Permitted;
  connected: boolean;
  rpc: Rpc;
  fail: (e: unknown) => void;
  hostApi: HostApi;
  attentionFor: (id: string) => Attention[];
  respond: (item: Attention, answer: string, message?: string) => Promise<void>;
  dismissAttention: (item: Attention) => Promise<void>;
  loopFocus?: string;
  setLoopFocus: Setter<string | undefined>;
  tab: DrawerTab;
  setTab: (tab: DrawerTab) => void;
  drafts: Drafts;
  /** The worker's conversation's draft: the direct reply's text. */
  draftKey: string;
  /** Sends the worker's draft to it, as the message box would (App's `send`). */
  sendDirect: (
    thread: Thread,
    field: HTMLTextAreaElement | null,
  ) => Promise<void>;
  sending: boolean;
  /** Opens the worker's whole conversation (a dive), closing the drawer. */
  openFull: (id: string) => void;
  composerInput: RefObject<HTMLTextAreaElement | null>;
  /** The control that opened the drawer for this thread, if one did (App). */
  returnFocus: (thread: string) => HTMLElement | null | undefined;
}) {
  const thread = selectedThread;
  const drawer = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    // Keyboard users land in the drawer (its tabs), not behind it.
    drawer.current
      ?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')
      ?.focus({ preventScroll: true });
  }, [thread.id]);
  const diving = section === "chat" && destination === thread.id;
  // Its whole conversation is on screen already: the details are what the drawer adds.
  const shownTab: DrawerTab = diving ? "details" : tab;
  const close = () => {
    // Focus goes back to what opened it (a crew chip, a box's ⤢), else the details toggle
    // of the worker's own conversation, else the message box.
    const back = returnFocus(thread.id);
    setSelected(undefined);
    if (back?.isConnected) back.focus();
    else if (selected === destination && section === "chat")
      detailsToggle.current?.focus();
    else composerInput.current?.focus();
  };
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key !== "Escape" || event.defaultPrevented) return;
    const field = event.target as HTMLElement;
    const tag = field.tagName;
    // A draft being written keeps Esc for itself, as the message box does.
    if (
      (tag === "TEXTAREA" && (field as HTMLTextAreaElement).value) ||
      tag === "INPUT" ||
      tag === "SELECT" ||
      field.closest?.(".actions-menu[open]")
    )
      return;
    event.preventDefault();
    event.stopPropagation();
    close();
  };
  // A sheet (a phone, a narrow window): pulled down by its handle or header, it follows the
  // finger, and past 80 points it closes. Its buttons keep their own presses.
  const pull = useRef<{ y: number; id: number }>(undefined);
  const sheetGesture = {
    onPointerDown(event: PointerEvent<HTMLElement>) {
      if (
        event.button !== 0 ||
        (event.target as Element).closest?.("button, a, input, textarea") ||
        !window.matchMedia?.("(max-width: 640px)").matches
      )
        return;
      pull.current = { y: event.clientY, id: event.pointerId };
      event.currentTarget.setPointerCapture?.(event.pointerId);
    },
    onPointerMove(event: PointerEvent<HTMLElement>) {
      const start = pull.current;
      if (!start || start.id !== event.pointerId) return;
      // Only while pulled: a transform at rest would hold its fixed children.
      drawer.current?.style.setProperty(
        "translate",
        `0 ${Math.max(0, event.clientY - start.y)}px`,
      );
    },
    onPointerUp(event: PointerEvent<HTMLElement>) {
      const start = pull.current;
      pull.current = undefined;
      drawer.current?.style.removeProperty("translate");
      if (start && event.clientY - start.y > 80) close();
    },
    onPointerCancel() {
      pull.current = undefined;
      drawer.current?.style.removeProperty("translate");
    },
  };
  const git = gitWords(thread);
  const tabs: { id: DrawerTab; label: string }[] = [
    { id: "transcript", label: "Transcript" },
    { id: "details", label: "Details & loops" },
  ];
  const canSend = connected && permitted("operate") && !thread.is_orchestrator;
  return (
    <aside
      ref={drawer}
      className="inspector worker-drawer"
      id="twr-inspector"
      aria-label={`Thread details: ${thread.name}`}
      style={threadStyle(thread.accent)}
      onKeyDown={onKeyDown}
    >
      <PaneResize pane="inspector" />
      <div
        className="worker-drawer-grab"
        aria-hidden="true"
        {...sheetGesture}
      />
      <header className="worker-drawer-head" {...sheetGesture}>
        <span className="thread-color-dot" aria-hidden="true" />
        <div className="worker-drawer-title">
          <h2 className="thread-ink">{thread.name}</h2>
          <div className="worker-drawer-sub">
            <WorkerStatus thread={thread} items={attentionFor(thread.id)} />
            {git && (
              <span className="worker-drawer-branch" title="Branch">
                <GitBranch size={12} aria-hidden="true" />
                {git}
              </span>
            )}
          </div>
        </div>
        {!diving && !thread.is_orchestrator && (
          <button
            className="icon-button"
            aria-label={`Open ${thread.name}'s whole conversation`}
            title={`Open ${thread.name}'s whole conversation`}
            onClick={() => openFull(thread.id)}
          >
            <Maximize2 size={15} />
          </button>
        )}
        <button
          className="icon-button"
          aria-label="Close thread details"
          title="Close (Esc)"
          onClick={close}
        >
          <X size={17} />
        </button>
      </header>
      {!diving && (
        <div
          className="worker-drawer-tabs"
          role="tablist"
          aria-label={`${thread.name}`}
        >
          {tabs.map((item) => (
            <button
              key={item.id}
              type="button"
              role="tab"
              id={`twr-drawer-tab-${item.id}`}
              aria-selected={shownTab === item.id}
              aria-controls={`twr-drawer-panel-${item.id}`}
              tabIndex={shownTab === item.id ? 0 : -1}
              onClick={() => setTab(item.id)}
              onKeyDown={(event) => {
                if (event.key !== "ArrowRight" && event.key !== "ArrowLeft")
                  return;
                event.preventDefault();
                const other =
                  item.id === "transcript" ? "details" : "transcript";
                setTab(other);
                requestAnimationFrame(() =>
                  document.getElementById(`twr-drawer-tab-${other}`)?.focus(),
                );
              }}
            >
              {item.label}
            </button>
          ))}
        </div>
      )}
      {shownTab === "transcript" ? (
        <div
          className="worker-drawer-panel"
          role="tabpanel"
          id="twr-drawer-panel-transcript"
          aria-labelledby="twr-drawer-tab-transcript"
        >
          <WorkerTail thread={thread} rpc={rpc} connected={connected} />
          {!thread.is_orchestrator && (
            <DirectReply
              thread={thread}
              drafts={drafts}
              draftKey={draftKey}
              send={(field) => sendDirect(thread, field)}
              disabled={!canSend}
              sending={sending}
            />
          )}
          <div className="worker-drawer-actions">
            {!thread.is_orchestrator && !thread.loop && (
              <ReviewLoopOffer thread={thread} />
            )}
            <button
              type="button"
              className="worker-drawer-action"
              onClick={() => openFull(thread.id)}
            >
              <Maximize2 size={13} aria-hidden="true" /> Open full
            </button>
            <button
              type="button"
              className="worker-drawer-action"
              onClick={() =>
                void openTerminal({
                  args: ["attach", thread.id],
                  title: thread.name,
                })
              }
            >
              <TerminalSquare size={13} aria-hidden="true" /> Attach
            </button>
          </div>
        </div>
      ) : (
        <div
          className="inspector-body"
          role={diving ? undefined : "tabpanel"}
          id="twr-drawer-panel-details"
          aria-labelledby={diving ? undefined : "twr-drawer-tab-details"}
        >
          {notice && !error && noticeInInspector && (
            // On a phone the drawer fills the screen under the header, where a toast
            // would cover its close button: the notice takes its place in it.
            <div role="status" className="inspector-notice">
              <Check size={15} aria-hidden="true" />
              <span>{notice}</span>
              <button
                className="icon-button"
                aria-label="Dismiss notice"
                title="Dismiss"
                onClick={() => setNotice("")}
              >
                <X size={15} />
              </button>
            </div>
          )}
          <span className="thread-runtime">
            {thread.runtime} · {thread.box_name}
          </span>
          <div className={`thread-status status-${thread.status}`}>
            {statusIcon(thread.status)}
            {thread.status_label || thread.status}
          </div>
          <button
            className="primary full-width"
            onClick={() => {
              setDestination(thread.id);
              setSection("chat");
              setSelected(undefined);
            }}
          >
            <MessageSquare size={15} />
            Talk to this thread
          </button>
          <button
            className="full-width"
            onClick={() =>
              void openTerminal({
                args: ["attach", thread.id],
                title: thread.name,
              })
            }
          >
            <TerminalSquare size={15} />
            Attach agent terminal
          </button>
          <ThreadActions
            thread={thread}
            has={has}
            pinned={pins.includes(thread.id)}
            onPin={() => togglePin(thread.id)}
            action={action}
            more={threadMenu(thread.id, true)}
          />
          <div className="inspector-meta">
            <span>Project</span>
            <b>{thread.project || "—"}</b>
            <span>Model</span>
            <span className="inspector-value">
              <b>{thread.model_actual || thread.model || "Default"}</b>
              {has("model") && (
                <button
                  className="text-button"
                  aria-haspopup="dialog"
                  aria-label={`Change model of ${thread.name}`}
                  onClick={() =>
                    // The conversation shown: its composer's model picker.
                    section === "chat" && target?.id === thread.id
                      ? openModelPicker()
                      : action("model", { thread: thread.id }, { fixed: true })
                  }
                >
                  Change…
                </button>
              )}
            </span>
            <label htmlFor="twr-inspector-mode">Permission mode</label>
            <PermissionModePicker
              id="twr-inspector-mode"
              thread={thread}
              admin={permitted("admin")}
              editable={has("mode") && connected && permitted("operate")}
              rpc={rpc}
              fail={fail}
              onChanged={(label) => setNotice(`${thread.name} now: ${label}.`)}
            />
            <span>Worktree</span>
            <button
              className="text-button path"
              title="Reveal worktree"
              onClick={() =>
                void hostApi
                  .reveal(thread.worktree || thread.repo || "")
                  .catch(fail)
              }
            >
              {thread.worktree || thread.repo || "—"}
            </button>
            {git && (
              <>
                <span>Branch</span>
                <b className="inspector-git">
                  <GitBranch size={12} aria-hidden="true" />
                  {git}
                </b>
              </>
            )}
          </div>
          {attentionFor(thread.id).map((item) => (
            <AttentionCard
              key={item.attn_id + ":" + item.revision}
              item={item}
              thread={thread}
              readOnly={!connected || !permitted("operate")}
              onRespond={respond}
              onDismiss={dismissAttention}
              rpc={rpc}
              fail={fail}
            />
          ))}
          {!thread.is_orchestrator && (
            <LoopsSection
              key={thread.id}
              thread={thread}
              connected={connected}
              focus={loopFocus === thread.id}
              onFocused={() => setLoopFocus(undefined)}
            />
          )}
          {thread.last_report && (
            <section className="inspector-report">
              <h3>Latest report</h3>
              <Markdown text={thread.last_report.summary || ""} />
            </section>
          )}
          <details>
            <summary>Full thread state</summary>
            <DataView value={thread} />
          </details>
        </div>
      )}
    </aside>
  );
}

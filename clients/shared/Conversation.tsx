import {
  memo,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  ArrowDown,
  ArrowUpRight,
  Asterisk,
  Bell,
  Circle,
  GitBranch,
  MessageSquare,
  Play,
  Square,
  TerminalSquare,
  Wrench,
  X,
} from "lucide-react";
import { scrollBehavior } from "./a11y";
import type { Act, Confirmation, Setter } from "./appHelpers";
import { activityThreads, foldActivity } from "./activity";
import { ActivityFold, QuietFold } from "./ActivityFold";
import type { Summary } from "./assistance";
import { splitAttachments } from "./attachmentText";
import { QueuedText, SentMessage } from "./ComposerAttachments";
import { useHostAPI } from "./host";
import { ReviewLoopOffer } from "./LoopViews";
import { MessageBody } from "./MessageBody";
import { OutcomeCard } from "./OutcomeCard";
import { ThreadBox, aboutThread, sectionThreadIds } from "./ThreadMessage";
import { LatestBoxes, WorkerTrail } from "./WorkerBox";
import {
  blocksOf,
  foldRoutineBlocks,
  messageTime,
  type Block,
} from "./transcript";
import type { LocalBriefing } from "./briefing";
import { LiveBriefing } from "./BriefingBlock";
import { ReadingContext, ReadingReveal, type Reveal } from "./readingHighlight";
import type { DesktopAPI, HubEvent, Json, Thread } from "./types";
import { CopyButton, Empty, Markdown, Spinner } from "./ui";
import { cursorPlace } from "./working";

/**
 * A reply's read-aloud button: Play asks the hub to read it (`speech.request`); while this
 * device reads that very message (the reading store's message, playing or paused in it) it
 * is Stop, which quiets the speaker. Back to Play once the reading ends, is stopped, or
 * moves to another message. Subscribes itself: a sentence said redraws only this button.
 */
export function ReadAloudButton({
  id,
  play,
  stop,
}: {
  /** The message's block id (the reading store names the message read by it). */
  id: string;
  play: () => void;
  stop?: () => void;
}) {
  const store = useContext(ReadingContext);
  const reading = useSyncExternalStore(
    store?.subscribe ?? noSubscription,
    () => !!stop && store?.get()?.id === id,
  );
  return reading ? (
    <button
      type="button"
      className="icon-button read-aloud-stop on"
      aria-label="Stop reading message aloud"
      title="Stop reading this message aloud"
      onClick={stop}
    >
      <Square size={13} aria-hidden="true" />
    </button>
  ) : (
    <button
      type="button"
      className="icon-button"
      aria-label="Read message aloud"
      title="Read this message aloud"
      onClick={play}
    >
      <Play size={13} aria-hidden="true" />
    </button>
  );
}
const noSubscription = () => () => {};

/** No worker's latest box is in this reply. */
const noLatest: readonly string[] = [];
const noOpen: ReadonlySet<string> = new Set();

/** A row of the conversation: a message of the transcript, or a briefing of this session
 * (never the hub's: it sits at the time it was asked). */
type Row = Omit<Block, "kind"> & {
  kind: Block["kind"] | "briefing";
  briefing?: LocalBriefing;
};

/** The transcript's blocks with this session's briefings placed by time, newest last. */
export function withBriefings(
  blocks: readonly Block[],
  briefings: readonly LocalBriefing[] | undefined,
): Row[] {
  if (!briefings?.length) return blocks as Row[];
  const rows: Row[] = [...blocks];
  for (const briefing of briefings) {
    const row: Row = {
      id: briefing.id,
      kind: "briefing",
      text: "",
      seq: 0,
      ts: briefing.at,
      briefing,
    };
    // After every message at or before it: what came while it was asked stays above.
    let at = rows.length;
    while (at > 0 && rows[at - 1].ts > briefing.at) at--;
    rows.splice(at, 0, row);
  }
  return rows;
}

/** Memoized: typing in the composer doesn't redraw the transcript. */
/**
 * A message's play button: the hub reads it to a speaker. It names none: the host's `rpc`
 * picks this device's own (on a remote hub, the desktop app's speaker of that hub's gateway,
 * desktop/remote-hub-api.ts), so it never plays on the hub machine's speakers instead.
 */
export const readMessageAloud = (
  host: Pick<DesktopAPI, "rpc">,
  thread: string,
  seq: number,
) => host.rpc("speech.request", { thread, seq });

export const Conversation = memo(function Conversation({
  events,
  showTools,
  showThinking,
  loading,
  error,
  earlier,
  earlierBusy,
  target,
  threads,
  onSetup,
  connected,
  summaries,
  onVisibleRoutines,
  onError,
  offer,
  sentImage,
  working = false,
  animate = true,
  briefings,
  onStopReading,
  openRequests = noOpen,
}: {
  /** The ids of the requests still waiting on you: an update about one keeps its size. */
  openRequests?: ReadonlySet<string>;
  /** Quiets this device's speaker: a reply's Play is Stop while it is read aloud. */
  onStopReading?: () => void;
  /** This session's briefings (Catch me up, What needs me), placed by time. */
  briefings?: readonly LocalBriefing[];
  /** The thread shown runs a turn ([`conversationWorks`]): the working cursor waits where
   * its next text will appear. */
  working?: boolean;
  /** `[tui] animate`: `false` keeps the cursor a still `_`. */
  animate?: boolean;
  /** The thread whose finished turn with changes the conversation offers a review loop. */
  offer?: Thread;
  /** The preview this client still holds of a file a message named, by its path. */
  sentImage?: (path: string) => string | undefined;
  onVisibleRoutines: (threads: string[]) => void;
  onError: (error: unknown) => void;
  summaries: Summary[];
  events: HubEvent[];
  showTools: boolean;
  showThinking: boolean;
  loading: boolean;
  error: string;
  earlier?: () => void;
  earlierBusy: boolean;
  target?: Thread;
  threads: Thread[];
  onSetup: () => void;
  connected: boolean;
}) {
  const hostApi = useHostAPI();
  const parent = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [scrollMargin, setScrollMargin] = useState(0);
  const [jumpTarget, setJumpTarget] = useState<string>();
  // A jump can be clamped at the bottom of a short history. Remember the
  // clicked message so another activation still steps back in that case.
  const [steppedFrom, setSteppedFrom] = useState<string>();
  const [, readScrollPosition] = useState(0);
  const hasScrolled = useRef(false);
  /** The history's height at its last scroll event (see onScroll). */
  const seenHeight = useRef(0);
  /** The content's height and the scroll position at the last scroll event. */
  const seenContent = useRef(0);
  const seenTop = useRef(0);
  const follow = useRef(true);
  const [following, setFollowing] = useState(true);
  // Expanded messages and open tool details, by block: rows scrolled out of the virtual
  // list unmount, and come back as they were left.
  const [opened, setOpened] = useState<ReadonlyMap<string, boolean>>(
    () => new Map(),
  );
  const setOpen = useCallback((key: string, open: boolean) => {
    setOpened((old) => {
      if ((old.get(key) ?? false) === open) return old;
      const next = new Map(old);
      if (open) next.set(key, true);
      else next.delete(key);
      return next;
    });
  }, []);
  // The orchestrator's conversation folds activity across every thread (activity.ts);
  // another thread's, its routine updates per thread.
  const sectioned = !!target?.is_orchestrator;
  const blocks = useMemo(() => {
    const shown = (list: Block[]) =>
      list.filter(
        (b) =>
          (showTools || b.kind !== "tool") &&
          (showThinking || b.kind !== "thinking"),
      );
    return withBriefings(
      sectioned
        ? foldActivity(shown(blocksOf(events)), openRequests)
        : shown(foldRoutineBlocks(blocksOf(events), events, summaries)),
      briefings,
    );
  }, [
    events,
    showTools,
    showThinking,
    // Drawn inside an open fold there, no part of the rows.
    sectioned ? undefined : summaries,
    briefings,
    sectioned,
    openRequests,
  ]);
  // A run of activity is open when any of its lines was in the open one: it stays so as
  // lines join it at either end.
  const runOpen = (block: Row) =>
    !!block.children?.some((line) => opened.get("activity:" + line.id));
  // Each thread's latest box in the conversation: its status line shows there only. A box
  // is a hub update about it, or an orchestrator reply's `<thread>` section naming it.
  const [activeReply, setActiveReply] = useState<{
    block: string;
    thread: string;
  }>();
  const visit = useCallback((thread: string, block?: string, jump = false) => {
    setActiveReply(block ? { thread, block } : undefined);
    if (!block || !jump) return;
    follow.current = false;
    setFollowing(false);
    setSteppedFrom(undefined);
    setJumpTarget(block);
  }, []);
  const { latestBox, latestIn, paths } = useMemo(() => {
    const paths = new Map<string, string[]>();
    const record = (thread: string, block: string) => {
      const path = paths.get(thread);
      if (!path) paths.set(thread, [block]);
      else if (path.at(-1) !== block) path.push(block);
      latest.set(thread, block);
    };
    const latest = new Map<string, string>();
    for (const block of blocks) {
      if (block.about && (block.children || block.kind === "notice"))
        record(block.about, block.id);
      else if (sectioned && block.kind === "assistant")
        for (const id of sectionThreadIds(
          block.text,
          threads,
          block.turnStartedAt,
        ))
          record(id, block.id);
    }
    // The workers whose latest box is in each reply.
    const latestIn = new Map<string, string[]>();
    for (const [thread, block] of latest)
      latestIn.set(block, [...(latestIn.get(block) || []), thread]);
    return { latestBox: latest, latestIn, paths };
  }, [blocks, sectioned, threads]);
  const virtual = useVirtualizer({
    count: blocks.length,
    getScrollElement: () => parent.current,
    estimateSize: () => 120,
    overscan: 8,
    useAnimationFrameWithResizeObserver: true,
    getItemKey: (index) => blocks[index].id,
    scrollMargin,
    // Preserve the current message and pixel offset on every prepend, including
    // background loads and scrolling during a request. Bottom-follow stays ours.
    anchorTo: "end",
    followOnAppend: false,
  });
  // Controls and loading/error notices precede the virtual rows in the scroller.
  // Include their height when locating a message, including after a resize.
  useLayoutEffect(() => {
    const measure = () => {
      const margin = list.current?.offsetTop ?? 0;
      const delta = margin - virtual.options.scrollMargin;
      // The last prepend removes Load earlier. Keep the reading position when
      // that control (or a notice above the rows) changes the list's offset too.
      // Relative scrolling includes prepend adjustments held during iOS gestures;
      // DOM scrollTop can lag behind the virtualizer's layout position.
      if (delta && !follow.current && parent.current)
        virtual.scrollBy(delta, { behavior: "auto" });
      setScrollMargin(margin);
    };
    measure();
    const observer = new ResizeObserver(measure);
    if (parent.current) observer.observe(parent.current);
    return () => observer.disconnect();
  }, [loading, error, earlier, earlierBusy, virtual]);
  useLayoutEffect(() => {
    if (!jumpTarget) return;
    const index = blocks.findIndex((block) => block.id === jumpTarget);
    if (index < 0) {
      virtual.cancelScroll();
      setJumpTarget(undefined);
      return;
    }
    const message = parent.current?.querySelector<HTMLElement>(
      `[data-index="${index}"]`,
    );
    const destination = virtual.getOffsetForIndex(index, "start")?.[0];
    if (
      !message ||
      destination == null ||
      Math.abs((virtual.scrollOffset ?? 0) - destination) > 1
    ) {
      // Resolve the ID again on every pending layout: an in-flight history
      // prepend can move it while the virtualizer still retains a numeric index.
      virtual.scrollToIndex(index, { align: "start", behavior: "auto" });
      return;
    }
    // Alignment can precede the virtualizer's final reconciliation frames.
    // Retire that numeric command before a fast predecessor lookup prepends
    // rows under it. Subsequent measurements use normal prepend anchoring.
    virtual.cancelScroll();
    const control =
      activeReply?.block === jumpTarget
        ? Array.from(
            message.querySelectorAll<HTMLElement>(".worker-steps-toggle"),
          ).find((button) => button.dataset.worker === activeReply.thread)
        : undefined;
    if (
      activeReply?.block === jumpTarget &&
      (!control ||
        (control.closest(".clamped")?.getBoundingClientRect().bottom ??
          Infinity) < control.getBoundingClientRect().bottom) &&
      !opened.get(jumpTarget) &&
      message.classList.contains("block-assistant")
    ) {
      // Only unfold when the requested section is beyond the preview.
      setOpen(jumpTarget, true);
      return;
    }
    (
      control ||
      (message.classList.contains("block-user") ? message : parent.current)
    )?.focus({ preventScroll: true });
    const section = control?.closest(".thread-message");
    if (section && parent.current) {
      parent.current.scrollBy({
        top:
          section.getBoundingClientRect().top -
          parent.current.getBoundingClientRect().top -
          10,
        behavior: "instant",
      });
    }
    setJumpTarget(undefined);
  });
  const userIndexes = useMemo(
    () =>
      blocks.flatMap((block, index) => (block.kind === "user" ? [index] : [])),
    [blocks],
  );
  // Work in the virtualizer's layout coordinates. DOM scrollTop and rendered
  // row starts omit held iOS prepend corrections and cannot be mixed with them.
  const offset = virtual.scrollOffset ?? 0;
  const readingRow = virtual.getVirtualItemForOffset(offset - 1);
  const atBottom =
    (!hasScrolled.current && follow.current) ||
    !virtual.scrollRect?.height ||
    virtual.isAtEnd(1);
  // At the bottom offer the latest user message. Otherwise its start must be
  // above the viewport's top edge (1 CSS px tolerance); reaching that start
  // while scrolling upward advances to the preceding user message.
  let beforeIndex = atBottom
    ? blocks.length
    : readingRow && readingRow.start <= offset - 1
      ? readingRow.index + 1
      : 0;
  const steppedIndex = steppedFrom
    ? blocks.findIndex((block) => block.id === steppedFrom)
    : -1;
  const stepOffset =
    steppedIndex < 0
      ? undefined
      : virtual.getOffsetForIndex(steppedIndex, "start")?.[0];
  const atStep = stepOffset != null && Math.abs(offset - stepOffset) <= 1;
  if (steppedIndex >= 0 && (jumpTarget || atStep))
    beforeIndex = Math.min(beforeIndex, steppedIndex);
  const previousIndex = userIndexes.findLast((index) => index < beforeIndex);
  const previousUser =
    previousIndex == null ? undefined : blocks[previousIndex];
  // A message of files only reads as their names (never their paths).
  const previousUserLine = previousUser
    ? ((sent) =>
        sent.body.split(/\r\n|\r|\n/, 1)[0].trim() ||
        (sent.files.length
          ? "Attached " + sent.files.map((file) => file.name).join(", ")
          : "Blank first line"))(splitAttachments(previousUser.text))
    : "";
  const boundaryText =
    loading || (earlier && !error && connected)
      ? "Loading your previous message…"
      : error
        ? "Previous message unavailable"
        : earlier
          ? "Connect to load earlier messages"
          : userIndexes.length
            ? "No earlier messages from you"
            : blocks.length
              ? ""
              : "No messages from you yet";
  useEffect(() => {
    // Lookup must not turn off bottom-follow, move focus, or scroll. The parent
    // serializes/pages requests and fences their results on thread switches.
    if (
      !previousUser &&
      !jumpTarget &&
      earlier &&
      !earlierBusy &&
      !loading &&
      !error &&
      connected
    ) {
      const frame = requestAnimationFrame(() => earlier());
      return () => cancelAnimationFrame(frame);
    }
  }, [
    previousUser,
    jumpTarget,
    earlier,
    earlierBusy,
    loading,
    error,
    connected,
  ]);
  useEffect(() => {
    if (steppedFrom && !jumpTarget && !atStep) setSteppedFrom(undefined);
  }, [steppedFrom, jumpTarget, atStep]);
  function cancelMessageJump() {
    // Scrolling yourself: the reading aloud no longer moves the view.
    followsReading.current = false;
    setSteppedFrom(undefined);
    setJumpTarget(undefined);
    virtual.cancelScroll();
  }
  const totalSize = virtual.getTotalSize();
  useLayoutEffect(() => {
    const element = parent.current;
    if (!element) return;
    const observer = new ResizeObserver(() => {
      if (follow.current) element.scrollTop = element.scrollHeight;
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  // The sentence read aloud (readingHighlight.ts) is brought into view only while the
  // conversation followed its end when the reading began, and until you scroll yourself:
  // then the reading goes on where it is, and the view stays where you put it. Once it is
  // over, a conversation that followed the reading follows its end again.
  const readingStore = useContext(ReadingContext);
  const followsReading = useRef(false);
  const reveal = useCallback<Reveal>((rectOf) => {
    const scroller = parent.current;
    if (!scroller || (!follow.current && !followsReading.current)) return;
    const box = scroller.getBoundingClientRect?.();
    const rect = rectOf();
    if (!box?.height || !rect?.height) return;
    followsReading.current = true;
    // In view with a line to spare: left where it is.
    const margin = Math.min(48, box.height / 6);
    if (rect.top >= box.top + margin && rect.bottom <= box.bottom - margin)
      return;
    scroller.scrollBy?.({
      top: rect.top - box.top - box.height / 3,
      behavior: scrollBehavior(),
    });
  }, []);
  useEffect(() => {
    if (!readingStore) return;
    return readingStore.subscribe(() => {
      if (readingStore.get() || !followsReading.current) return;
      followsReading.current = false;
      const scroller = parent.current;
      if (!scroller || follow.current) return;
      follow.current = true;
      setFollowing(true);
      scroller.scrollTo?.({
        top: scroller.scrollHeight,
        behavior: scrollBehavior(),
      });
    });
  }, [readingStore]);

  const visibleRoutineKey = [
    ...new Set(
      virtual
        .getVirtualItems()
        .map((row) => blocks[row.index])
        .flatMap((block) =>
          block.fold
            ? // Its summaries show only once it is open.
              runOpen(block)
              ? activityThreads(block.children!)
              : []
            : block.children && block.about
              ? [block.about]
              : [],
        ),
    ),
  ]
    .sort()
    .join(",");
  useEffect(() => {
    onVisibleRoutines(visibleRoutineKey ? visibleRoutineKey.split(",") : []);
  }, [visibleRoutineKey, onVisibleRoutines]);
  const last = blocks.at(-1);
  // The working cursor shows only while the conversation is at its bottom (followed), and
  // never takes room: inline it is drawn over the text's end, on its own line in the gap
  // below the last message. So it neither moves the view nor shows where you read.
  const cursor =
    working && following && !loading && last ? cursorPlace(last) : undefined;
  function loadEarlier() {
    if (!earlier || earlierBusy || !parent.current) return;
    follow.current = false;
    setFollowing(false);
    earlier();
  }
  useEffect(() => {
    if (!follow.current || !blocks.length) return;
    const frame = requestAnimationFrame(() => {
      if (follow.current && parent.current)
        parent.current.scrollTop = parent.current.scrollHeight;
    });
    return () => cancelAnimationFrame(frame);
  }, [blocks.length, last?.text, totalSize]);
  const history = (
    <div
      className="conversation-scroll"
      ref={parent}
      role="region"
      aria-label={`Conversation with ${target?.name || "orchestrator"}`}
      aria-busy={loading || undefined}
      data-still={animate ? undefined : ""}
      tabIndex={0}
      onWheel={cancelMessageJump}
      onTouchStart={cancelMessageJump}
      onPointerDown={cancelMessageJump}
      onKeyDown={(event) => {
        if (
          [
            "ArrowUp",
            "ArrowDown",
            "PageUp",
            "PageDown",
            "Home",
            "End",
            " ",
          ].includes(event.key)
        )
          cancelMessageJump();
      }}
      onScroll={() => {
        const p = parent.current!;
        hasScrolled.current = true;
        // The history got shorter or taller (the attention dock under it, a notice above it
        // came, went or grew): no scroll of yours. A conversation that followed its end
        // goes on following it, rather than stopping where the resize left it.
        const resized =
          seenHeight.current !== 0 && p.clientHeight !== seenHeight.current;
        seenHeight.current = p.clientHeight;
        // Nor is a message measured taller than it was laid out for (a request's ending, a
        // long reply): the end moved away from the view, which did not go up.
        const grew =
          p.scrollHeight > seenContent.current &&
          p.scrollTop >= seenTop.current;
        seenContent.current = p.scrollHeight;
        seenTop.current = p.scrollTop;
        if (
          (resized || grew) &&
          follow.current &&
          !jumpTarget &&
          !steppedFrom
        ) {
          p.scrollTop = p.scrollHeight;
          return;
        }
        // A clamped jump near the bottom is still a deliberate history jump.
        // Resume follow only when navigation leaves that jump position.
        follow.current =
          !jumpTarget &&
          !steppedFrom &&
          p.scrollHeight - p.scrollTop - p.clientHeight < 100;
        setFollowing(follow.current);
        // A boundary can be crossed within the same virtual range (even within
        // one tall message), where the virtualizer need not rerender itself.
        readScrollPosition((position) => position + 1);
        if (p.scrollTop < 40 && !loading && !earlierBusy && earlier)
          loadEarlier();
      }}
    >
      {earlier && (
        <button
          className="load-earlier"
          onClick={loadEarlier}
          disabled={earlierBusy}
        >
          {earlierBusy ? <Spinner /> : null}Load earlier turn
        </button>
      )}
      {error && (
        <div className="error-banner" role="status">
          {error}
        </div>
      )}
      {loading && (
        <div className="transcript-loading">
          <Spinner />
          Loading conversation…
        </div>
      )}
      {!loading && !blocks.length && (
        <Empty
          title={
            target
              ? target.is_orchestrator
                ? "What are we building?"
                : target.name
              : "One conversation. All your threads."
          }
          description={
            target
              ? target.is_orchestrator
                ? "Describe the outcome you want. Your orchestrator can coordinate the work, and bring decisions back to you."
                : "Send a task to this thread. Replies and requests will appear here."
              : "Choose the agent that will coordinate your workspace. Your existing subscriptions do the work."
          }
        >
          {!target && (
            <button className="primary" disabled={!connected} onClick={onSetup}>
              Choose your orchestrator
              <ArrowUpRight size={16} />
            </button>
          )}
          <div className="welcome-points">
            <span>
              <MessageSquare size={15} />
              Talk naturally
            </span>
            <span>
              <GitBranch size={15} />
              Work in parallel
            </span>
            <span>
              <Bell size={15} />
              Decide when needed
            </span>
          </div>
        </Empty>
      )}
      <div
        ref={list}
        className="transcript-virtual"
        style={{ height: totalSize, position: "relative" }}
      >
        {virtual.getVirtualItems().map((row) => {
          const block = blocks[row.index];
          if (block.kind === "briefing" && block.briefing)
            return (
              <div
                key={block.id}
                data-index={row.index}
                ref={virtual.measureElement}
                className="transcript-block block-briefing"
                style={{
                  position: "absolute",
                  top: 0,
                  left: 0,
                  width: "100%",
                  transform: `translateY(${row.start - scrollMargin}px)`,
                }}
              >
                <LiveBriefing item={block.briefing} />
              </div>
            );
          // Quiet rows, and what finished: no sender line of their own, their time is
          // in the line.
          const quietRow = (kind: string, children: ReactNode) => (
            <article
              key={block.id}
              data-index={row.index}
              ref={virtual.measureElement}
              className={`transcript-block block-${kind}`}
              style={{
                position: "absolute",
                top: 0,
                left: 0,
                width: "100%",
                transform: `translateY(${row.start - scrollMargin}px)`,
              }}
            >
              {children}
            </article>
          );
          if (block.fold && block.children)
            return quietRow(
              "quiet",
              <ActivityFold
                block={block as Block}
                threads={threads}
                summaries={summaries}
                conversation={target?.id}
                open={runOpen(block)}
                onOpenChange={(open) => {
                  for (const line of block.children!)
                    setOpen("activity:" + line.id, open);
                }}
              />,
            );
          if (block.outcome)
            return quietRow(
              "outcome",
              <OutcomeCard
                outcome={block.outcome}
                ts={block.ts}
                threads={threads}
                isOpen={(part) => opened.get(`${part}:${block.id}`) ?? false}
                setOpen={(part, open) => setOpen(`${part}:${block.id}`, open)}
              />,
            );
          if (block.step)
            return quietRow(
              "quiet",
              <QuietFold
                className="loop-step"
                words={block.step}
                ts={block.ts}
                open={opened.get("step:" + block.id) ?? false}
                onOpenChange={(open) => setOpen("step:" + block.id, open)}
              >
                {() => (
                  <div className="quiet-fold-body">
                    <MessageBody
                      text={block.text}
                      expanded={opened.get(block.id) ?? false}
                      onExpandedChange={(open) => setOpen(block.id, open)}
                    />
                  </div>
                )}
              </QuietFold>,
            );
          return (
            <WorkerTrail.Provider
              key={block.id}
              value={{ block: block.id, paths, active: activeReply, visit }}
            >
              <article
                data-index={row.index}
                ref={virtual.measureElement}
                className={`transcript-block block-${block.kind}`}
                tabIndex={block.kind === "user" ? -1 : undefined}
                aria-label={block.kind === "user" ? "Your message" : undefined}
                style={{
                  position: "absolute",
                  top: 0,
                  left: 0,
                  width: "100%",
                  transform: `translateY(${row.start - scrollMargin}px)`,
                }}
              >
                <div className="message-meta">
                  <span className="message-avatar" aria-hidden="true">
                    {block.kind === "user" ? (
                      <span aria-hidden="true">›</span>
                    ) : block.kind === "tool" ? (
                      <Wrench size={15} />
                    ) : block.kind === "thinking" ? (
                      <Circle size={14} />
                    ) : (
                      <Asterisk size={16} />
                    )}
                  </span>
                  <b>
                    {block.kind === "user"
                      ? "You"
                      : block.kind === "tool"
                        ? block.text
                        : block.kind === "thinking"
                          ? "Reasoning"
                          : block.kind === "notice"
                            ? "twr"
                            : target?.name || "Agent"}
                  </b>
                  <time
                    dateTime={block.ts}
                    title={new Date(block.ts).toLocaleString()}
                  >
                    {messageTime(block.ts)}
                  </time>
                  {block.pending && <Spinner />}
                  {block.kind === "assistant" && !block.pending && target && (
                    <ReadAloudButton
                      id={block.id}
                      play={() =>
                        void readMessageAloud(
                          hostApi,
                          target.id,
                          block.seq,
                        ).catch(onError)
                      }
                      stop={onStopReading}
                    />
                  )}
                  <CopyButton
                    className="icon-button copy-message"
                    label="Copy message"
                    size={13}
                    text={() => block.detail || block.text}
                    onError={onError}
                  />
                </div>
                {block.children ? (
                  <ThreadBox
                    thread={aboutThread(threads, block.about)}
                    live={
                      !!block.about && latestBox.get(block.about) === block.id
                    }
                  >
                    <details
                      className="routine-updates"
                      open={opened.get("details:" + block.id) ?? false}
                      onToggle={(event) =>
                        setOpen("details:" + block.id, event.currentTarget.open)
                      }
                    >
                      <summary>
                        {block.text}
                        <span>
                          {" "}
                          · {block.children.length} update
                          {block.children.length === 1 ? "" : "s"}
                        </span>
                      </summary>
                      {block.children.map((entry) => (
                        <div key={entry.id}>
                          <time dateTime={entry.ts}>
                            {messageTime(entry.ts)}
                          </time>
                          <Markdown text={entry.text} />
                        </div>
                      ))}
                    </details>
                  </ThreadBox>
                ) : block.kind === "tool" ? (
                  <details
                    open={opened.get("details:" + block.id) ?? false}
                    onToggle={(event) =>
                      setOpen("details:" + block.id, event.currentTarget.open)
                    }
                  >
                    <summary>
                      {block.detail?.split("\n")[0] || "Tool call"}
                    </summary>
                    <MessageBody
                      text={block.detail || ""}
                      mono
                      expanded={opened.get(block.id) ?? false}
                      onExpandedChange={(open) => setOpen(block.id, open)}
                    />
                  </details>
                ) : block.kind === "user" || block.kind === "notice" ? (
                  // A prompt the orchestrator forwarded is a notice: the files it names show as
                  // chips too, never their paths.
                  // A hub update about a worker sits in that worker's box.
                  <ThreadBox
                    thread={
                      block.kind === "notice"
                        ? aboutThread(threads, block.about)
                        : undefined
                    }
                    live={
                      block.kind === "notice" &&
                      !!block.about &&
                      latestBox.get(block.about) === block.id
                    }
                  >
                    <SentMessage
                      clamp={block.kind !== "user"}
                      text={block.text}
                      sentImage={sentImage}
                      expanded={opened.get(block.id) ?? false}
                      onExpandedChange={(open) => setOpen(block.id, open)}
                    />
                  </ThreadBox>
                ) : (
                  <LatestBoxes.Provider
                    value={latestIn.get(block.id) || noLatest}
                  >
                    <MessageBody
                      text={block.text}
                      streaming={block.kind === "assistant" && !!block.pending}
                      working={cursor === "inline" && block === last}
                      threadTags={
                        block.kind === "assistant" && !!target?.is_orchestrator
                      }
                      threads={threads}
                      turnStartedAt={block.turnStartedAt}
                      expanded={opened.get(block.id) ?? false}
                      onExpandedChange={(open) => setOpen(block.id, open)}
                      readingId={
                        block.kind === "assistant" ? block.id : undefined
                      }
                    />
                  </LatestBoxes.Provider>
                )}
              </article>
            </WorkerTrail.Provider>
          );
        })}
      </div>
      {cursor === "line" && (
        <div className="working-line" aria-hidden="true">
          <span className="working-cursor" />
        </div>
      )}
      {offer && !loading && (
        <div className="loop-offer-row">
          <span>
            {offer.name}'s last turn left changes no loop has reviewed.
          </span>
          <ReviewLoopOffer thread={offer} />
        </div>
      )}
      {!following && (
        <button
          className="jump-latest"
          onClick={() => {
            cancelMessageJump();
            follow.current = true;
            setFollowing(true);
            parent.current?.scrollTo({
              top: parent.current.scrollHeight,
              behavior: scrollBehavior(),
            });
          }}
        >
          <ArrowDown size={14} />
          Jump to latest
        </button>
      )}
    </div>
  );
  return (
    <>
      {/* A conversation none of whose messages are yours (a thread the orchestrator runs) has
          nothing to jump to: no row. */}
      {(boundaryText || previousUser) && (
        <div className="latest-user-message">
          {previousUser || userIndexes.length ? (
            <button
              type="button"
              title={previousUser ? previousUserLine : boundaryText}
              aria-label={
                previousUser
                  ? `Jump to your previous message: ${previousUserLine}`
                  : boundaryText
              }
              // Keep keyboard focus stable while a predecessor loads or at the
              // earliest boundary. An unavailable action remains a no-op.
              aria-disabled={!previousUser || undefined}
              onClick={() => {
                if (!previousUser || previousIndex == null) return;
                follow.current = false;
                setFollowing(false);
                setJumpTarget(previousUser.id);
                setSteppedFrom(previousUser.id);
              }}
            >
              <ArrowUpRight size={14} aria-hidden="true" />
              <span className="latest-user-label">You</span>
              <span className="latest-user-preview">
                {previousUser ? previousUserLine : boundaryText}
              </span>
            </button>
          ) : (
            <span className="latest-user-empty" role="status">
              {boundaryText}
            </span>
          )}
        </div>
      )}
      <ReadingReveal.Provider value={reveal}>{history}</ReadingReveal.Provider>
    </>
  );
});

/** The drawer previews the queue. Only the full conversation supplies actions. */
export function QueuedMessages({
  queued,
  queueInfo,
  actions,
}: {
  queued: Json[];
  queueInfo: Json;
  actions?: {
    queueBusy: unknown[];
    takeBack: (message: Json) => Promise<void>;
    sendNow: (message: Json) => Promise<void>;
    setConfirmation: Setter<Confirmation | undefined>;
  };
}) {
  return (
    <section className="queue" aria-label="Queued messages">
      <div className="eyebrow">
        QUEUED MESSAGES · {queueInfo.total || queued.length}
        {queueInfo.held ? " · Held after a failure" : ""}
      </div>
      {queued.map((message, i) => (
        <div className="queued-message" key={message.ref || message.id || i}>
          <QueuedText
            text={message.prompt || message.message || JSON.stringify(message)}
          />
          {actions && (
            <>
              <button
                disabled={
                  !message.mine || actions.queueBusy.includes(message.ref)
                }
                onClick={() => void actions.takeBack(message)}
              >
                Take back
              </button>
              <button
                disabled={i !== 0 || actions.queueBusy.includes(message.ref)}
                onClick={() => {
                  actions.setConfirmation({
                    title: "Send this message now?",
                    detail:
                      "The running turn will be interrupted so this message can start.",
                    action: "Send now",
                    destructive: true,
                    run: () => void actions.sendNow(message),
                  });
                }}
              >
                Send now
              </button>
            </>
          )}
        </div>
      ))}
    </section>
  );
}

/** Shell commands run from the message box (`!`), each with its output and Stop. */
export function ShellRuns({
  shellJobs,
  action,
  setShellJobs,
}: {
  shellJobs: Json[];
  action: Act;
  setShellJobs: Setter<Json[]>;
}) {
  return (
    <div className="shell-runs">
      {shellJobs.map((job) => (
        <div key={job.job}>
          <TerminalSquare size={12} />
          <span>{job.command}</span>
          <button onClick={() => action("job-log", { job: job.job })}>
            Output
          </button>
          <button onClick={() => action("job-cancel", { job: job.job })}>
            Stop…
          </button>
          <button
            aria-label={`Hide shell command ${job.command}`}
            title="Hide"
            onClick={() =>
              setShellJobs((old) => old.filter((j) => j.job !== job.job))
            }
          >
            <X size={12} />
          </button>
        </div>
      ))}
    </div>
  );
}

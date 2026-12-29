import {
  memo,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Maximize2,
  Minimize2,
} from "lucide-react";
import { AttentionCard, typingTarget } from "./AttentionViews";
import { attentionKindLabel } from "./connectivity";
import { plainText } from "./plainText";
import { dockIndex, dockOrder } from "./crew";
import { dockArea } from "./dockLayout";
import { revealFirstAnswers } from "./scrollCue";
import type { Attention, Json, Thread } from "./types";
import type { ApprovalState } from "./spokenApprovals";
import { ScreenOnlyBadge, VoiceConfirmCard } from "./VoiceConfirmCard";

const cardKey = (item: Attention) => item.attn_id + ":" + item.revision;

/** Where this window keeps the dock minimized (a one-line bar), for the session, under
 * `<key>:<hub>:<workspace>`: the requests it showed then, so the bar can say which came
 * since. Each hub's workspace has its own. */
export const MINIMIZED_KEY = "twr.attention.minimized";
const minimizedKey = (scope: string) => `${MINIMIZED_KEY}:${scope}`;

/** The requests the dock was minimized over in `scope`, or undefined when it shows its card. */
export function readMinimized(scope: string): string[] | undefined {
  try {
    const saved = JSON.parse(
      sessionStorage.getItem(minimizedKey(scope)) || "null",
    );
    return Array.isArray(saved)
      ? saved.filter((id): id is string => typeof id === "string")
      : undefined;
  } catch {
    return undefined;
  }
}

export function saveMinimized(scope: string, seen: string[] | undefined) {
  try {
    if (seen) sessionStorage.setItem(minimizedKey(scope), JSON.stringify(seen));
    else sessionStorage.removeItem(minimizedKey(scope));
  } catch {
    // Not kept: the dock shows its card again next time, as it does by default.
  }
}

/** What the minimized bar says: how many wait, how many came since it was minimized. */
export function minimizedWords(count: number, fresh: number) {
  return `${count} ${count === 1 ? "request needs" : "requests need"} you${fresh ? `, ${fresh} new` : ""}`;
}

/** A request's first line: a permission's as it is, any other without its Markdown marks. */
function firstLine(item: Pick<Attention, "summary" | "reason">) {
  const line = (item.summary || "").trim().split("\n")[0];
  return item.reason === "permission" ? line : plainText(line);
}

/** What the dock says as you step to a request: "Request 2 of 3: web, permission, git push". */
export function stepWords(
  item: Attention,
  position: number,
  count: number,
  threads: readonly Thread[],
) {
  const name = threads.find((t) => t.id === item.thread)?.name || "twr";
  const line = firstLine(item);
  const summary = line.length > 80 ? line.slice(0, 79) + "…" : line;
  const kind = attentionKindLabel(item);
  return `Request ${position} of ${count}: ${[
    name,
    kind === "Permission requested"
      ? "permission"
      : kind === "Question for you"
        ? "question"
        : kind.toLowerCase(),
    summary,
  ]
    .filter(Boolean)
    .join(", ")}`;
}

/**
 * The attention dock, above the message box: every open request in the workspace (the
 * hub's and every thread's, not only the conversation shown), one at a time, the most
 * urgent and then the longest waiting first, with a "‹ 1 of N ›" stepper. The card is the
 * same one Needs you and the inspector show (AttentionCard), with its 600 ms guard and its
 * revision. Expanded, it holds `expandedView`: Needs you, every workspace's requests as
 * cards. With nothing to show and not expanded it draws nothing but its live region.
 *
 * The request on screen stays there until it goes or you step: one that arrives, however
 * urgent, or one answered elsewhere never swaps out the one you are reading. 1 and 2 answer
 * the one shown outside a field, but only once you have turned to it since it appeared
 * (focus went into the dock or you stepped to it): one that slid into the place of a request
 * answered elsewhere takes no number key until then. The stepper and the expand control sit
 * in a bar of their own, outside the card, so stepping keeps focus where it was.
 *
 * While a spoken approval waits (`approval`), the dock stays on its request, shown as
 * Confirm by voice (VoiceConfirmCard), with the next request as a one-line peek under it.
 *
 * Minimized, it is one line (how many wait, how many came since, the newest's summary), so a
 * tall request leaves the conversation its room; a click shows the card again. It stays so
 * for the session (sessionStorage, per hub and workspace) until every request it was
 * minimized over is answered: what waits then shows in full. A spoken approval always
 * shows its card.
 */
export const AttentionDock = memo(function AttentionDock({
  items,
  threads,
  readOnly,
  onRespond,
  onDismiss,
  rpc,
  fail,
  expanded,
  setExpanded,
  expandedView,
  obscured = false,
  approval,
  scope = "",
  loaded = true,
}: {
  /** Whose requests these are (`<hub>:<workspace>`): where the minimized state is kept. */
  scope?: string;
  /** The workspace's snapshot has come: `items` are what waits, not a placeholder. */
  loaded?: boolean;
  items: Attention[];
  threads: Thread[];
  readOnly: boolean;
  onRespond: (
    item: Attention,
    answer: string,
    message?: string,
  ) => Promise<void>;
  onDismiss: (item: Attention) => Promise<void>;
  rpc: (method: string, params?: Json) => Promise<Json>;
  fail: (e: unknown) => void;
  expanded: boolean;
  setExpanded: (expanded: boolean) => void;
  /** Rendered only while expanded. */
  expandedView?: () => ReactNode;
  /** Something covers the dock (a dialog, the sidebar drawer, the palette, an inspector
   * over the conversation): its cards answer nothing until it is uncovered. */
  obscured?: boolean;
  /** A spoken approval waiting for its confirmation: the dock pins its request. */
  approval?: {
    state: ApprovalState;
    onConfirm(item: Attention): Promise<void>;
    onCancel(): void;
  };
}) {
  const ordered = useMemo(() => dockOrder(items), [items]);
  const [shownId, setShownId] = useState<string>();
  const lastIndex = useRef(0);
  const pinned = approval?.state.proposal.attn_id;
  const pinnedItem = pinned
    ? ordered.find((item) => item.attn_id === pinned)
    : undefined;
  if (pinnedItem && shownId !== pinned) setShownId(pinned);
  const index = dockIndex(
    ordered,
    pinnedItem ? pinned : shownId,
    lastIndex.current,
  );
  lastIndex.current = index;
  const shown = ordered[index];
  // Pinned to the request on screen, whichever way it got there (the first shown, the one
  // in the place of one that went): arrivals and removals elsewhere leave it be.
  if (shown && shown.attn_id !== shownId) setShownId(shown.attn_id);
  const shownKey = useRef<string>(undefined);
  shownKey.current = shown && cardKey(shown);
  // The card the person has turned to since it appeared (focus went into the dock while it
  // showed, or they stepped to it): the one bare number keys may answer.
  const engaged = useRef<string>(undefined);
  const keysEngaged = useCallback(
    () => !!engaged.current && engaged.current === shownKey.current,
    [],
  );
  const ids = useId();
  const count = ordered.length;
  // Minimized: the requests it was minimized over (the bar counts the others as new), as
  // kept for this hub's workspace; read again when the dock shows another.
  const [kept, setKept] = useState(() => ({
    scope,
    over: readMinimized(scope),
  }));
  const minimizedOver = kept.scope === scope ? kept.over : readMinimized(scope);
  if (kept.scope !== scope) setKept({ scope, over: minimizedOver });
  const minimized = !!minimizedOver && !expanded && count > 0;
  const minimize = (over: string[] | undefined) => {
    setKept({ scope, over });
    saveMinimized(scope, over);
  };
  // Every request it was minimized over answered (here or elsewhere, while the dock was
  // off screen too): the next one shows in full. Only from the workspace's snapshot, not
  // the empty list a workspace starts with as it connects.
  useEffect(() => {
    if (!loaded || !minimizedOver) return;
    const seen = new Set(minimizedOver);
    if (!ordered.some((item) => seen.has(item.attn_id))) minimize(undefined);
  });
  // Said once the count settles, not as each request comes and goes in a burst; a step says
  // where it went at once.
  const [said, setSaid] = useState("");
  const countTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => {
    countTimer.current = setTimeout(
      () =>
        setSaid(
          count
            ? `${count} ${count === 1 ? "request needs" : "requests need"} you`
            : "",
        ),
      400,
    );
    return () => clearTimeout(countTimer.current);
  }, [count]);
  const step = (delta: number) => {
    const next = ordered[index + delta];
    if (!next) return false;
    setShownId(next.attn_id);
    engaged.current = cardKey(next);
    // Its "N of M" says the count too: a count still to be said would only talk over it.
    clearTimeout(countTimer.current);
    setSaid(stepWords(next, index + delta + 1, count, threads));
    return true;
  };
  // Focus in the bar as this render began: a step that disabled the button pressed, a
  // stepper that went with all but one request, or Minimize and the bar that shows the card
  // again (each gone as it is pressed), must not drop it to the page.
  const bar = useRef<HTMLDivElement>(null);
  const previous = useRef<HTMLButtonElement>(null);
  const next = useRef<HTMLButtonElement>(null);
  const expand = useRef<HTMLButtonElement>(null);
  const minimizeButton = useRef<HTMLButtonElement>(null);
  const restore = useRef<HTMLButtonElement>(null);
  const refocusing = useRef(false);
  /** The request was shown again from the minimized bar: focus goes to Minimize. */
  const restored = useRef(false);
  const barHadFocus =
    typeof document !== "undefined" &&
    !!bar.current?.contains(document.activeElement);
  useLayoutEffect(() => {
    const fromBar = restored.current;
    restored.current = false;
    if (!barHadFocus) return;
    const active = document.activeElement as HTMLButtonElement | null;
    if (
      active &&
      active !== document.body &&
      active.isConnected &&
      !active.disabled
    )
      return;
    const order =
      active === previous.current
        ? [next, expand]
        : active === next.current
          ? [previous, expand]
          : fromBar
            ? [minimizeButton, expand]
            : [restore, expand, next, previous];
    // Not a turn to the request now shown: that is the person's to make.
    refocusing.current = true;
    order
      .map((ref) => ref.current)
      .find((button) => button?.isConnected && !button.disabled)
      ?.focus();
    refocusing.current = false;
  });
  const live = (
    <span className="visually-hidden" role="status">
      {said}
    </span>
  );
  if (approval) {
    const next =
      ordered.find((item, i) => i > index && item.attn_id !== pinned) ||
      ordered.find((item) => item.attn_id !== pinned);
    const nextAt = next ? ordered.indexOf(next) + 1 : 0;
    const name = (id: string) => threads.find((t) => t.id === id)?.name;
    return (
      <section
        className="attention-dock confirming"
        aria-label="Needs you"
        data-bar="none"
      >
        {live}
        <div className="attention-dock-item" ref={dockArea}>
          <VoiceConfirmCard
            approval={approval.state}
            item={pinnedItem}
            threadName={
              approval.state.proposal.thread_name ||
              name(approval.state.proposal.thread) ||
              "a thread"
            }
            readOnly={readOnly}
            obscured={obscured}
            variant="dock"
            onConfirm={approval.onConfirm}
            onCancel={approval.onCancel}
          />
        </div>
        {next && (
          <p className="attention-dock-next">
            <span className="attention-dock-next-at">
              Next · {nextAt} of {count}
            </span>
            <span className="attention-dock-next-what">
              <b>{name(next.thread) || "twr"}</b> {firstLine(next)}
            </span>
            {next.screen_only && <ScreenOnlyBadge reason={next.screen_only} />}
          </p>
        )}
      </section>
    );
  }
  if (!expanded && !shown) return live;
  if (minimized) {
    const seen = new Set(minimizedOver);
    // In the hub's order, oldest first: the last is the newest since it was minimized,
    // whatever its urgency; else the one it shows.
    const fresh = items.filter((item) => !seen.has(item.attn_id));
    const about = fresh[fresh.length - 1] || shown;
    const name = threads.find((t) => t.id === about.thread)?.name || "twr";
    return (
      <section
        className="attention-dock minimized"
        aria-label="Needs you"
        data-bar="row"
      >
        {live}
        <div
          ref={bar}
          className="attention-dock-bar attention-dock-mini"
          data-fresh={fresh.length ? "true" : undefined}
        >
          <button
            ref={restore}
            type="button"
            className="attention-dock-restore"
            aria-expanded={false}
            aria-label={`Show the request. ${minimizedWords(count, fresh.length)}`}
            title="Show the request"
            onClick={() => {
              restored.current = true;
              minimize(undefined);
            }}
          >
            <ChevronUp size={15} aria-hidden="true" />
            <span className="attention-dock-mini-count">
              <b>{count}</b>{" "}
              {count === 1 ? "request needs you" : "requests need you"}
            </span>
            {fresh.length > 0 && (
              <span className="attention-dock-mini-new">
                {fresh.length} new
              </span>
            )}
            <span className="attention-dock-mini-what">
              <b>{name}</b> {firstLine(about)}
            </span>
          </button>
          <button
            ref={expand}
            type="button"
            className="icon-button attention-dock-expand"
            aria-expanded={false}
            aria-label="Show all requests"
            title="Show all requests as cards"
            onClick={() => {
              minimize(undefined);
              setExpanded(true);
            }}
          >
            <Maximize2 size={15} aria-hidden="true" />
          </button>
        </div>
      </section>
    );
  }
  const loopSetup = !expanded && !!shown.loop_setup;
  return (
    <section
      className={`attention-dock ${expanded ? "expanded" : ""}`}
      aria-label="Needs you"
      data-stepper={count > 1 && !expanded ? "true" : undefined}
      data-bar={expanded ? undefined : loopSetup ? "row" : "over"}
      onFocus={() => {
        // Focus moving into the dock turns the person to the request it shows now.
        if (!expanded && !refocusing.current)
          engaged.current = shownKey.current;
      }}
      onKeyDown={(event) => {
        if (
          event.defaultPrevented ||
          expanded ||
          event.altKey ||
          event.ctrlKey ||
          event.metaKey ||
          event.nativeEvent.isComposing ||
          typingTarget(event.target) ||
          (event.key !== "ArrowLeft" && event.key !== "ArrowRight")
        )
          return;
        if (step(event.key === "ArrowLeft" ? -1 : 1)) event.preventDefault();
      }}
    >
      {live}
      {/* One bar in one place, expanded or not and whatever request shows: over the card's
          header at its end (a loop's setup has a header of its own: the bar is a row above
          it), and over Needs you's heading at its top right. */}
      <div
        ref={bar}
        className={`attention-dock-bar ${loopSetup ? "" : "floating"}`}
      >
        <span className="attention-dock-controls">
          {count > 1 && !expanded && (
            <span
              className="attention-dock-stepper"
              role="group"
              aria-label="Requests in this workspace"
            >
              <button
                ref={previous}
                type="button"
                className="icon-button"
                aria-label="Previous request"
                title="Previous request (←)"
                disabled={index === 0}
                onClick={() => step(-1)}
              >
                <ChevronLeft size={15} aria-hidden="true" />
              </button>
              <span className="attention-dock-position">
                <b>{index + 1}</b> of {count}
              </span>
              <button
                ref={next}
                type="button"
                className="icon-button"
                aria-label="Next request"
                title="Next request (→)"
                disabled={index === count - 1}
                onClick={() => step(1)}
              >
                <ChevronRight size={15} aria-hidden="true" />
              </button>
            </span>
          )}
          {!expanded && (
            <button
              ref={minimizeButton}
              type="button"
              className="icon-button attention-dock-minimize"
              aria-label="Minimize requests"
              title="Minimize to a line, for the conversation's room"
              onClick={() => minimize(ordered.map((item) => item.attn_id))}
            >
              <ChevronDown size={15} aria-hidden="true" />
            </button>
          )}
          <button
            ref={expand}
            type="button"
            className="icon-button attention-dock-expand"
            aria-expanded={expanded}
            aria-controls={expanded ? `${ids}-all` : undefined}
            aria-label={expanded ? "Collapse Needs you" : "Show all requests"}
            title={
              expanded
                ? "Collapse Needs you (Esc)"
                : "Show all requests as cards"
            }
            onClick={() => setExpanded(!expanded)}
          >
            {expanded ? (
              <Minimize2 size={15} aria-hidden="true" />
            ) : (
              <Maximize2 size={15} aria-hidden="true" />
            )}
          </button>
        </span>
      </div>
      {expanded ? (
        <div
          className="attention-dock-all"
          id={`${ids}-all`}
          ref={revealFirstAnswers}
        >
          {expandedView?.()}
        </div>
      ) : (
        <div className="attention-dock-item" ref={dockArea}>
          <AttentionCard
            key={cardKey(shown)}
            item={shown}
            thread={threads.find((t) => t.id === shown.thread)}
            readOnly={readOnly}
            onRespond={onRespond}
            onDismiss={onDismiss}
            rpc={rpc}
            fail={fail}
            globalKeys
            keysEngaged={keysEngaged}
            obscured={obscured}
          />
        </div>
      )}
    </section>
  );
});

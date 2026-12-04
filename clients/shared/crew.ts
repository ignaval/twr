// The crew strip's words and order (CrewStrip.tsx), and the attention dock's order
// (AttentionDock.tsx): pure, so they are tested without a DOM. The thread cards (ThreadCard.tsx)
// and the inspector draw the same states with `statusIcon` (threadStatus.tsx).
import { attentionKindLabel } from "./connectivity";
import { auditingWords } from "./loops";
import type { Attention, Thread } from "./types";

/** What a worker is doing, as the crew strip sorts and words it. */
export type CrewKind =
  "waiting" | "working" | "failed" | "done" | "idle" | "parked";

export interface CrewState {
  kind: CrewKind;
  /** A few words for the chip: "needs you: permission", "working", "review round 2". */
  short: string;
  /** The chip's full accessible name: "web, needs you: permission". */
  label: string;
  /** A loop runs on it (the chip shows ↻). */
  loop: boolean;
}

/** A finished thread stays out of the `+N` fold this long after it last worked. */
export const RECENT_MS = 30 * 60_000;
/** The strip shows at least this many chips while there are threads to show, the most
 * recently active of the folded ones filling the row before anything folds. */
export const MIN_SHOWN = 3;

const WORKING = ["running", "background", "attached"];

/** The words for a request in a chip: "needs you: permission". */
function requestWords(item: Attention) {
  const kind = attentionKindLabel(item);
  const short =
    item.reason === "permission"
      ? "permission"
      : item.reason === "question"
        ? "question"
        : item.reason === "review" && !item.loop_setup
          ? "review"
          : kind.toLowerCase();
  return `needs you: ${short}`;
}

/** A worker's state for the crew strip: its requests first, then its status. */
export function crewState(
  thread: Thread,
  items: readonly Attention[],
): CrewState {
  const loopLine =
    typeof thread.loop_line === "string" && thread.loop_line
      ? thread.loop_line
      : "";
  const loop = !!thread.loop || !!loopLine;
  const make = (kind: CrewKind, short: string, detail = short): CrewState => ({
    kind,
    short,
    label: `${thread.name}, ${detail}`,
    loop,
  });
  if (items[0]) {
    const words = requestWords(items[0]);
    return make(
      "waiting",
      words,
      items.length > 1 ? `${words} (${items.length} requests)` : words,
    );
  }
  if (thread.status === "waiting") return make("waiting", "needs you");
  if (WORKING.includes(thread.status)) {
    const activity =
      auditingWords(thread) ||
      (typeof thread.activity === "string" ? thread.activity : "");
    const short = loopLine
      ? loopLine
      : thread.status === "attached"
        ? "attached"
        : thread.status === "background"
          ? "working in background"
          : "working";
    return make(
      "working",
      short,
      activity && activity !== short ? `${short}: ${activity}` : short,
    );
  }
  if (thread.status === "error" || thread.status === "failed")
    return make("failed", "failed");
  if (thread.status === "parked") return make("parked", "parked");
  if (thread.status === "done") return make("done", loopLine || "done");
  return make("idle", loopLine || "idle");
}

/** When this client first saw each thread in its present state, by thread id. */
const seenSince = new Map<string, { kind: CrewKind; since: number }>();

/**
 * Since when a thread is in the state it is in, for a box's "working · 4m": since this client
 * first saw it so (the hub's view has no time a turn or a request started), or, for a thread
 * at rest, since it last worked (`worked_at`), when its view says.
 */
export function stateSince(
  thread: Thread,
  kind: CrewKind,
  now = Date.now(),
): number {
  const seen = seenSince.get(thread.id);
  if (seen && seen.kind === kind) return seen.since;
  const rest =
    kind === "done" ||
    kind === "idle" ||
    kind === "failed" ||
    kind === "parked";
  const since = (rest && lastWorked(thread)) || now;
  seenSince.set(thread.id, { kind, since });
  return since;
}

/** A state's age in a few characters: "now", "45s", "4m", "2h", "3d". */
export function elapsedWords(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 10) return "now";
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  if (h < 48) return `${h}h`;
  return `${Math.floor(h / 24)}d`;
}

const RANK: Record<CrewKind, number> = {
  waiting: 0,
  working: 1,
  failed: 2,
  done: 3,
  idle: 4,
  parked: 5,
};

/** When a thread last worked (ms since the epoch), or 0 when its view does not say. */
export function lastWorked(thread: Thread): number {
  const at = Date.parse(String(thread.worked_at || thread.last_activity || ""));
  return Number.isFinite(at) ? at : 0;
}

export interface CrewEntry {
  thread: Thread;
  state: CrewState;
}

/**
 * The crew strip's chips in order, and the threads folded into its `+N` chip. Anything
 * waiting on you comes first, then working, then failed, then the rest (a thread that
 * finished within {@link RECENT_MS}, or one a loop runs on); each group keeps the hub's order.
 * Idle, parked and long-finished threads fold, unless fewer than {@link MIN_SHOWN} chips
 * would show: then the most recently active of them fill the row first.
 */
export function crewOrder(
  workers: readonly Thread[],
  attentionFor: (id: string) => readonly Attention[],
  now = Date.now(),
): { shown: CrewEntry[]; folded: CrewEntry[] } {
  const entries = workers.map((thread, index) => ({
    thread,
    state: crewState(thread, attentionFor(thread.id)),
    index,
  }));
  const active = (entry: (typeof entries)[number]) => {
    const { kind, loop } = entry.state;
    if (kind === "waiting" || kind === "working" || kind === "failed")
      return true;
    if (kind === "parked") return false;
    if (loop) return true;
    const worked = lastWorked(entry.thread);
    return kind === "done" && worked > 0 && now - worked <= RECENT_MS;
  };
  const byRank = (a: (typeof entries)[number], b: (typeof entries)[number]) =>
    RANK[a.state.kind] - RANK[b.state.kind] || a.index - b.index;
  const shown = entries.filter(active);
  const rest = entries
    .filter((entry) => !active(entry))
    .sort(
      (a, b) =>
        (a.state.kind === "parked" ? 1 : 0) -
          (b.state.kind === "parked" ? 1 : 0) ||
        lastWorked(b.thread) - lastWorked(a.thread) ||
        a.index - b.index,
    );
  const fill = rest.splice(0, Math.max(0, MIN_SHOWN - shown.length));
  const strip = ({ thread, state }: (typeof entries)[number]) => ({
    thread,
    state,
  });
  return {
    shown: [...shown, ...fill].sort(byRank).map(strip),
    folded: rest.sort(byRank).map(strip),
  };
}

/** How pressing an item is: what blocks an agent first (a permission or a question), then
 * the hub's confirmations and loops, then the rest (a finished turn to review, no internet). */
function urgency(item: Attention) {
  if (item.incomplete) return 3;
  if (item.proposal || item.loop_setup || item.loop_stuck) return 1;
  if (item.reason === "permission" || item.reason === "question") return 0;
  return 2;
}

/** The attention dock's items: the most urgent first, and within each kind the one waiting
 * longest (the hub lists its items oldest first). */
export function dockOrder(items: readonly Attention[]): Attention[] {
  return items
    .map((item, index) => ({ item, index }))
    .sort((a, b) => urgency(a.item) - urgency(b.item) || a.index - b.index)
    .map(({ item }) => item);
}

/** The item the dock shows after `items` changed: the one it showed (by id) when it is
 * still there, else the one now at its place. */
export function dockIndex(
  items: readonly Attention[],
  shownId: string | undefined,
  previous: number,
) {
  if (!items.length) return 0;
  const at = shownId ? items.findIndex((item) => item.attn_id === shownId) : -1;
  if (at >= 0) return at;
  return Math.min(Math.max(previous, 0), items.length - 1);
}

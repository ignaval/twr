import { outcomeOf, quietStepOf, type Outcome } from "./activity";
import type { HubEvent } from "./types";
export interface Block {
  id: string;
  kind: "user" | "assistant" | "tool" | "thinking" | "notice";
  text: string;
  detail?: string;
  seq: number;
  turn?: number;
  ts: string;
  /** Conservative identity cutoff. Unlike the first delta, turn.started survives
   * filtered history reads; a missing matching start leaves thread boxes neutral. */
  turnStartedAt?: string;
  pending?: boolean;
  about?: string;
  routine?: boolean;
  /** The hub says it is activity (`HubEvent.activity`). */
  activity?: boolean;
  /** The request it is about (`ext.twr.attn_id`). */
  attention?: string;
  /** What finished, for a card of its own (OutcomeCard.tsx). */
  outcome?: Outcome;
  /** What a prompt of the hub's own is, which folds to that line (activity.ts, quietStepOf). */
  step?: string;
  children?: Block[];
  /** `children` are a run of activity about any threads (activity.ts), not one thread's
   * routine updates. */
  fold?: "activity";
}
/** Presentation only: collapse token deltas and pair tool results. Authority and thread
 * state are exclusively the Rust fold and hub. Never infer permission decisions here. */
export function blocksOf(events: HubEvent[]): Block[] {
  const output: Block[] = [];
  const calls = new Map<string, Block>();
  const turnStarts = new Map<string, string>();
  let streaming: Block | undefined;
  for (const event of events) {
    const data = event.data || {};
    const turnKey = JSON.stringify([event.thread, event.turn]);
    const base = {
      id: event.id,
      seq: event.seq,
      turn: event.turn,
      ts: event.ts,
    };
    switch (event.kind) {
      case "turn.started":
        if (event.turn !== undefined) turnStarts.set(turnKey, event.ts);
        streaming = undefined;
        if (data.prompt)
          output.push({
            ...base,
            kind: data.from === "user" ? "user" : "notice",
            text: data.prompt,
            step: data.from === "user" ? undefined : quietStepOf(data),
          });
        break;
      case "agent.text":
        if (data.delta) {
          if (!streaming || streaming.turn !== event.turn) {
            streaming = {
              ...base,
              kind: "assistant",
              text: "",
              pending: true,
              turnStartedAt: turnStarts.get(turnKey),
            };
            output.push(streaming);
          }
          streaming.text += data.text || "";
        } else if (data.final && streaming && streaming.turn === event.turn) {
          if (data.text) {
            streaming.seq = event.seq;
            streaming.text = data.text;
          }
          streaming.pending = false;
          streaming = undefined;
        } else {
          if (streaming) streaming.pending = false;
          streaming = undefined;
          if (data.text)
            output.push({
              ...base,
              kind: "assistant",
              text: data.text,
              turnStartedAt: turnStarts.get(turnKey),
            });
        }
        break;
      case "agent.tool_call": {
        streaming = undefined;
        const block: Block = {
          ...base,
          kind: "tool",
          text: data.tool || "Tool",
          detail: data.input_summary || "",
          pending: true,
        };
        calls.set(data.call_id, block);
        output.push(block);
        break;
      }
      case "agent.tool_result": {
        const block = calls.get(data.call_id);
        if (block) {
          block.pending = false;
          if (data.ok === false) block.text += " · failed";
          block.detail += data.output_summary
            ? "\n\n" + data.output_summary
            : "";
        }
        break;
      }
      case "agent.thinking":
        if (data.text)
          output.push({ ...base, kind: "thinking", text: data.text });
        break;
      case "turn.ended":
        if (streaming) streaming.pending = false;
        streaming = undefined;
        for (const call of calls.values())
          if (call.turn === event.turn) call.pending = false;
        if (data.result === "interrupted")
          output.push({ ...base, kind: "notice", text: "Turn interrupted" });
        if (data.result === "error")
          output.push({
            ...base,
            kind: "notice",
            text:
              data.error || "This turn failed. Check the thread for details.",
          });
        break;
      case "conversation.update":
        if (data.text || data.summary || data.message)
          output.push({
            ...base,
            kind: "notice",
            text: data.text || data.summary || data.message,
            about: data.about_thread,
            routine: event.routine,
            activity: event.activity,
            attention: data.ext?.twr?.attn_id,
            outcome: outcomeOf(data),
          });
        break;
      case "context.compacting":
        output.push({ ...base, kind: "notice", text: "Compacting context…" });
        break;
      case "context.compacted":
        output.push({ ...base, kind: "notice", text: "Context compacted" });
        break;
      case "prompt.withdrawn":
        output.push({ ...base, kind: "notice", text: "Message taken back" });
        break;
      case "config.changed":
        if (data.key)
          output.push({ ...base, kind: "notice", text: configLine(data) });
        break;
    }
  }
  return output;
}
/** What was worked out of one list of events for reading aloud: its blocks (of all its
 * threads under "", else of one thread), and the message found for each seq read. A list is
 * never changed in place (`mergeEvents` makes a new one), so it is kept by the list itself
 * and goes with it. */
interface ReadingCache {
  blocks: Map<string, Block[]>;
  found: Map<string, Block | undefined>;
}
const readingCache = new WeakMap<HubEvent[], ReadingCache>();
function cacheOf(events: HubEvent[]) {
  let cache = readingCache.get(events);
  if (!cache) {
    cache = { blocks: new Map(), found: new Map() };
    readingCache.set(events, cache);
  }
  return cache;
}
/**
 * `blocksOf(events)`, or of one thread's events, worked out once per list: each utterance
 * read aloud asks again, and only a new event makes a new list. The blocks are shared: read
 * them, never change them.
 */
export function readingBlocks(events: HubEvent[], thread?: string): Block[] {
  const cache = cacheOf(events);
  const key = thread ?? "";
  let blocks = cache.blocks.get(key);
  if (!blocks) {
    blocks = blocksOf(
      thread === undefined || events.every((event) => event.thread === thread)
        ? events
        : events.filter((event) => event.thread === thread),
    );
    cache.blocks.set(key, blocks);
  }
  return blocks;
}
/**
 * The message a speaker says (its `reading` ids: thread and seq), from that thread's events as
 * they are on screen: the message whose final text has that seq, or the one being written
 * that the seq falls in. Undefined when it is not there (another thread's, or older than what
 * is loaded). Worked out once per list of events and seq (`readingBlocks`).
 */
export function readingBlock(
  events: HubEvent[],
  thread: string,
  seq: number,
): Block | undefined {
  if (!events.length) return undefined;
  const cache = cacheOf(events);
  const key = `${seq}\u0000${thread}`;
  if (cache.found.has(key)) return cache.found.get(key);
  const found = findReadingBlock(events, thread, seq);
  cache.found.set(key, found);
  return found;
}
function findReadingBlock(
  events: HubEvent[],
  thread: string,
  seq: number,
): Block | undefined {
  if (!events.some((event) => event.thread === thread)) return undefined;
  const blocks = readingBlocks(events, thread);
  let found = blocks.find(
    (block) => block.kind === "assistant" && block.seq === seq,
  );
  // Else the message the seq is a part of: one being written (from its first part on), or a
  // finished one whose parts came after the row before it. Never a message for a seq after
  // it: that one is not on screen yet.
  if (!found)
    for (const [index, block] of blocks.entries()) {
      if (block.kind !== "assistant") continue;
      const before = blocks[index - 1];
      const next = blocks[index + 1];
      if (
        block.pending
          ? block.seq <= seq && (!next || next.seq > seq)
          : !!before && before.seq < seq && seq < block.seq
      )
        found = block;
    }
  return found;
}
/**
 * The words of the message a speaker says (`readingBlock`), as plain text for the voice dock
 * when the speaker doesn't say its sentence.
 */
export function readingWords(
  events: HubEvent[],
  thread: string,
  seq: number,
): string | undefined {
  const found = readingBlock(events, thread, seq);
  if (!found) return undefined;
  const text = found.text
    .replace(/```[\s\S]*?(```|$)/g, " code ")
    .replace(/`([^`]*)`/g, "$1")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/<\/?thread[^>]*>/g, " ")
    .replace(/[*_#>~|]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  return text
    ? `“${text.length > 160 ? text.slice(0, 159) + "…" : text}”`
    : undefined;
}
/** A `config.changed` (a key of config.toml set through the hub) as the TUI's hub line says
 * it (`ConfigChanged::line`): `Set tui.suggest = false (was true) (by you); takes effect
 * now`. `orchestrator.access`'s effect may come as the hub's `restart` word. */
function configLine(data: Record<string, any>): string {
  const text = (value: unknown) => JSON.stringify(value) ?? "null";
  const was = data.before == null ? "unset" : text(data.before);
  const by = data.by === "user" ? " (by you)" : "";
  const effect =
    data.effect === "now" || !data.effect
      ? "now"
      : data.effect === "after_turn"
        ? "when the orchestrator's turn ends"
        : data.effect === "none"
          ? "the next time the orchestrator starts"
          : String(data.effect);
  return `Set ${data.key} = ${text(data.value)} (was ${was})${by}; takes effect ${effect}`;
}
export interface RoutineRun {
  thread: string;
  events: HubEvent[];
  live: boolean;
}
export function routineRuns(events: HubEvent[]): RoutineRun[] {
  const runs: RoutineRun[] = [];
  const open = new Map<string, RoutineRun>();
  for (const event of events) {
    if (event.kind !== "conversation.update" || !event.data.about_thread)
      continue;
    const thread = event.data.about_thread;
    if (!event.routine) {
      const run = open.get(thread);
      if (run) run.live = false;
      open.delete(thread);
      continue;
    }
    let run = open.get(thread);
    if (!run) {
      run = { thread, events: [], live: true };
      runs.push(run);
      open.set(thread, run);
    }
    run.events.push(event);
  }
  return runs;
}
/** Fold only updates already classified by Rust. Non-routine requests keep their place. */
export function foldRoutineBlocks(
  blocks: Block[],
  events: HubEvent[],
  summaries: import("./assistance").Summary[],
): Block[] {
  const groups = new Map<
    number,
    { newest: number; blocks: Block[]; text: string }
  >();
  const bySeq = new Map(blocks.map((block) => [block.seq, block]));
  for (const run of routineRuns(events)) {
    const entries = run.events
      .map((event) => bySeq.get(event.seq))
      .filter((block): block is Block => !!block);
    if (!entries.length) continue;
    const covered = new Set(run.events.map((event) => event.seq));
    const summary = summaries.findLast(
      (value) =>
        value.thread === run.thread &&
        value.covers_in === events[0]?.thread &&
        value.covers != null &&
        covered.has(value.covers),
    );
    const newest = entries.at(-1)!;
    const group = {
      newest: newest.seq,
      blocks: entries,
      text: summary?.summary || newest.text,
    };
    for (const entry of entries) groups.set(entry.seq, group);
  }
  return blocks.flatMap((block) => {
    const group = groups.get(block.seq);
    if (!group) return [block];
    if (group.newest !== block.seq) return [];
    return [
      {
        ...block,
        id: "routine:" + group.blocks[0].id,
        text: group.text,
        children: group.blocks,
      },
    ];
  });
}
/** A message's time: the time alone today, with the day before that, and with the year
 * for another year's messages. */
export function messageTime(ts: string, now = new Date()): string {
  const date = new Date(ts);
  if (Number.isNaN(date.getTime())) return "";
  const time: Intl.DateTimeFormatOptions = {
    hour: "2-digit",
    minute: "2-digit",
  };
  if (date.toDateString() === now.toDateString())
    return date.toLocaleTimeString([], time);
  return date.toLocaleString([], {
    ...time,
    month: "short",
    day: "numeric",
    ...(date.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }),
  });
}
export function mergeEvents(
  current: HubEvent[],
  incoming: HubEvent[],
): HubEvent[] {
  if (!incoming.length) return current;
  if (!current.length) return incoming;
  if (
    current[current.length - 1].seq < incoming[0].seq &&
    incoming.every((e, i) => i === 0 || e.seq > incoming[i - 1].seq)
  )
    return [...current, ...incoming];
  const map = new Map(current.map((e) => [e.seq, e]));
  for (const event of incoming) map.set(event.seq, event);
  return [...map.values()].sort((a, b) => a.seq - b.seq);
}

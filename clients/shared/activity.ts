// The orchestrator's conversation as a decision feed: what you said and its replies, what
// needs you and what finished keep their size; every other update is activity and folds into
// one quiet line, whichever threads it is about. The hub says which is which (`activity`,
// `routine`): nothing here reads an update's text to decide. Pure, so it is tested without a
// DOM; ActivityFold.tsx and OutcomeCard.tsx draw it.
import type { Summary } from "./assistance";
import { plainText } from "./plainText";
import type { HubRequest, Json } from "./types";
import type { Block } from "./transcript";

/** Something that finished (`ext.twr.outcome`): a thread's branch landed, or a request closed. */
export type Outcome =
  | {
      kind: "landed";
      thread: string;
      name: string;
      base: string;
      commit?: string;
      commit_count?: number;
      files?: number;
    }
  | { kind: "request"; request: HubRequest };

/** An update's outcome, when it is one this app can draw. A loop's own `outcome` is a word,
 * and one from a newer hub may be of another kind: those stay text. */
export function outcomeOf(data: Json): Outcome | undefined {
  const outcome = data?.ext?.twr?.outcome;
  if (!outcome || typeof outcome !== "object") return undefined;
  if (outcome.kind === "landed" && outcome.name && outcome.base) return outcome;
  if (outcome.kind === "request" && outcome.request?.title) return outcome;
  return undefined;
}

/** The step of a loop a thread's turn runs for the hub: "Review loop · scope". From the
 * event's `ext.twr.loop`, else from the prompt's own first line (`[twr loop <id> <step>]`). */
export function loopStepOf(data: Json): string | undefined {
  const text = typeof data?.prompt === "string" ? data.prompt : "";
  const said = /^\[twr loop \S+ ([^\]\n]+)\]/.exec(text)?.[1].trim();
  const loop = data?.ext?.twr?.loop;
  const step =
    said ||
    (loop && typeof loop === "object" && typeof loop.step === "string"
      ? loop.step
      : "");
  if (!step) return undefined;
  const kind =
    loop && typeof loop === "object" && typeof loop.kind === "string"
      ? loop.kind
      : // Steps only an implementation loop has (twr-tui `implementation_step`).
        /^(plan|implement|commit|triage p1)( correction)?$/.test(step)
        ? "implement"
        : "review";
  return `${kind === "implement" ? "Implementation" : "Review"} loop · ${step.replace(/_/g, " ")}`;
}

/** The words a prompt the hub wrote folds to: the loop's step it asks for ([`loopStepOf`]), or
 * a notice to the orchestrator (`ext.twr.notice`). You see what a notice is about as the hub's
 * own update; its text is instructions to the model. */
export function quietStepOf(data: Json): string | undefined {
  return (
    loopStepOf(data) ??
    (data?.ext?.twr?.notice === true
      ? "Hub update to the orchestrator"
      : undefined)
  );
}

export const plural = (count: number, one: string, many = one + "s") =>
  `${count} ${count === 1 ? one : many}`;

/** Whether a block folds as activity: the hub says it is, and it is about no request that
 * still waits on you (`open`, the open items' ids): that one keeps its size until answered. */
export function isActivity(block: Block, open: ReadonlySet<string>) {
  return (
    block.kind === "notice" &&
    !block.children &&
    !block.outcome &&
    (!!block.activity || !!block.routine) &&
    !(block.attention && open.has(block.attention))
  );
}

/** Folds each run of consecutive activity into one block holding its lines (`children`). Its
 * id is its first line's, so a run that grows as updates come stays the same row. */
export function foldActivity(
  blocks: readonly Block[],
  open: ReadonlySet<string>,
): Block[] {
  const out: Block[] = [];
  let run: Block[] = [];
  const close = () => {
    if (!run.length) return;
    const last = run[run.length - 1];
    out.push({
      ...last,
      id: "activity:" + run[0].id,
      about: undefined,
      text: run.map((block) => plainText(block.text)).join("\n"),
      fold: "activity",
      children: run,
    });
    run = [];
  };
  for (const block of blocks) {
    if (isActivity(block, open)) {
      run.push(block);
      continue;
    }
    close();
    out.push(block);
  }
  close();
  return out;
}

/** How many threads a fold's line names before it counts the rest. */
export const NAMED = 3;

/** The threads a run of activity is about, by id, in the order they first come. */
export function activityThreads(children: readonly Block[]): string[] {
  return [
    ...new Set(children.flatMap((block) => (block.about ? [block.about] : []))),
  ];
}

/** A fold's line: "6 updates · api, web"; a single update is its own line. `name` is a
 * thread's name, or undefined for one that is gone. */
export function activityWords(
  children: readonly Block[],
  name: (id: string) => string | undefined,
): string {
  if (children.length === 1) return plainText(children[0].text);
  const names = activityThreads(children).flatMap((id) => name(id) || []);
  const rest = names.length - NAMED;
  const listed = [
    ...names.slice(0, NAMED),
    ...(rest > 0 ? [`${rest} more`] : []),
  ].join(", ");
  return plural(children.length, "update") + (listed ? ` · ${listed}` : "");
}

/** Each thread's latest small-model summary that covers a line of this run. */
export function activitySummaries(
  children: readonly Block[],
  summaries: readonly Summary[],
  conversation: string | undefined,
): { thread: string; summary: string }[] {
  const seqs = new Map<string, Set<number>>();
  for (const block of children) {
    if (!block.about) continue;
    if (!seqs.has(block.about)) seqs.set(block.about, new Set());
    seqs.get(block.about)!.add(block.seq);
  }
  return [...seqs].flatMap(([thread, covered]) => {
    const found = summaries.findLast(
      (value) =>
        value.thread === thread &&
        value.covers_in === conversation &&
        value.covers != null &&
        covered.has(value.covers) &&
        !!value.summary,
    );
    return found ? [{ thread, summary: found.summary! }] : [];
  });
}

/** What landed, after the name: "3 commits · 5 files". */
export function landedCounts(outcome: {
  commit_count?: number;
  files?: number;
}): string[] {
  return [
    ...(outcome.commit_count ? [plural(outcome.commit_count, "commit")] : []),
    ...(outcome.files ? [plural(outcome.files, "file")] : []),
  ];
}

/** How a request ended, in words. */
export const requestEnding = (state: HubRequest["state"]) =>
  state === "done"
    ? "Done"
    : state === "open_points"
      ? "Done with open points"
      : state === "dropped"
        ? "Dropped"
        : "Open";

// Briefings (docs/voice.md#briefings): "Catch me up" and "What needs me", answered by the hub
// without a model (`briefing`). The app shows each as a block in the orchestrator's
// conversation, kept for this session only (never sent to the hub or the orchestrator) and
// only while that conversation lasts (a reset or switch of the orchestrator ends it), and
// reads it aloud on this device, even with live reading off: the summary, then a line
// per worker. Pure helpers, tested without a DOM; BriefingBlock.tsx draws it.
import type {
  Briefing,
  BriefingKind,
  BriefingLine,
  BriefingState,
} from "./types";

/** One briefing asked for in this session, as the conversation shows it. */
export interface LocalBriefing {
  id: string;
  kind: BriefingKind;
  /** The workspace it is about (the conversation shows its own only). */
  workspace: string;
  /** The orchestrator thread whose conversation it was asked in: it belongs to that
   * conversation, and goes once a reset or switch starts another (`conversationEnded`).
   * Undefined when the workspace had no orchestrator then. */
  orchestrator?: string;
  /** When it was asked (RFC 3339): it sits in the conversation at that time. */
  at: string;
  /** The hub's answer, once it came. */
  briefing?: Briefing;
  error?: string;
}

/** What asked for it, in the person's words: the block's heading. */
export const briefingAsk: Record<BriefingKind, string> = {
  catch_up: "Catch me up",
  needs_me: "What needs me?",
};

/** Each state in a word, beside its icon (never colour alone). */
export const briefingStateWords: Record<BriefingState, string> = {
  waiting: "Needs you",
  working: "Working",
  failed: "Failed",
  finished: "Finished",
  idle: "Idle",
};

/** What is said, in order: the summary first, then each line. Index 0 is the summary,
 * line `i` is index `i + 1` (`readingLine`). `trusted` (spoken approvals are on): only the
 * hub's own words are said, never a worker's report (it stays on screen), so nothing read
 * aloud can pass for an answer (docs/voice.md#briefings). */
export function briefingSpeech(
  briefing: Briefing,
  options: { trusted?: boolean } = {},
): string[] {
  return [
    briefing.summary,
    ...briefing.lines.map((line) =>
      options.trusted
        ? trustedWords(line)
        : line.state === "idle" && !line.thread
          ? idleWords(line)
          : line.text,
    ),
  ];
}

/** A line in the hub's own words: its `spoken`; from an older hub without it, the line with
 * no report (a finished worker's "web finished: …" said "web finished."). */
function trustedWords(line: BriefingLine) {
  if (typeof line.spoken === "string") return line.spoken;
  if (line.state === "idle" && !line.thread) return idleWords(line);
  if (line.state === "finished") {
    const cut = line.text.indexOf(":");
    return cut < 0 ? line.text : `${line.text.slice(0, cut).trimEnd()}.`;
  }
  return line.text;
}

/** "+4 idle" said as words. */
function idleWords(line: BriefingLine) {
  const count =
    line.count ?? Number(/^\+?(\d+)/.exec(line.text.trim())?.[1] || NaN);
  if (!Number.isFinite(count)) return line.text;
  return count === 1 ? "One more is idle." : `${count} more are idle.`;
}

/** The line of the briefing being said now, from what is being read (`index` as
 * `briefingSpeech` counts): undefined while the summary is said. */
export function readingLine(index: number | undefined): number | undefined {
  return index === undefined || index < 1 ? undefined : index - 1;
}

/** A line's words as its row shows them: its worker's name is in the row's tag already. */
export function lineWords(line: BriefingLine): string {
  const name = line.thread_name;
  const text = line.text.trim();
  if (name && text.startsWith(name + " ")) {
    const rest = text.slice(name.length + 1);
    return rest.charAt(0).toUpperCase() + rest.slice(1);
  }
  if (name && text.startsWith(name + "'s ")) return text;
  return text;
}

/** The kind a phrase said alone asks for, if it is one. */
export function briefingWord(kind: "catchUp" | "needsMe"): BriefingKind {
  return kind === "catchUp" ? "catch_up" : "needs_me";
}

let counter = 0;
/** A briefing just asked for in a workspace's orchestrator conversation (`orchestrator`, its
 * thread's id), waiting for the hub's answer. */
export function askBriefing(
  kind: BriefingKind,
  where: { workspace: string; orchestrator?: string },
  now = new Date(),
): LocalBriefing {
  return {
    id: `briefing-${now.getTime()}-${++counter}`,
    kind,
    workspace: where.workspace,
    ...(where.orchestrator ? { orchestrator: where.orchestrator } : {}),
    at: now.toISOString(),
  };
}

/** How many briefings the conversation keeps (the oldest go). */
export const BRIEFINGS_KEPT = 20;

/** The session's briefings with `next` added or replaced, newest last. */
export function withBriefing(
  list: readonly LocalBriefing[],
  next: LocalBriefing,
): LocalBriefing[] {
  const others = list.filter((b) => b.id !== next.id);
  return [...others, next]
    .sort((a, b) => a.at.localeCompare(b.at))
    .slice(-BRIEFINGS_KEPT);
}

/** `next` in place of the briefing of its id, only if that one is still kept: an answer that
 * comes after its conversation ended (or after it was dropped as the oldest) adds nothing. */
export function updateBriefing(
  list: readonly LocalBriefing[],
  next: LocalBriefing,
): readonly LocalBriefing[] {
  return list.some((b) => b.id === next.id) ? withBriefing(list, next) : list;
}

/** The briefings a workspace's orchestrator conversation shows: those asked in it. */
export function briefingsOf(
  list: readonly LocalBriefing[],
  workspace: string,
  orchestrator: string | undefined,
): LocalBriefing[] {
  return list.filter(
    (b) => b.workspace === workspace && b.orchestrator === orchestrator,
  );
}

/** Where the orchestrator conversation on screen is: its hub, workspace and thread. */
export interface BriefingConversation {
  host: string;
  workspace: string;
  orchestrator?: string;
}

/**
 * The orchestrator thread whose conversation ended between `before` and `now`, if one did: on
 * the same hub and workspace, another orchestrator thread took over (a reset, `/clear`, or a
 * switch with `twr orchestrator use`, from this client or another). Another hub or workspace
 * ends nothing (its conversation is still there to go back to), and neither does a moment
 * with no orchestrator known (a view being loaded): only a thread replacing another does.
 */
export function conversationEnded(
  before: BriefingConversation | undefined,
  now: BriefingConversation,
): string | undefined {
  if (
    before?.orchestrator &&
    now.orchestrator &&
    before.host === now.host &&
    before.workspace === now.workspace &&
    before.orchestrator !== now.orchestrator
  )
    return before.orchestrator;
  return undefined;
}

/** The session's briefings without those of an orchestrator conversation that ended. */
export function withoutConversation(
  list: readonly LocalBriefing[],
  orchestrator: string,
): readonly LocalBriefing[] {
  return list.some((b) => b.orchestrator === orchestrator)
    ? list.filter((b) => b.orchestrator !== orchestrator)
    : list;
}

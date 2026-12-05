// Briefings (docs/voice.md#briefings): "Catch me up" and "What needs me", answered by the hub
// without a model (`briefing`). The app shows each as a block in the orchestrator's
// conversation, kept for this session only (never sent to the hub or the orchestrator),
// and reads it aloud on this device, even with live reading off: the summary, then a line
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
/** A briefing just asked for, waiting for the hub's answer. */
export function askBriefing(
  kind: BriefingKind,
  workspace: string,
  now = new Date(),
): LocalBriefing {
  return {
    id: `briefing-${now.getTime()}-${++counter}`,
    kind,
    workspace,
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

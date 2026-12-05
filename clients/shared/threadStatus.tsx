import {
  AlertCircle,
  CheckCircle2,
  CirclePause,
  Circle,
  RefreshCw,
  XCircle,
} from "lucide-react";
import type { CrewState } from "./crew";

/** A thread status's shape, so that it never rests on colour alone: a breathing dot while it
 * works, a warning while it waits on you, a check when done, a cross when it failed and a
 * ring otherwise. The thread cards, the inspector and the crew strip draw it. */
export const statusIcon = (status: string) =>
  status === "running" || status === "background" ? (
    <span className="working-dot" />
  ) : status === "waiting" ? (
    <AlertCircle size={12} />
  ) : status === "done" ? (
    <CheckCircle2 size={12} />
  ) : status === "error" || status === "failed" ? (
    <XCircle size={12} />
  ) : (
    <Circle size={10} />
  );

/** A crew state's shape (the crew chips, a worker's box and its drawer), so a narrow strip
 * that leaves out the words still tells states apart: a warning while it waits on you, ↻
 * while a loop runs on it, ⏸ parked, else its status's. */
export const crewIcon = (state: CrewState) =>
  state.kind === "waiting" ? (
    <AlertCircle size={12} />
  ) : state.loop && state.kind !== "failed" ? (
    <RefreshCw size={11} />
  ) : state.kind === "parked" ? (
    <CirclePause size={12} />
  ) : (
    statusIcon(state.kind === "working" ? "running" : state.kind)
  );

/** A thread's git state in a line: its branch, `*` with uncommitted changes, and how far it
 * is ahead of and behind its upstream. Undefined without a git snapshot. The inspector
 * shows it (the thread cards leave it out). */
export function gitWords(thread: {
  git?: unknown;
  git_snapshot?: unknown;
}): string | undefined {
  const git = (thread.git || thread.git_snapshot) as
    | {
        branch?: string;
        dirty_files?: number;
        ahead?: number;
        behind?: number;
      }
    | null
    | undefined;
  if (!git || typeof git !== "object") return undefined;
  return [
    git.branch || "detached",
    git.dirty_files ? " *" : "",
    git.ahead ? ` +${git.ahead}` : "",
    git.behind ? ` −${git.behind}` : "",
  ].join("");
}

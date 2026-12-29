import { plural } from "./activity";
import { HUB_THREAD } from "./connectivity";
import { boxAway } from "./loops";
import type { Attention, Json, LandBrief, LandItem, Thread } from "./types";

/** How many commit subjects a land card shows before the rest fold. */
export const LAND_COMMITS = 5;

/** The land card an item is (`thread.land` raised it): the hub's own question, with what
 * landing would merge. Undefined for any other item, and for one that says nothing of its
 * threads: that is shown as an ordinary question, with the hub's own summary. */
export function landOf(
  item: Pick<Attention, "thread" | "reason" | "options" | "land" | "ext">,
): LandBrief | undefined {
  const brief: LandBrief | undefined = item.land ?? item.ext?.twr?.land;
  if (
    item.thread !== HUB_THREAD ||
    item.reason !== "question" ||
    !item.options?.includes("Land") ||
    !Array.isArray(brief?.threads) ||
    !brief.threads.length ||
    !brief.threads.every((t) => t?.name && t.branch && t.base)
  )
    return undefined;
  return brief;
}

/** "Land api on main?", "Land api and web on main?", "Land 4 threads?". */
export function landTitle({ threads }: LandBrief): string {
  const names = threads.map((thread) => thread.name);
  const who =
    names.length > 3
      ? plural(names.length, "thread")
      : names.length > 1
        ? names.slice(0, -1).join(", ") + " and " + names.at(-1)
        : names[0];
  const bases = new Set(threads.map((thread) => thread.base));
  return bases.size === 1
    ? `Land ${who} on ${threads[0].base}?`
    : `Land ${who}?`;
}

/** "23 commits", "5 files"; the +/- counts are drawn beside them. */
export function landCounts(item: LandItem): string[] {
  return [
    plural(item.commit_count, "commit"),
    ...(item.files == null ? [] : [plural(item.files, "file")]),
  ];
}

const gitOf = (thread: Thread): Json => thread.git || thread.git_snapshot;

/** The base a thread's work can land on (`thread.land`): it works in a worktree of its own
 * on a branch with commits its base lacks, has nothing uncommitted, is idle, and that base is
 * a local branch. The hub checks all of it again, and says no where this did not. */
export function landableOn(thread: Thread | undefined): string | undefined {
  if (!thread || thread.is_orchestrator || thread.parked) return undefined;
  if (!["idle", "done"].includes(thread.status)) return undefined;
  if (thread.current_turn != null || thread.loop || boxAway(thread))
    return undefined;
  const git = gitOf(thread);
  const base = localBranch(git?.base);
  if (!git || !git.branch || !base) return undefined;
  if (!(Number(git.base_ahead) > 0) || Number(git.dirty_files) > 0)
    return undefined;
  return base !== git.branch ? base : undefined;
}

/** The name of a base twr can move, or undefined for a remote's branch, another ref, or a
 * commit. The hub says `refs/heads/main` for the branch a worktree was made from, and a
 * project's `base` as the config has it (`main`). */
function localBranch(base: unknown): string | undefined {
  if (typeof base !== "string") return undefined;
  const branch = base.match(/^refs\/heads\/(.+)$/);
  if (branch) return branch[1];
  return !base ||
    base === "HEAD" ||
    /^(origin|upstream|refs)\//.test(base) ||
    /^[0-9a-f]{7,64}$/.test(base)
    ? undefined
    : base;
}

/** The base a thread's work is on: it landed, and nothing it did since is left to land, as far
 * as its worktree could be read (`landed_on` in the TUI). */
export function landedOn(thread: Thread | undefined): string | undefined {
  const base = (thread?.landed as Json)?.base;
  if (!thread || typeof base !== "string" || !base) return undefined;
  const git = gitOf(thread);
  return git?.base_ahead === 0 && !(Number(git.dirty_files) > 0)
    ? base
    : undefined;
}

/** A thread the hub did not land, and its sentence saying why. */
export interface LandRefusal {
  thread: string;
  name: string;
  why: string;
}

/** What answering Land did not land (`attention.resolved` with `ext.twr.landed.refused`), for
 * the card `attnId`. */
export function refusedLandings(
  event: { kind?: string; data?: Json } | undefined,
): { attnId: string; refused: LandRefusal[] } | undefined {
  if (event?.kind !== "attention.resolved") return undefined;
  const refused = event.data?.ext?.twr?.landed?.refused;
  if (!Array.isArray(refused)) return undefined;
  const lines = refused.filter((r) => r?.thread && r.why);
  return lines.length
    ? {
        attnId: String(event.data?.attn_id || ""),
        refused: lines.map(({ thread, name, why }) => ({
          thread,
          name: name || thread,
          why,
        })),
      }
    : undefined;
}

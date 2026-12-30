// The live view comes whole with each change (a worker's status, its clock), every thread a
// new object. The conversation (memoized, Conversation.tsx) draws threads by what does not
// change with their work: names, colours, which thread a `<thread>` section names. Their
// status reaches the worker boxes through WorkerBoxContext (WorkerBox.tsx). So it gets the
// same list until one of those fields changes, and a status tick redraws only the boxes.
import { useMemo } from "react";
import type { Thread } from "./types";

/** What of a thread the conversation draws with. */
export function drawnFields(thread: Thread | undefined) {
  return thread
    ? [
        thread.id,
        thread.name,
        thread.aliases,
        thread.former_names,
        thread.created_at,
        thread.accent,
        thread.is_orchestrator,
        thread.stopped,
      ]
    : null;
}

/** `threads`, the same array until a thread is added, removed or drawn differently. */
export function useStableThreads(threads: Thread[]): Thread[] {
  const key = JSON.stringify(threads.map(drawnFields));
  // eslint-disable-next-line react-hooks/exhaustive-deps
  return useMemo(() => threads, [key]);
}

/** `thread`, the same object until it is another or drawn differently. */
export function useStableThread(thread: Thread | undefined) {
  const key = JSON.stringify(drawnFields(thread));
  // eslint-disable-next-line react-hooks/exhaustive-deps
  return useMemo(() => thread, [key]);
}

/** A list of strings, the same array while it says the same. */
export function useStableList<T extends string>(
  list: readonly T[] | undefined,
) {
  const key = JSON.stringify(list || []);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  return useMemo(() => list, [key]);
}

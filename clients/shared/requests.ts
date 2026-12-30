import { useCallback, useEffect, useRef, useState } from "react";
import type { DesktopEvent, HubRequest, Json, Thread } from "./types";

/** A thread of an open request, as the strip shows it. */
export interface RequestThread {
  id: string;
  name: string;
  /** Its status now (the live view's), else as the hub last listed it. */
  status: string;
  /** The live view's thread; absent once it is gone (trashed). */
  thread?: Thread;
}
export interface OpenRequest {
  id: string;
  title: string;
  threads: RequestThread[];
}

/** The open requests of what `request.list` answered (or a view's `requests`), oldest first,
 * with each thread's name and status as the live view has them. */
export function openRequestsOf(
  requests: readonly HubRequest[] | undefined,
  threads: readonly Thread[],
): OpenRequest[] {
  const live = new Map(threads.map((thread) => [thread.id, thread]));
  return (requests || [])
    .filter((request) => request?.id && request.state === "open")
    .map((request) => ({
      id: request.id,
      title: String(request.title || "").trim() || "Untitled request",
      threads: (request.threads || []).map(({ thread: id, name, status }) => {
        const thread = live.get(id);
        return {
          id,
          name: thread?.name || name || id,
          status: thread?.status || status || "idle",
          thread,
        };
      }),
    }));
}

/** Whether a message from the hub changes the requests (`request.opened`, `.linked`,
 * `.closed` on its control stream). */
export const changesRequests = (event: DesktopEvent) =>
  event.type === "control" &&
  typeof event.event?.kind === "string" &&
  event.event.kind.startsWith("request.");

/** The requests in what `request.list` answered; undefined when it is no such answer (an
 * older host answers an unknown call with something else). */
export const requestsIn = (answer: Json): HubRequest[] | undefined =>
  Array.isArray(answer?.requests) ? answer.requests : undefined;

/** Several request events come together (opened, then linked twice): one read for them. */
const SETTLE_MS = 80;

/**
 * The hub's requests (`request.list`): read as the connection comes up and again on each
 * `request.*` event or a resync. Undefined until the hub has answered, and for a hub
 * without requests (or a device that may not read them): the app shows nothing then, as
 * before. `view` is a view's own `requests`, used instead when an engine sends them.
 */
export function useRequests({
  scope,
  connected,
  rpc,
  onEvent,
  view,
}: {
  /** The hub and workspace: another one's requests are never shown. */
  scope: string;
  connected: boolean;
  rpc: (method: string, params?: Json) => Promise<Json>;
  onEvent: (read: (event: DesktopEvent) => void) => () => void;
  view?: HubRequest[];
}): { requests: HubRequest[] | undefined; refresh: () => void } {
  const [read, setRead] = useState<{ scope: string; requests: HubRequest[] }>();
  /** Only the latest read's answer counts. */
  const latest = useRef(0);
  const inView = !!view;
  const refresh = useCallback(() => {
    if (inView) return;
    const mine = ++latest.current;
    void rpc("request.list")
      .then((answer) => {
        const requests = requestsIn(answer);
        if (mine === latest.current)
          setRead(requests ? { scope, requests } : undefined);
      })
      // Not known here, or not this time: what was read stays until the next event.
      .catch(() => {});
  }, [rpc, scope, inView]);
  useEffect(() => {
    if (!connected || inView) return;
    refresh();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const stop = onEvent((event) => {
      if (
        !changesRequests(event) &&
        !(event.type === "resync" && event.scope !== "terminal")
      )
        return;
      clearTimeout(timer);
      timer = setTimeout(refresh, SETTLE_MS);
    });
    return () => {
      stop();
      clearTimeout(timer);
      latest.current++;
    };
  }, [connected, inView, refresh, onEvent]);
  return {
    requests: view ?? (read?.scope === scope ? read.requests : undefined),
    refresh,
  };
}

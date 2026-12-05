import { useEffect, useRef, type RefObject } from "react";
import {
  announce,
  attentionAnnouncement,
  prepareAnnouncer,
  turnAnnouncement,
} from "./a11y";
import type { Command } from "./commands";
import { isOffline } from "./connectivity";
import { connectionWords } from "./errors";
import { boxWaits, endedLoops } from "./loops";
import type { HubEvent, Json, Thread, ViewState } from "./types";
import { labelOf } from "./workspaceTree";

/** Screen-reader announcements. The transcript itself is not a live region, so
 * streaming output never floods the reader; only state changes are spoken: the
 * connection, new requests, loops that end or wait on their box, a turn that ends in the
 * conversation shown, and a form's command done. */
export function useAnnouncements({
  connected,
  connecting,
  connectionError,
  workspace,
  listingRef,
  view,
  events,
  transcriptLoading,
  target,
  destination,
  result,
  operation,
}: {
  connected: boolean;
  connecting: boolean;
  connectionError: string;
  workspace: string;
  listingRef: RefObject<Json[]>;
  view: ViewState;
  events: HubEvent[];
  transcriptLoading: boolean;
  target?: Thread;
  destination?: string;
  result?: Json;
  operation?: Command;
}) {
  useEffect(() => prepareAnnouncer(), []);
  // Screen-reader announcements. The transcript itself is not a live region, so
  // streaming output never floods the reader; only state changes are spoken.
  const connectionAnnounced = useRef("");
  useEffect(() => {
    if (connecting) return;
    const key = workspace + ":" + connected;
    const previous = connectionAnnounced.current;
    if (key === previous) return;
    connectionAnnounced.current = key;
    if (connected)
      announce(`Connected to ${labelOf(listingRef.current, workspace)}`);
    else if (previous)
      announce(
        `Disconnected from ${labelOf(listingRef.current, workspace)}${connectionError ? ". " + connectionWords(connectionError).text : ""}`,
      );
    else if (connectionError)
      announce(
        `Could not connect to ${labelOf(listingRef.current, workspace)}. ${connectionWords(connectionError).text}`,
      );
  }, [connected, connecting, workspace]);
  const knownAttention = useRef<{ workspace: string; ids: Set<string> }>(
    undefined,
  );
  useEffect(() => {
    if (!connected) return;
    const ids = new Set(view.attention.map((item) => item.attn_id));
    const known = knownAttention.current;
    knownAttention.current = { workspace, ids };
    if (!known || known.workspace !== workspace) return;
    const fresh = view.attention.filter((item) => !known.ids.has(item.attn_id));
    for (const item of fresh.slice(0, 3))
      announce(
        attentionAnnouncement({
          reason: item.reason,
          loop_setup: item.loop_setup === true,
          loop_stuck: item.loop_stuck === true,
          offline: isOffline(item),
          summary: item.summary,
          threadName: view.threads.find((t) => t.id === item.thread)?.name,
        }),
      );
    if (fresh.length > 3)
      announce(`${fresh.length - 3} more requests need you`);
  }, [view.attention, connected, workspace]);
  // A loop that ends is said, as a new request is: in any thread, not only the one shown.
  const knownLoops = useRef<{ workspace: string; ids: Map<string, string> }>(
    undefined,
  );
  useEffect(() => {
    if (!connected) return;
    const known = knownLoops.current;
    const { said, known: ids } = endedLoops(
      known?.workspace === workspace ? known.ids : undefined,
      view.threads,
    );
    knownLoops.current = { workspace, ids };
    for (const words of said.slice(0, 3)) announce(words);
  }, [view.threads, connected, workspace]);
  // A loop that starts or stops waiting on its thread's remote box is said once, in any
  // thread: the loop line and the inspector show it, in words.
  const knownBoxWaits = useRef<{
    workspace: string;
    ids: Map<string, string>;
  }>(undefined);
  useEffect(() => {
    if (!connected) return;
    const known = knownBoxWaits.current;
    const { said, known: ids } = boxWaits(
      known?.workspace === workspace ? known.ids : undefined,
      view.threads,
    );
    knownBoxWaits.current = { workspace, ids };
    for (const words of said.slice(0, 3)) announce(words);
  }, [view.threads, connected, workspace]);
  const turnBaseline = useRef<{ thread?: string; end?: string }>({});
  useEffect(() => {
    const end = events.findLast((event) => event.kind === "turn.ended");
    const id = end ? end.id || String(end.seq) : undefined;
    const baseline = turnBaseline.current;
    turnBaseline.current = { thread: target?.id, end: id };
    if (
      transcriptLoading ||
      !end ||
      baseline.thread !== target?.id ||
      baseline.end === id
    )
      return;
    announce(
      turnAnnouncement(
        destination ? target?.name || "Thread" : "Orchestrator",
        end.data?.result,
      ),
    );
  }, [events, transcriptLoading, target?.id]);
  useEffect(() => {
    if (result !== undefined && operation) announce(`${operation.title}: done`);
  }, [result]);
}

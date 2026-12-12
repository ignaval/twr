import { useEffect, useRef, useState } from "react";
import type { Rpc } from "./appHelpers";
import type { Briefing, ViewState } from "./types";

export function recapMode(minutes: number) {
  if (minutes < 5) return;
  return minutes < 20 ? "folded" : minutes < 60 ? "summary" : "expanded";
}

// Compare worker progress, not the hub's event counter (which also ticks for
// unrelated activity, such as usage changes). Never persist message contents.
export function progress(view: ViewState) {
  return JSON.stringify([
    view.threads
      .filter((t) => !t.is_orchestrator)
      .map((t) => [t.id, t.status, t.worked_at, t.loop_line])
      .sort(),
    view.attention.map((a) => [a.attn_id, a.revision]).sort(),
  ]);
}

type Away = { start: number; before: string };

// This is a silent, per-device snapshot. Explicit Catch me up still owns the
// speech queue and its own "since" cursor. No navigation or draft changes.
export function AwayRecap({
  view,
  connected,
  loaded,
  rpc,
  open,
  review,
  visible,
}: {
  view: ViewState;
  connected: boolean;
  loaded: boolean;
  rpc: Rpc;
  open: (id: string, from: HTMLElement) => void;
  review: (attentionId: string) => void;
  visible: boolean;
}) {
  const current = useRef({ view, loaded });
  current.current = { view, loaded };
  const hidden = useRef<Away | undefined>(undefined);
  const [returned, setReturned] = useState<Away & { minutes: number }>();
  const [result, setResult] = useState<Briefing>();
  const [mode, setMode] = useState<ReturnType<typeof recapMode>>();
  useEffect(() => {
    const change = () => {
      if (document.visibilityState === "hidden") {
        setReturned(undefined);
        setResult(undefined);
        if (!hidden.current && current.current.loaded)
          hidden.current = {
            start: Date.now(),
            before: progress(current.current.view),
          };
        return;
      }
      const away = hidden.current;
      hidden.current = undefined;
      if (!away) return;
      const minutes = Math.floor((Date.now() - away.start) / 60000);
      const next = recapMode(minutes);
      if (!next) return;
      setMode(next);
      setResult(undefined);
      setReturned({ ...away, minutes });
    };
    document.addEventListener("visibilitychange", change);
    return () => document.removeEventListener("visibilitychange", change);
  }, []);
  // Visibility can resume before a sleeping socket delivers its missed updates.
  // Keep a short window for the next snapshot, without counting later work as away.
  const changed =
    !!returned && !result && connected && returned.before !== progress(view);
  useEffect(() => {
    if (!returned || !connected || result || changed) return;
    const timer = setTimeout(() => setReturned(undefined), 2000);
    return () => clearTimeout(timer);
  }, [returned, connected, result, changed]);
  useEffect(() => {
    if (!returned || !changed || !visible) return;
    let live = true;
    const fetchSnapshot = async () => {
      const ask = async (since: number) =>
        (await rpc("briefing", {
          kind: "catch_up",
          since: new Date(since).toISOString(),
        })) as unknown as Briefing;
      const start = Date.now();
      let snapshot = await ask(returned.start);
      if (!live) return;
      // A remote hub timestamps completions on its own clock. Correct a
      // significant offset once, excluding ordinary round-trip latency.
      const end = Date.now();
      const skew = Date.parse(snapshot.generated_at) - (start + end) / 2;
      if (Math.abs(skew) > 5000 + (end - start) / 2)
        snapshot = await ask(returned.start + skew);
      if (live && snapshot?.summary && Array.isArray(snapshot.lines))
        setResult(snapshot);
    };
    void fetchSnapshot().catch(() => {
      if (live) setReturned(undefined);
    });
    return () => {
      live = false;
    };
  }, [returned, changed, visible, rpc]);
  if (!visible || !connected || !result || !returned || !mode) return null;
  const resolved = result.lines.some(
    (line) =>
      line.attn_id &&
      !view.attention.some((item) => item.attn_id === line.attn_id),
  );
  const lines = result.lines.filter(
    (line) =>
      line.thread &&
      line.state !== "idle" &&
      view.threads.some((t) => t.id === line.thread) &&
      (line.state !== "waiting" ||
        view.attention.some((a) => a.attn_id === line.attn_id)),
  );
  if (resolved && !lines.length) return null;
  const expanded = mode === "expanded";
  const folded = mode === "folded";
  return (
    <section className="away-recap" aria-label="While you were away">
      <div className="away-heading">
        <strong>While you were away · {returned.minutes} min</strong>
        {lines.length > 0 && (
          <button
            aria-expanded={expanded}
            onClick={() =>
              setMode(
                expanded
                  ? returned.minutes >= 20
                    ? "summary"
                    : "folded"
                  : "expanded",
              )
            }
          >
            {expanded ? "Less" : "Show details"}
          </button>
        )}
        <button onClick={() => setReturned(undefined)}>Dismiss</button>
      </div>
      {(!folded || !lines.length) && (
        <p>
          {resolved ? "Requests changed since this recap." : result.summary}
        </p>
      )}
      {expanded &&
        lines.map((line, index) => {
          const id = line.thread;
          if (!id) return null;
          const waiting = line.state === "waiting";
          return (
            <button
              className="away-update"
              key={line.attn_id || id + ":" + index}
              onClick={(e) =>
                waiting && line.attn_id
                  ? review(line.attn_id)
                  : open(id, e.currentTarget)
              }
            >
              {line.text}
              <span>{waiting ? "Review" : "Peek"}</span>
            </button>
          );
        })}
    </section>
  );
}

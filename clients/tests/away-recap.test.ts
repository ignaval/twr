import { expect, it } from "vitest";
import { progress, recapMode } from "../shared/AwayRecap";
import type { ViewState } from "../shared/types";

it("uses a compact return for short absences and opens the details after an hour", () => {
  expect([4, 5, 19, 20, 59, 60].map(recapMode)).toEqual([
    undefined,
    "folded",
    "folded",
    "summary",
    "summary",
    "expanded",
  ]);
});

it("detects work and revised requests independently of worker ordering or usage events", () => {
  const view = {
    threads: [
      { id: "a", status: "running" },
      { id: "b", status: "done" },
    ],
    attention: [{ attn_id: "decision", revision: 1 }],
    head: 3,
  } as ViewState;
  const before = progress(view);
  view.threads.reverse();
  view.head++;
  expect(progress(view)).toEqual(before);
  view.threads[0].worked_at = "2026-12-10T12:12:00Z";
  expect(progress(view)).not.toEqual(before);
  const after = progress(view);
  view.attention[0].revision = 2;
  expect(progress(view)).not.toEqual(after);
});

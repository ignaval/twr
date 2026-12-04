import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  CONFIRM_WINDOW_MS,
  SpokenApprovals,
  answeredWords,
  confirmLabel,
  readSpokenApprovals,
  saveSpokenApprovals,
  spokenRefusal,
} from "../shared/spokenApprovals";
import { ECHO_TAIL_MS } from "../shared/voice";
import type { Attention, Json, VoiceProposal } from "../shared/types";
import type { OwnVoiceOutcome } from "../shared/ownVoice";

const proposal = (over: Partial<VoiceProposal> = {}): VoiceProposal => ({
  token: "tok-1",
  attn_id: "a7",
  revision: 3,
  thread: "t-web",
  thread_name: "web",
  reason: "permission",
  option: "allow",
  verb: "allow",
  readback:
    "web wants to run git push origin twr/web. To allow it, say confirm allow, or never mind.",
  confirm_phrase: "confirm allow",
  expires_at: "2026-12-04T10:00:20Z",
  window_ms: 20_000,
  ...over,
});

const item = (over: Partial<Attention> = {}): Attention =>
  ({
    attn_id: "a7",
    revision: 3,
    thread: "t-web",
    reason: "permission",
    summary: "git push origin twr/web",
    options: ["allow", "deny"],
    ...over,
  }) as unknown as Attention;

function rig(
  options: {
    confirm?: (params: Json) => Promise<Json>;
    session?: () => Promise<Json>;
  } = {},
) {
  const calls: { method: string; params?: Json }[] = [];
  const said: { text: string; kind: string }[] = [];
  const notices: string[] = [];
  let finishSay: ((outcome?: OwnVoiceOutcome) => void) | undefined;
  let failSay: ((error: Error) => void) | undefined;
  const approvals = new SpokenApprovals({
    async rpc(method, params) {
      calls.push({ method, params });
      if (method === "voice.session")
        return options.session ? options.session() : { session: "s-1" };
      if (method === "voice.confirm")
        return options.confirm
          ? options.confirm(params!)
          : { applied: true, said: "Allowed web." };
      return {};
    },
    say(text, kind) {
      said.push({ text, kind });
      // The read-back takes as long as the test says; anything else is said at once.
      if (kind === "readback")
        return new Promise<OwnVoiceOutcome>((resolve, reject) => {
          finishSay = (outcome = "said") => resolve(outcome);
          failSay = reject;
        });
      return Promise.resolve("said");
    },
    notice: (text) => void notices.push(text),
    onChange: () => {},
  });
  const methods = () => calls.map((c) => c.method);
  /** The read-back finished; then its echo gap passes. */
  const readBack = async () => {
    finishSay?.();
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(ECHO_TAIL_MS);
  };
  return {
    approvals,
    calls,
    said,
    notices,
    methods,
    readBack,
    finish: (outcome?: OwnVoiceOutcome) => finishSay?.(outcome),
    fail: (error: Error) => failSay?.(error),
  };
}

/** A proposal under way with the setting on and a session. */
async function proposed(r: ReturnType<typeof rig>, over = {}) {
  r.approvals.setEnabled(true);
  expect(await r.approvals.param()).toEqual({ session: "s-1" });
  expect(
    r.approvals.handBack(
      { action: "confirm", heard: "allow it", proposal: proposal(over) },
      "allow it",
    ),
  ).toBe("confirming");
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-12-04T10:00:00Z"));
});
afterEach(() => {
  vi.useRealTimers();
});

describe("spoken approvals setting", () => {
  it("is off unless turned on on this device", () => {
    const store = new Map<string, string>();
    vi.stubGlobal("localStorage", {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    });
    try {
      expect(readSpokenApprovals()).toBe(false);
      saveSpokenApprovals(true);
      expect(readSpokenApprovals()).toBe(true);
      saveSpokenApprovals(false);
      expect(readSpokenApprovals()).toBe(false);
    } finally {
      vi.unstubAllGlobals();
    }
  });
  it("off: asks for no session and sends no voice_confirm", async () => {
    const r = rig();
    r.approvals.prepare();
    expect(await r.approvals.param()).toBeUndefined();
    // A proposal can't come without a session, and one that did is not taken up.
    expect(
      r.approvals.handBack(
        { action: "confirm", proposal: proposal() },
        "allow it",
      ),
    ).toBeUndefined();
    expect(r.approvals.state).toBeUndefined();
    expect(await r.approvals.heard("confirm allow")).toBe(false);
    expect(r.calls).toEqual([]);
  });
  it("on: asks for one session, once, as hands-free starts", async () => {
    const r = rig();
    r.approvals.setEnabled(true);
    r.approvals.prepare();
    r.approvals.prepare();
    expect(await r.approvals.param()).toEqual({ session: "s-1" });
    expect(await r.approvals.param()).toEqual({ session: "s-1" });
    expect(r.methods()).toEqual(["voice.session"]);
    // Hands-free stopped (or a reconnect, another hub or workspace): a new one next time.
    r.approvals.forget();
    expect(await r.approvals.param()).toEqual({ session: "s-1" });
    expect(r.methods()).toEqual(["voice.session", "voice.session"]);
  });
  it("a hub that can't identify the process: no session, and says why", async () => {
    const r = rig({
      session: () => Promise.reject(new Error("unsupported: no process")),
    });
    r.approvals.setEnabled(true);
    expect(await r.approvals.param()).toBeUndefined();
    expect(r.approvals.problem).toMatch(/Spoken approvals are off/);
  });
  it("asks for a new session when the hub says it was lost", async () => {
    const r = rig();
    r.approvals.setEnabled(true);
    await r.approvals.param();
    expect(
      r.approvals.handBack(
        { action: "confirm", reason: "x", voice_session_lost: true },
        "allow it",
      ),
    ).toBe("lost");
    await vi.advanceTimersByTimeAsync(0);
    expect(r.methods()).toEqual(["voice.session", "voice.session"]);
    expect(r.approvals.state).toBeUndefined();
  });
});

describe("confirming a spoken answer", () => {
  it("opens the window only once the read-back ended and its echo gap passed", async () => {
    const r = rig();
    await proposed(r);
    expect(r.said).toEqual([{ text: proposal().readback, kind: "readback" }]);
    expect(r.approvals.state?.phase).toBe("reading");
    // However long the read-back takes, the window hasn't started.
    await vi.advanceTimersByTimeAsync(6_000);
    expect(r.approvals.state?.phase).toBe("reading");
    expect(r.approvals.state?.closesAt).toBeUndefined();
    expect(await r.approvals.heard("confirm allow")).toBe("dropped");
    const ended = Date.now();
    r.finish();
    await vi.advanceTimersByTimeAsync(0);
    expect(r.approvals.state?.phase).toBe("reading");
    await vi.advanceTimersByTimeAsync(ECHO_TAIL_MS);
    expect(r.approvals.state?.phase).toBe("open");
    // 10 s from the end of the gap, but never past the hub's 20 s (6.8 s are gone).
    expect(r.approvals.state?.closesAt).toBe(
      Math.min(
        ended + ECHO_TAIL_MS + CONFIRM_WINDOW_MS,
        ended - 6_000 + 20_000,
      ),
    );
    expect(r.methods()).toEqual(["voice.session"]);
  });
  it("is bounded by the hub's window when the read-back runs long", async () => {
    const r = rig();
    await proposed(r);
    await vi.advanceTimersByTimeAsync(15_000);
    await r.readBack();
    const left = r.approvals.state!.closesAt! - Date.now();
    expect(left).toBe(20_000 - 15_000 - ECHO_TAIL_MS);
    await vi.advanceTimersByTimeAsync(left);
    expect(r.approvals.state).toBeUndefined();
    expect(r.methods()).toContain("voice.cancel");
  });
  it("sends the phrase as heard with its token and session, and says the hub's sentence", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    expect(await r.approvals.heard("Confirm allow.")).toBe("sent");
    expect(r.calls.at(-1)).toEqual({
      method: "voice.confirm",
      params: { token: "tok-1", session: "s-1", phrase: "Confirm allow." },
    });
    expect(r.said.at(-1)).toEqual({ text: "Allowed web.", kind: "notice" });
    expect(r.notices).toEqual(["Allowed web."]);
    expect(r.approvals.state).toBeUndefined();
  });
  it("says a refusal verbatim and doesn't try again", async () => {
    const r = rig({
      confirm: () =>
        Promise.reject(
          new Error(
            "voice_mismatch: I heard confirm allows. Nothing was answered; look at the screen.",
          ),
        ),
    });
    await proposed(r);
    await r.readBack();
    await r.approvals.heard("confirm allows");
    expect(r.said.at(-1)?.text).toBe(
      "I heard confirm allows. Nothing was answered; look at the screen.",
    );
    expect(r.methods().filter((m) => m === "voice.confirm")).toHaveLength(1);
    expect(r.approvals.state).toBeUndefined();
    // Used up: a second try reaches nothing.
    expect(await r.approvals.heard("confirm allow")).toBe(false);
  });
  it("drops the read-back heard back, and what began before the window opened", async () => {
    const r = rig();
    await proposed(r);
    const before = Date.now();
    await r.readBack();
    // The device's own voice heard while it played.
    expect(
      await r.approvals.heard("allow it, say confirm allow, or never mind", {
        startedAt: Date.now(),
        whilePlaying: true,
      }),
    ).toBe("dropped");
    // An utterance that began during the read-back.
    expect(
      await r.approvals.heard("confirm allow", { startedAt: before }),
    ).toBe("dropped");
    expect(r.methods()).not.toContain("voice.confirm");
    expect(r.approvals.state?.phase).toBe("open");
  });
  it("cancels on “never mind”, with voice.cancel", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    expect(await r.approvals.heard("Never mind.")).toBe("cancelled");
    expect(r.calls.at(-1)).toEqual({
      method: "voice.cancel",
      params: { token: "tok-1", session: "s-1" },
    });
    expect(r.said.at(-1)?.text).toBe("Nothing was answered.");
    expect(r.approvals.state).toBeUndefined();
  });
  it("never opens the window after a read-back that was cut short or not said", async () => {
    for (const end of ["cut", "failed", "rejected"] as const) {
      const r = rig();
      await proposed(r);
      if (end === "rejected") r.fail(new Error("Voice ended"));
      else r.finish(end);
      await vi.advanceTimersByTimeAsync(0);
      // Cancelled at once, at the hub too, said on screen only.
      expect(r.approvals.state).toBeUndefined();
      expect(r.calls.at(-1)).toEqual({
        method: "voice.cancel",
        params: { token: "tok-1", session: "s-1" },
      });
      expect(r.notices.at(-1)).toMatch(/wasn't read back in full/);
      expect(r.said).toHaveLength(1);
      // Its echo gap passing opens nothing, and a confirmation is not taken.
      await vi.advanceTimersByTimeAsync(ECHO_TAIL_MS + CONFIRM_WINDOW_MS);
      expect(r.approvals.state).toBeUndefined();
      expect(await r.approvals.heard("confirm allow")).toBe(false);
      expect(r.methods()).not.toContain("voice.confirm");
    }
  });
  it("cancels when the window runs out", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    await vi.advanceTimersByTimeAsync(CONFIRM_WINDOW_MS - 1);
    expect(r.approvals.state?.phase).toBe("open");
    await vi.advanceTimersByTimeAsync(1);
    expect(r.approvals.state).toBeUndefined();
    expect(r.methods()).toEqual(["voice.session", "voice.cancel"]);
    expect(r.said.at(-1)?.text).toMatch(/took too long/);
  });
  it("cancels with a notice (not spoken) on leaving, and when the request goes elsewhere", async () => {
    const r = rig();
    await proposed(r);
    await r.approvals.cancel("left");
    expect(r.methods().at(-1)).toBe("voice.cancel");
    expect(r.notices.at(-1)).toMatch(/cancelled/);
    expect(r.said).toHaveLength(1);

    await proposed(r);
    await r.readBack();
    r.approvals.itemsChanged([item({ revision: 4 })]);
    await vi.advanceTimersByTimeAsync(0);
    expect(r.approvals.state).toBeUndefined();
    expect(r.said.at(-1)?.text).toMatch(/answered or changed elsewhere/);
  });
  it("turning the setting off cancels what waits", async () => {
    const r = rig();
    await proposed(r);
    r.approvals.setEnabled(false);
    await vi.advanceTimersByTimeAsync(0);
    expect(r.approvals.state).toBeUndefined();
    expect(r.methods()).toContain("voice.cancel");
    expect(await r.approvals.param()).toBeUndefined();
  });
  it("the Confirm button burns the token first, then answers at the read-back's revision", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    const order: string[] = [];
    await r.approvals.confirmByButton(async (answered) => {
      order.push(...r.methods().slice(1), `answer@${answered.revision}`);
    }, item());
    expect(order).toEqual(["voice.cancel", "answer@3"]);
    expect(r.methods()).not.toContain("voice.confirm");
    expect(r.said.at(-1)?.text).toBe("Allowed web.");
    expect(r.approvals.state).toBeUndefined();
  });
  it("the Confirm button answers nothing once the request changed", async () => {
    const r = rig();
    await proposed(r);
    const answer = vi.fn(async () => {});
    await expect(
      r.approvals.confirmByButton(answer, item({ revision: 4 })),
    ).rejects.toThrow(/changed/);
    expect(answer).not.toHaveBeenCalled();
    expect(r.approvals.state?.phase).toBe("reading");
  });
  it("a screen-only request: says so and marks it", async () => {
    const r = rig();
    r.approvals.setEnabled(true);
    expect(
      r.approvals.handBack(
        {
          action: "confirm",
          screen_only: true,
          screen_only_reason: "it deletes 5 threads",
          attn_id: "a9",
        },
        "yes delete them",
      ),
    ).toBe("screen");
    expect(r.said).toEqual([
      {
        text: "That one needs the screen: it deletes 5 threads.",
        kind: "notice",
      },
    ]);
    expect(r.approvals.screenOnly.get("a9")).toBe("it deletes 5 threads");
    expect(r.approvals.state).toBeUndefined();
  });
});

describe("how a spoken answer went (a phone's haptic)", () => {
  it("tells a taken answer, a refusal and a request kept for the screen", async () => {
    const outcomes: string[] = [];
    const taken = rig();
    taken.approvals.onOutcome = (o) => void outcomes.push(o);
    await proposed(taken);
    await taken.readBack();
    await taken.approvals.heard("confirm allow");
    const refused = rig({
      confirm: () => Promise.reject(new Error("voice_mismatch: Not that.")),
    });
    refused.approvals.onOutcome = (o) => void outcomes.push(o);
    await proposed(refused);
    await refused.readBack();
    await refused.approvals.heard("confirm allows");
    const screen = rig();
    screen.approvals.onOutcome = (o) => void outcomes.push(o);
    screen.approvals.setEnabled(true);
    screen.approvals.handBack(
      { action: "confirm", screen_only: true, attn_id: "a9" },
      "delete them",
    );
    // A cancelled one is no answer: nothing.
    const cancelled = rig();
    cancelled.approvals.onOutcome = (o) => void outcomes.push(o);
    await proposed(cancelled);
    await cancelled.readBack();
    await cancelled.approvals.heard("never mind");
    expect(outcomes).toEqual(["confirmed", "refused", "screen"]);
  });
});

describe("spoken approval words", () => {
  it("labels and answers in the proposal's own words", () => {
    expect(confirmLabel(proposal())).toBe("Confirm allow");
    expect(answeredWords(proposal({ verb: "deny" }))).toBe("Denied web.");
    expect(spokenRefusal(new Error("voice_expired: That took too long."))).toBe(
      "That took too long.",
    );
  });
});

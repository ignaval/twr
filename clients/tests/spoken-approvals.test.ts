import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  CONFIRM_LATENCY_MS,
  CONFIRM_WINDOW_MS,
  SpokenApprovals,
  answeredWords,
  confirmLabel,
  readSpokenApprovals,
  saveSpokenApprovals,
  spokenRefusal,
} from "../shared/spokenApprovals";
import { ECHO_TAIL_MS } from "../shared/voice";
import type { OwnVoiceOutcome } from "../shared/ownVoice";
import type { Attention, Json, VoiceProposal } from "../shared/types";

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
  expires_at: "2026-12-04T10:01:00Z",
  window_ms: 60_000,
  listen_ms: 15_000,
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
    cancel?: (params: Json) => Promise<Json>;
    listen?: (params: Json) => Promise<Json>;
  } = {},
) {
  const calls: { method: string; params?: Json }[] = [];
  const said: { text: string; kind: string }[] = [];
  const notices: string[] = [];
  const log: string[] = [];
  let finishSay: ((how: OwnVoiceOutcome) => void) | undefined;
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
      if (method === "voice.cancel")
        return options.cancel ? options.cancel(params!) : { cancelled: true };
      if (method === "voice.listen")
        return options.listen
          ? options.listen(params!)
          : { listening: true, window_ms: 15_000 };
      return {};
    },
    say(text, kind) {
      said.push({ text, kind });
      // The read-back takes as long as the test says; anything else is said at once.
      if (kind === "readback")
        return new Promise<OwnVoiceOutcome>((resolve, reject) => {
          finishSay = resolve;
          failSay = reject;
        });
      return Promise.resolve("completed" as const);
    },
    stopReadback: () => void log.push("stop readback"),
    chime: () => void log.push("chime"),
    notice: (text) => void notices.push(text),
    onChange: () => {},
    // The clock utterances are measured with (performance.now() in the apps).
    now: () => Date.now(),
  });
  // A capture that names its utterances (the apps' web capture; a phone's once its native
  // side does).
  approvals.setCapture({ utterances: true });
  const methods = () => calls.map((c) => c.method);
  /** The read-back finished; then its echo gap passes. */
  const readBack = async () => {
    finishSay?.("completed");
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(ECHO_TAIL_MS);
    // `voice.listen` answered.
    await vi.advanceTimersByTimeAsync(0);
  };
  /** An utterance begun now, inside the window, not over this device's voice. */
  const now = () => ({ startedAt: Date.now(), overOwnVoice: false });
  return {
    approvals,
    calls,
    said,
    notices,
    log,
    methods,
    readBack,
    now,
    finish: (how: OwnVoiceOutcome = "completed") => finishSay?.(how),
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
    expect(r.methods()).toEqual([
      "voice.session",
      "voice.session_end",
      "voice.session",
    ]);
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
    expect(r.methods()).toEqual(["voice.session"]);
    await vi.advanceTimersByTimeAsync(ECHO_TAIL_MS);
    // The gap passed: the hub hears it listens (its window starts), then this one opens.
    expect(r.calls.at(-1)).toEqual({
      method: "voice.listen",
      params: { token: "tok-1", session: "s-1" },
    });
    await vi.advanceTimersByTimeAsync(0);
    expect(r.approvals.state?.phase).toBe("open");
    expect(r.approvals.state?.closesAt).toBe(
      ended + ECHO_TAIL_MS + CONFIRM_WINDOW_MS,
    );
  });
  it("a long read-back doesn't eat the window: the hub's starts when it listens", async () => {
    const r = rig();
    await proposed(r);
    await vi.advanceTimersByTimeAsync(50_000);
    await r.readBack();
    expect(r.approvals.state!.closesAt! - Date.now()).toBe(CONFIRM_WINDOW_MS);
    expect(await r.approvals.heard("confirm allow", r.now())).toBe("sent");
  });
  it("ends before the hub's window, less a confirmation's round trip", async () => {
    // A slow `voice.listen` (a phone through the gateway), and a hub that takes 5 s.
    let answer: ((result: Json) => void) | undefined;
    const r = rig({
      listen: () => new Promise<Json>((resolve) => (answer = resolve)),
    });
    await proposed(r);
    await r.readBack();
    const asked = Date.now();
    await vi.advanceTimersByTimeAsync(1_000);
    answer!({ listening: true, window_ms: 5_000 });
    await vi.advanceTimersByTimeAsync(0);
    expect(r.approvals.state?.closesAt).toBe(
      asked + 5_000 - CONFIRM_LATENCY_MS,
    );
  });
  it("cancels when the read-back outlasts the hub's wait for it", async () => {
    const r = rig();
    await proposed(r);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(r.approvals.state).toBeUndefined();
    expect(r.methods()).toEqual(["voice.session", "voice.cancel"]);
    expect(r.log).toContain("stop readback");
  });
  it("shows the hub's sentence when it won't listen, and opens nothing", async () => {
    const r = rig({
      listen: () =>
        Promise.reject(
          new Error(
            "voice_expired: That took too long, so nothing was answered; look at the screen.",
          ),
        ),
    });
    await proposed(r);
    await r.readBack();
    expect(r.approvals.state).toBeUndefined();
    expect(r.notices.at(-1)).toBe(
      "That took too long, so nothing was answered; look at the screen.",
    );
    expect(r.methods().at(-1)).toBe("voice.cancel");
    expect(await r.approvals.heard("confirm allow", r.now())).toBe(false);
  });
  it("a speaker that starts during the read-back talks over it: nothing is answered", async () => {
    const r = rig();
    // Playing as the proposal came (it is held), then paused: no start.
    r.approvals.speaker(true);
    await proposed(r);
    r.approvals.speaker(false);
    expect(r.approvals.state?.phase).toBe("reading");
    // A reply starts over the read-back.
    r.approvals.speaker(true);
    await vi.advanceTimersByTimeAsync(0);
    expect(r.approvals.state).toBeUndefined();
    expect(r.log).toContain("stop readback");
    expect(r.methods().at(-1)).toBe("voice.cancel");
    expect(r.notices.at(-1)).toMatch(/read aloud over the request/);
    expect(r.said).toHaveLength(1);
  });
  it("once the window is open, a speaker that starts leaves it open (hands-free is deaf meanwhile)", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    r.approvals.speaker(true);
    expect(r.approvals.state?.phase).toBe("open");
  });
  it("a speaker that can't be held ends the approval", async () => {
    const r = rig();
    await proposed(r);
    r.approvals.unheld();
    await vi.advanceTimersByTimeAsync(0);
    expect(r.approvals.state).toBeUndefined();
    expect(r.methods().at(-1)).toBe("voice.cancel");
  });
  it("one word heard over a speaker starts no approval, and burns the proposal", async () => {
    const r = rig();
    r.approvals.setEnabled(true);
    await r.approvals.param();
    expect(
      r.approvals.handBack(
        { action: "confirm", proposal: proposal() },
        "Allow.",
        { overSpeaker: true },
      ),
    ).toBeUndefined();
    await vi.advanceTimersByTimeAsync(0);
    expect(r.approvals.state).toBeUndefined();
    expect(r.calls.at(-1)).toEqual({
      method: "voice.cancel",
      params: { token: "tok-1", session: "s-1" },
    });
    expect(r.notices.at(-1)).toMatch(/one word can't start/);
    expect(r.said).toEqual([]);
    // Two words are checked for its echo elsewhere (VoiceSession): they start one.
    expect(
      r.approvals.handBack(
        { action: "confirm", proposal: proposal() },
        "allow web",
        { overSpeaker: true },
      ),
    ).toBe("confirming");
    // And one word not over a speaker does.
    await r.approvals.cancel("left");
    expect(
      r.approvals.handBack(
        { action: "confirm", proposal: proposal() },
        "allow",
      ),
    ).toBe("confirming");
  });
  it("sends the phrase as heard with its token and session, and says the hub's sentence", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    expect(await r.approvals.heard("Confirm allow.", r.now())).toBe("sent");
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
    await r.approvals.heard("confirm allows", r.now());
    expect(r.said.at(-1)?.text).toBe(
      "I heard confirm allows. Nothing was answered; look at the screen.",
    );
    expect(r.methods().filter((m) => m === "voice.confirm")).toHaveLength(1);
    expect(r.approvals.state).toBeUndefined();
    // Used up: a second try reaches nothing.
    expect(await r.approvals.heard("confirm allow", r.now())).toBe(false);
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
        overOwnVoice: true,
      }),
    ).toBe("dropped");
    // An utterance that began during the read-back.
    expect(
      await r.approvals.heard("confirm allow", {
        startedAt: before,
        overOwnVoice: false,
      }),
    ).toBe("dropped");
    expect(r.methods()).not.toContain("voice.confirm");
    expect(r.approvals.state?.phase).toBe("open");
  });
  it("fails closed on an utterance the capture can't say began inside the window", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    // A final with no start (finalized audio from before, a stray platform final).
    expect(await r.approvals.heard("confirm allow")).toBe("dropped");
    expect(
      await r.approvals.heard("confirm allow", { overOwnVoice: false }),
    ).toBe("dropped");
    expect(
      await r.approvals.heard("confirm allow", {
        startedAt: Number.NaN,
        overOwnVoice: false,
      }),
    ).toBe("dropped");
    expect(r.methods()).not.toContain("voice.confirm");
  });
  it("hears the confirmation over another speaker: only its own voice's echo is checked", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    // Said while a speaker of this computer it can't see may play, not over its own voice:
    // "confirm allow" is in the read-back, but it was never said over it.
    expect(await r.approvals.heard("confirm allow", r.now())).toBe("sent");
    expect(r.methods()).toContain("voice.confirm");
  });
  it("checks the window itself, not only its timer", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    // The timer is late (a busy page, a sleeping device): the clock says it is over.
    vi.setSystemTime(Date.now() + CONFIRM_WINDOW_MS + 1);
    expect(await r.approvals.heard("confirm allow", r.now())).toBe("cancelled");
    expect(r.methods()).not.toContain("voice.confirm");
    expect(r.methods()).toContain("voice.cancel");
    expect(r.notices.at(-1)).toMatch(/took too long/);
  });
  for (const how of ["stopped", "failed", "preempted"] as const)
    it(`a read-back that ended ${how} opens no window, and answers nothing`, async () => {
      const r = rig();
      await proposed(r);
      r.finish(how);
      await vi.advanceTimersByTimeAsync(ECHO_TAIL_MS + 10);
      expect(r.approvals.state).toBeUndefined();
      expect(r.methods()).toEqual(["voice.session", "voice.cancel"]);
      expect(r.notices.at(-1)).toMatch(/wasn't read back in full/);
      // Nothing more is said: Quiet, or no voice, or something else of twr's speaks.
      expect(r.said).toHaveLength(1);
      expect(r.log).not.toContain("chime");
      expect(await r.approvals.heard("confirm allow", r.now())).toBe(false);
    });
  it("chimes as the read-back ends, before its echo gap", async () => {
    const r = rig();
    await proposed(r);
    r.finish();
    await vi.advanceTimersByTimeAsync(0);
    expect(r.log).toEqual(["chime"]);
    expect(r.approvals.state?.phase).toBe("reading");
  });
  it("stops the read-back when it ends while being said", async () => {
    const r = rig();
    await proposed(r);
    await r.approvals.cancel("left");
    expect(r.log).toEqual(["stop readback"]);
    // Once it was said, there is nothing to stop.
    await proposed(r);
    await r.readBack();
    await r.approvals.cancel("left");
    expect(r.log).toEqual(["stop readback", "chime"]);
  });
  it("is off while a screen reader runs, and with a capture that can't vouch for its utterances", async () => {
    const r = rig();
    await proposed(r);
    r.approvals.suppress("A screen reader is on");
    await vi.advanceTimersByTimeAsync(0);
    expect(r.approvals.state).toBeUndefined();
    expect(r.methods()).toContain("voice.cancel");
    expect(await r.approvals.param()).toBeUndefined();
    expect(r.approvals.problem).toBe("A screen reader is on");
    expect(
      r.approvals.handBack(
        { action: "confirm", proposal: proposal() },
        "allow it",
      ),
    ).toBeUndefined();
    r.approvals.suppress(undefined);
    expect(await r.approvals.param()).toEqual({ session: "s-1" });
    // A recognizer that can't say when each utterance began.
    r.approvals.setCapture({ utterances: false });
    expect(await r.approvals.param()).toBeUndefined();
    expect(r.approvals.problem).toMatch(/can't tell when/);
    r.approvals.setCapture({ utterances: true });
    expect(await r.approvals.param()).toEqual({ session: "s-1" });
    expect(r.approvals.problem).toBeUndefined();
  });
  it("cancels on “never mind”, with voice.cancel", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    expect(await r.approvals.heard("Never mind.", r.now())).toBe("cancelled");
    expect(r.calls.at(-1)).toEqual({
      method: "voice.cancel",
      params: { token: "tok-1", session: "s-1" },
    });
    expect(r.said.at(-1)?.text).toBe("Nothing was answered.");
    expect(r.approvals.state).toBeUndefined();
  });
  it("never opens the window after a read-back that was cut short, not said, or rejected", async () => {
    for (const end of ["stopped", "failed", "rejected"] as const) {
      const r = rig();
      await proposed(r);
      // Rejected: voice ended under it on the phone (VOICE_ENDED).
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
      expect(await r.approvals.heard("confirm allow", r.now())).toBe(false);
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
    expect(r.methods()).toEqual([
      "voice.session",
      "voice.listen",
      "voice.cancel",
    ]);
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
      order.push(...r.methods().slice(2), `answer@${answered.revision}`);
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
  for (const [label, cancel] of [
    ["says it cancelled nothing", async () => ({ cancelled: false })],
    [
      "fails",
      async () => {
        throw new Error("box_offline");
      },
    ],
  ] as const)
    it(`the Confirm button answers nothing when the hub ${label}`, async () => {
      const r = rig({ cancel });
      await proposed(r);
      await r.readBack();
      const answer = vi.fn(async () => {});
      await expect(r.approvals.confirmByButton(answer, item())).rejects.toThrow(
        /nothing was answered/,
      );
      expect(answer).not.toHaveBeenCalled();
      expect(r.approvals.state).toBeUndefined();
    });
  it("the Confirm button answers nothing once the user left meanwhile", async () => {
    const waiting: (() => void)[] = [];
    const release = () => waiting.splice(0).forEach((go) => go());
    const r = rig({
      cancel: () =>
        new Promise((resolve) =>
          waiting.push(() => resolve({ cancelled: true })),
        ),
    });
    await proposed(r);
    await r.readBack();
    const answer = vi.fn(async () => {});
    const pressed = r.approvals.confirmByButton(answer, item());
    await vi.advanceTimersByTimeAsync(0);
    // Hands-free stopped, another workspace: it ends while the hub is asked.
    await r.approvals.cancel("left");
    release();
    await pressed;
    expect(answer).not.toHaveBeenCalled();
    expect(r.said.map((s) => s.text)).not.toContain("Allowed web.");
  });
  it("the Confirm button's failure to answer reaches its caller", async () => {
    const r = rig();
    await proposed(r);
    await r.readBack();
    await expect(
      r.approvals.confirmByButton(async () => {
        throw new Error("conflict: revision 3 is gone");
      }, item()),
    ).rejects.toThrow(/revision 3/);
    expect(r.approvals.state).toBeUndefined();
    expect(r.said.map((s) => s.text)).not.toContain("Allowed web.");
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
    await taken.approvals.heard("confirm allow", taken.now());
    const refused = rig({
      confirm: () => Promise.reject(new Error("voice_mismatch: Not that.")),
    });
    refused.approvals.onOutcome = (o) => void outcomes.push(o);
    await proposed(refused);
    await refused.readBack();
    await refused.approvals.heard("confirm allows", refused.now());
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
    await cancelled.approvals.heard("never mind", cancelled.now());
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

import { describe, expect, it, onTestFinished } from "vitest";
import {
  PAUSE_MS,
  VAD_DEFAULTS,
  VoiceActivity,
  VoiceSession,
  clampPause,
  downsample,
  encodeWav,
  isLikelyEcho,
  localCommand,
  commandHints,
  vocabularyWords,
  vocabularySummary,
  pauseTiming,
  voiceHint,
  type VoiceCapture,
  type VoiceCaptureEvents,
  type VoiceSessionDeps,
  type VoiceSessionState,
} from "../shared/voice";

const tone = (ms: number, amplitude: number) =>
  Float32Array.from({ length: (ms / 1000) * 16000 }, (_, i) =>
    i % 20 < 10 ? amplitude : -amplitude,
  );
const quiet = (ms: number) => tone(ms, 0.001);

describe("transcript readings", () => {
  it("takes only voice mode's own controls said alone", () => {
    expect(localCommand("Stop.")).toBe("quiet");
    expect(localCommand("Be quiet, please")).toBe("quiet");
    expect(localCommand("skip")).toBe("skip");
    expect(localCommand("Stop listening.")).toBe("end");
    expect(localCommand("never mind")).toBe("cancel");
    expect(localCommand("Stop the api worker")).toBeUndefined();
    expect(localCommand("pause the deploy")).toBeUndefined();
    expect(localCommand("")).toBeUndefined();
  });
  it("recognizes the device's own voice heard back", () => {
    const said = [
      "The api tests pass. I merged the branch and started the docs worker.",
    ];
    expect(isLikelyEcho("I merged the branch and started the docs", said)).toBe(
      true,
    );
    expect(isLikelyEcho("Tell the api worker to stop", said)).toBe(false);
    expect(isLikelyEcho("yes", said)).toBe(false);
  });
  it("limits manual vocabulary to labels and basenames", () => {
    const words = vocabularyWords(
      "One, Two.ts " +
        Array.from({ length: 12 }, (_, i) => "extra" + i).join(" "),
    );
    expect(words).toHaveLength(10);
    const hints = commandHints(
      [
        { name: "api", repo: "/private/checkout/worker", aliases: ["db"] },
        ...Array.from({ length: 30 }, (_, i) => ({ name: "test" + i })),
      ],
      ["sk-secret", ".env", "ghp_key", "private/path", ...words],
    );
    expect(hints).toHaveLength(24);
    expect(hints).toEqual(
      expect.arrayContaining(["One", "Two.ts", "worker", "db"]),
    );
    expect(hints.join(" ")).not.toMatch(/secret|private|env|ghp_key/);
  });
  it("keeps the first spelling, handles decomposed accents and omits unsafe labels", () => {
    const raw =
      "Ámbar, a\u0301mbar, Muñoz.ts, foo/bar, .env, ghp_test, 123456, xai-token, -flag";
    expect(vocabularyWords(raw)).toEqual(["Ámbar", "Muñoz.ts"]);
    expect(vocabularySummary(raw)).toContain("7 skipped");
    expect(vocabularySummary(raw)).not.toContain("token");
    expect(vocabularyWords("ñ".repeat(33))).toEqual([]);
  });
  it("prioritizes the active repo and related threads past the first page", () => {
    const selected = {
      name: "Búsqueda",
      project: "Ámbar",
      repo: "/private/Núñez/",
      aliases: ["index"],
    };
    const hints = commandHints(
      [
        selected,
        selected,
        ...Array.from({ length: 40 }, (_, i) => ({ name: "other" + i })),
        { name: "sameProject", project: "Ámbar" },
        { name: "sameRepo", repo: selected.repo },
      ],
      ["Índice", "índice"],
    );
    expect(hints.slice(0, 5)).toEqual([
      "Índice",
      "Búsqueda",
      "Ámbar",
      "Núñez",
      "index",
    ]);
    expect(hints).toContain("sameProject");
    expect(hints).toContain("sameRepo");
    expect(hints).not.toContain("other39");
    expect(hints.join(" ")).not.toContain("private");
    expect(hints).toHaveLength(24);
  });
  it("only accelerates full questions and allows time for trailing clauses", () => {
    for (const t of [
      "Don’t.",
      "No hagas eso hasta que...",
      "Check the status of.",
      "and",
      "El estado de",
      "Run the job except.",
      "Abrí el proyecto, mejor dicho...",
      "Send it without",
      "No lo hagas hasta que.",
      "¿Qué pasó…",
    ])
      expect(pauseTiming(t)).toBe("unfinished");
    for (const t of [
      "What's the current status?",
      "¿Qué pasó?",
      "Mostrá los cambios.",
    ])
      expect(pauseTiming(t)).toBe("quick");
    for (const t of [
      "Confirm allow",
      "Show the diff for main",
      "No lo apruebes",
      "Explicame por qué.",
      "¿Por qué?",
      "",
    ])
      expect(pauseTiming(t)).toBe("normal");
  });
  it("hints only plain thread names, once each", () => {
    expect(
      voiceHint([
        { name: "api", aliases: ["backend", "api"] },
        { name: "rm -rf" },
        { name: "-x" },
      ]),
    ).toEqual(["api", "backend"]);
  });
});

describe("audio", () => {
  it("encodes 16 kHz mono 16-bit WAV", () => {
    const wav = encodeWav(Float32Array.from([0, 1, -1, 0.5]));
    const view = new DataView(wav.buffer);
    expect(new TextDecoder().decode(wav.slice(0, 4))).toBe("RIFF");
    expect(view.getUint32(24, true)).toBe(16000);
    expect(view.getUint16(22, true)).toBe(1);
    expect(view.getUint16(34, true)).toBe(16);
    expect(view.getUint32(40, true)).toBe(8);
    expect(view.getInt16(46, true)).toBe(0x7fff);
    expect(view.getInt16(48, true)).toBe(-0x8000);
  });
  it("downsamples 48 kHz to 16 kHz", () => {
    expect(downsample(new Float32Array(48000), 48000).length).toBe(16000);
  });
});

describe("voice activity", () => {
  it("finds one utterance with its pre-roll and ends it after silence", () => {
    const vad = new VoiceActivity();
    const happened = [
      ...vad.push(quiet(1000)),
      ...vad.push(tone(800, 0.2)),
      ...vad.push(quiet(2200)),
    ];
    expect(happened.filter((h) => h.start)).toHaveLength(1);
    const utterances = happened.filter((h) => h.utterance);
    expect(utterances).toHaveLength(1);
    // Pre-roll, speech, and 300 ms of the pause that ended it (the rest is cut).
    const seconds = utterances[0].utterance!.length / 16000;
    expect(seconds).toBeCloseTo(0.3 + 0.8 - 0.08 + 0.3, 2);
  });
  it("cuts the pause after speech to trailMs, keeping the pre-roll", () => {
    const vad = new VoiceActivity({ ...VAD_DEFAULTS, trailMs: 100 });
    vad.push(quiet(1000));
    vad.push(tone(800, 0.2));
    const [ended] = vad.push(quiet(2200)).filter((h) => h.utterance);
    const u = ended.utterance!;
    // The pre-roll's quiet start, the speech, then exactly 100 ms of quiet.
    expect(u.length / 16000).toBeCloseTo(0.3 + 0.8 - 0.08 + 0.1, 2);
    expect(Math.abs(u[0])).toBeLessThan(0.01);
    expect(Math.abs(u[u.length - 1600 - 1])).toBeGreaterThan(0.1);
    expect(Math.max(...u.subarray(u.length - 1600).map(Math.abs))).toBeLessThan(
      0.01,
    );
  });
  it("reports a pause once, the utterance so far, and the speech that follows it", () => {
    const vad = new VoiceActivity({ ...VAD_DEFAULTS, speculateMs: 600 });
    vad.push(quiet(500));
    expect(vad.push(tone(800, 0.2)).map((h) => Object.keys(h))).toEqual([
      ["start"],
    ]);
    expect(vad.push(quiet(500)).length).toBe(0);
    const paused = vad.push(quiet(400));
    expect(paused.map((h) => Object.keys(h))).toEqual([["pause"]]);
    const snapshot = paused[0].pause!;
    // Once per pause.
    expect(vad.push(quiet(300)).length).toBe(0);
    expect(vad.push(tone(200, 0.2)).map((h) => Object.keys(h))).toEqual([
      ["resume"],
    ]);
    // A second pause is a second snapshot; with no speech after it, it is the utterance.
    const again = vad.push(quiet(700)).filter((h) => h.pause);
    expect(again).toHaveLength(1);
    expect(again[0].pause!.length).toBeGreaterThan(snapshot.length);
    const [ended] = vad.push(quiet(1400)).filter((h) => h.utterance);
    expect(ended.utterance).toEqual(again[0].pause);
  });
  it("reports no pause unless asked to", () => {
    const vad = new VoiceActivity();
    vad.push(quiet(500));
    vad.push(tone(800, 0.2));
    expect(vad.push(quiet(1900)).some((h) => h.pause || h.resume)).toBe(false);
  });
  it("needs louder speech while the device's own voice plays", () => {
    const vad = new VoiceActivity();
    vad.push(quiet(1000));
    vad.guard = true;
    expect(vad.push(tone(500, 0.02)).some((h) => h.start)).toBe(false);
    expect(vad.push(tone(500, 0.3)).some((h) => h.start)).toBe(true);
  });
  it("ignores a click", () => {
    const vad = new VoiceActivity();
    vad.push(quiet(500));
    expect(vad.push(tone(40, 0.5)).some((h) => h.start)).toBe(false);
  });
  it("keeps a sentence with a pause to think in it as one utterance", () => {
    expect(PAUSE_MS).toBe(2000);
    const vad = new VoiceActivity();
    const happened = [
      ...vad.push(quiet(500)),
      ...vad.push(tone(1500, 0.2)),
      // "...and the threads are" — a breath, a thought — "...waiting for review."
      ...vad.push(quiet(1500)),
      ...vad.push(tone(1000, 0.2)),
    ];
    expect(happened.filter((h) => h.utterance)).toHaveLength(0);
    const ended = vad.push(quiet(2100)).filter((h) => h.utterance);
    expect(ended).toHaveLength(1);
    // Both stretches of speech and the pause between them; the closing pause is cut.
    expect(ended[0].utterance!.length / 16000).toBeGreaterThan(4.4);
  });
  it("ends an utterance after the pause it is given", () => {
    const vad = new VoiceActivity({ ...VAD_DEFAULTS, endSilenceMs: 900 });
    vad.push(quiet(500));
    vad.push(tone(800, 0.2));
    expect(vad.push(quiet(1000)).some((h) => h.utterance)).toBe(true);
  });
  it("drops an utterance under way when reset", () => {
    const vad = new VoiceActivity();
    vad.push(quiet(500));
    expect(vad.push(tone(800, 0.2)).some((h) => h.start)).toBe(true);
    vad.reset();
    expect(vad.flush()).toBeUndefined();
    expect(vad.push(quiet(2500)).some((h) => h.utterance)).toBe(false);
  });
  it("keeps pause_ms within its bounds", () => {
    expect(clampPause(3500)).toBe(3500);
    expect(clampPause(10)).toBe(500);
    expect(clampPause(600_000)).toBe(10_000);
    expect(clampPause(NaN)).toBe(PAUSE_MS);
  });
});

function rig(
  submitResult: Record<string, string> = { action: "delegate" },
  options: {
    submit?: (text: string) => Promise<Record<string, string>>;
    start?: () => Promise<void>;
    prepare?: () => Promise<boolean>;
    live?: (on: boolean) => Promise<void>;
    /** Spoken approvals' and briefings' hooks (VoiceDock's). */
    extra?: Partial<VoiceSessionDeps>;
  } = {},
) {
  let events: VoiceCaptureEvents | undefined;
  let isDeaf = false;
  const log: string[] = [];
  const sent: string[] = [];
  const drafted: string[] = [];
  const states: VoiceSessionState[] = [];
  const capture: VoiceCapture = {
    status: async () => ({ available: true, local: true }),
    async start(mode, e) {
      await options.start?.();
      log.push("start:" + mode);
      events = e;
      if (mode === "push") e.speechStart();
    },
    async stop() {
      log.push("stop");
    },
    async cancel() {
      log.push("cancel");
    },
    setEchoGuard(playing) {
      log.push("guard:" + playing);
    },
    setDeaf(deaf) {
      // Logged only when it changes: the session says it again on every speaker state.
      if (deaf !== isDeaf) log.push("deaf:" + deaf);
      isDeaf = deaf;
    },
  };
  const session = new VoiceSession({
    capture,
    speaker: {
      async control(op) {
        log.push("speaker:" + op);
      },
      async live(on) {
        log.push("live:" + on);
        await options.live?.(on);
      },
    },
    draft: (text) => {
      drafted.push(text);
    },
    prepare: options.prepare,
    async submit(text) {
      sent.push(text);
      return options.submit ? options.submit(text) : submitResult;
    },
    async repeat() {
      log.push("repeat");
    },
    hint: () => ["api"],
    spoken: () => ["The api tests pass and the docs are merged."],
    onChange: (s) => states.push(s),
    ...options.extra,
  });
  const say = async (text: string, utterance?: number) => {
    events!.final(text, utterance);
    await new Promise((r) => setTimeout(r, 0));
    await new Promise((r) => setTimeout(r, 0));
  };
  return { session, log, sent, drafted, states, say, events: () => events! };
}

describe("voice session", () => {
  it("re-enables live reading each time hands-free starts after the toolbar turned it off", async () => {
    let live = false;
    const r = rig(undefined, {
      live: async (on) => {
        live = on;
      },
    });
    await r.session.begin();
    expect(live).toBe(true);
    await r.session.end();
    // The toolbar changes the workspace's reported live setting independently.
    live = false;
    r.session.speakerState({ playing: false, paused: false, queued: 0 });
    await r.session.begin();
    expect(live).toBe(true);
    expect(r.log.filter((entry) => entry === "live:true")).toHaveLength(2);
    r.events().speechStart();
    await r.say("Read the new reply");
    expect(r.sent).toEqual(["Read the new reply"]);
    await r.session.end();
    // Dictation never enables reading, even after a hands-free session.
    live = false;
    await r.session.press();
    await r.say("An editable draft");
    expect(live).toBe(false);
    expect(r.drafted).toEqual(["An editable draft"]);
    expect(r.log.filter((entry) => entry === "live:true")).toHaveLength(2);
  });
  it("preserves toolbar-off during an ongoing hands-free session while continuing to send", async () => {
    let live = false;
    const r = rig(undefined, {
      live: async (on) => {
        live = on;
      },
    });
    await r.session.begin();
    live = false;
    r.session.speakerState({ playing: false, paused: false, queued: 0 });
    // An already active session is not a new start.
    await r.session.begin();
    for (const text of ["First request", "Second request"]) {
      r.events().speechStart();
      await r.say(text);
      expect(live).toBe(false);
    }
    expect(r.sent).toEqual(["First request", "Second request"]);
    expect(r.session.state.phase).toBe("listening");
    expect(r.log.filter((entry) => entry === "live:true")).toHaveLength(1);
  });

  it("dictates literal controls and permission words without acting on them", async () => {
    const r = rig();
    for (const text of [
      "stop",
      "cancel",
      "allow it",
      "/mode bypass",
      "!rm file",
    ]) {
      await r.session.press();
      await r.say(text);
    }
    expect(r.drafted).toEqual([
      "stop",
      "cancel",
      "allow it",
      "/mode bypass",
      "!rm file",
    ]);
    expect(r.sent).toEqual([]);
    expect(r.session.state.confirm).toBeUndefined();
    expect(r.log.filter((op) => op.startsWith("speaker:"))).toEqual([]);
  });
  it("drops late transcripts, partials and errors after cancellation", async () => {
    const r = rig();
    await r.session.press();
    const old = r.events();
    await r.session.end();
    await r.session.begin();
    old.partial?.("old partial");
    old.final("allow it");
    old.error("late error");
    await tick();
    expect(r.drafted).toEqual([]);
    expect(r.sent).toEqual([]);
    expect(r.session.state).toMatchObject({ phase: "listening", partial: "" });
    expect(r.session.state.error).toBeUndefined();
  });
  it("drops a transcript already queued when cancelled", async () => {
    const r = rig();
    await r.session.press();
    r.events().final("late text");
    await r.session.end();
    await tick();
    expect(r.drafted).toEqual([]);
    expect(r.session.state.phase).toBe("off");
  });
  it("does not resurrect a hands-free session when an in-flight send completes", async () => {
    let finish!: (value: Record<string, string>) => void;
    const r = rig(undefined, {
      submit: () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    });
    await r.session.begin();
    r.events().speechStart();
    r.events().final("old message");
    await tick();
    await r.session.end();
    finish({ action: "confirm", reason: "old review" });
    await tick();
    await tick();
    expect(r.session.state.phase).toBe("off");
    expect(r.session.state.confirm).toBeUndefined();
  });
  it("allows native hands-free recognition to resume after an audio interruption", async () => {
    const r = rig();
    await r.session.begin();
    r.events().error("Audio interrupted");
    await tick();
    expect(r.session.state.phase).toBe("error");
    r.events().speechStart();
    await r.say("We are back");
    expect(r.sent).toEqual(["We are back"]);
  });
  it("does not open a microphone after cancellation during preparation", async () => {
    let ready!: (value: boolean) => void;
    const r = rig(undefined, {
      prepare: () =>
        new Promise((resolve) => {
          ready = resolve;
        }),
    });
    const pressing = r.session.press();
    await r.session.end();
    ready(true);
    await pressing;
    expect(r.log).not.toContain("start:push");
    expect(r.session.state.phase).toBe("off");
  });
  it("cancels a microphone that finishes opening after the session ended", async () => {
    let ready!: () => void;
    const r = rig(undefined, {
      start: () =>
        new Promise((resolve) => {
          ready = resolve;
        }),
    });
    const pressing = r.session.press();
    await tick();
    await r.session.end();
    ready();
    await pressing;
    await r.say("late text");
    expect(r.drafted).toEqual([]);
    expect(r.session.state.phase).toBe("off");
    expect(r.log.at(-1)).toBe("cancel");
  });

  it("dictates into the composer without sending or starting playback, then resumes a held reply", async () => {
    const r = rig();
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    await r.session.press();
    expect(r.log).toContain("speaker:pause");
    await r.say("Check on the api worker");
    expect(r.sent).toEqual([]);
    expect(r.drafted).toEqual(["Check on the api worker"]);
    expect(r.log).not.toContain("live:true");
    expect(r.log).not.toContain("speaker:skip");
    expect(r.log.slice(-1)).toEqual(["speaker:resume"]);
    expect(r.session.state.heard).toEqual({
      text: "Check on the api worker",
      outcome: "draft",
    });
  });
  it("never pauses a speaker that was not playing, nor resumes one the user paused", async () => {
    const r = rig();
    r.session.speakerState({ playing: true, paused: true, queued: 0 });
    await r.session.press();
    await r.say("hello there");
    expect(r.log.filter((l) => l.startsWith("speaker:"))).toEqual([]);
  });
  it("keeps controls local and drops its own echo", async () => {
    const r = rig();
    r.session.options.listenWhileSpeaking = true;
    await r.session.begin();
    expect(r.log).toEqual(["live:true", "start:hands-free"]);
    r.session.speakerState({ playing: true, paused: false, queued: 1 });
    expect(r.log).toContain("guard:true");
    r.events().speechStart();
    await r.say("the api tests pass and the docs");
    expect(r.sent).toEqual([]);
    expect(r.session.state.heard?.outcome).toBe("echo");
    expect(r.log.slice(-1)).toEqual(["speaker:resume"]);
    r.events().speechStart();
    await r.say("Skip.");
    expect(r.sent).toEqual([]);
    expect(r.log).toContain("speaker:skip");
    expect(r.session.state.phase).toBe("listening");
    await r.say("stop listening");
    expect(r.session.state.phase).toBe("off");
    expect(r.log).toContain("cancel");
  });
  it("holds a transcript the hub hands back for confirmation", async () => {
    const r = rig({
      action: "confirm",
      reason: "reads as an answer",
      heard: "allow it",
    });
    await r.session.begin();
    r.events().speechStart();
    await r.say("allow it");
    expect(r.session.state.confirm).toEqual({
      text: "allow it",
      reason: "reads as an answer",
    });
    r.session.dismissConfirm();
    expect(r.session.state.confirm).toBeUndefined();
  });
  it("sends nothing for silence and reports a recognizer error", async () => {
    const r = rig();
    await r.session.press();
    await r.say("");
    expect(r.sent).toEqual([]);
    expect(r.session.state.phase).toBe("ready");
    await r.session.press();
    r.events().error("no speech recognizer");
    await new Promise((x) => setTimeout(x, 0));
    expect(r.session.state.phase).toBe("error");
    expect(r.session.state.error).toBe("no speech recognizer");
  });
});

describe("desktop voice host", async () => {
  const {
    speakerName,
    recordingSchema,
    hintSchema,
    runWithInput,
    stderrError,
  } = await import("../desktop/voice");
  const { existsSync } = await import("node:fs");
  const { fileURLToPath } = await import("node:url");
  const builtTwr = fileURLToPath(
    new URL("../../target/debug/twr", import.meta.url),
  );
  it("names this computer's speaker within a hub's limits", () => {
    expect(speakerName("nachos-mbp.local")).toBe("nachos-mbp desktop");
    expect(speakerName("é;rm -rf")).toBe("rm-rf desktop");
    expect(speakerName("")).toBe("this computer desktop");
    expect(speakerName("x".repeat(90)).length).toBeLessThanOrEqual(64);
  });
  it("takes only bounded recordings and plain hint words", () => {
    expect(recordingSchema.safeParse(new Uint8Array(10)).success).toBe(false);
    expect(recordingSchema.safeParse(new Uint8Array(1000)).success).toBe(true);
    expect(
      recordingSchema.safeParse(new Uint8Array(16000 * 2 * 121)).success,
    ).toBe(false);
    expect(hintSchema.safeParse(["api", "docs-2"]).success).toBe(true);
    expect(
      hintSchema.safeParse(["Muñoz.ts", "Núñez", "é".repeat(32)]).success,
    ).toBe(true);
    expect(hintSchema.safeParse(["é".repeat(33)]).success).toBe(false);
    expect(hintSchema.safeParse(["-rf"]).success).toBe(false);
    expect(hintSchema.safeParse(["a b"]).success).toBe(false);
  });
  it("passes the recording on stdin, never as an argument", async () => {
    const run = await runWithInput(
      "/bin/sh",
      ["-c", "wc -c"],
      new Uint8Array(1234),
      process.env,
      5000,
    );
    expect(run.code).toBe(0);
    expect(run.stdout.trim()).toBe("1234");
  });
  it("reads a character split between two reads whole, on stdout and stderr", async () => {
    // `ñ` is two bytes: the first ends one write, the second starts the next.
    const script = `
const split = (stream, s) => new Promise((done) => {
  const b = Buffer.from(s);
  const i = b.indexOf(Buffer.from("ñ")) + 1;
  stream.write(b.subarray(0, i), () => setTimeout(() => stream.write(b.subarray(i), done), 60));
});
split(process.stdout, JSON.stringify({ text: "hasta mañana" }) + "\\n")
  .then(() => split(process.stderr, "twr: mañana no\\n"))
  .then(() => process.exit(1));
`;
    const run = await runWithInput(
      process.execPath,
      ["-e", script],
      undefined,
      process.env,
      5000,
    );
    expect(JSON.parse(run.stdout).text).toBe("hasta mañana");
    expect(run.stderr).toBe("twr: mañana no\n");
    expect(run.stdout + run.stderr).not.toContain("\uFFFD");
  });
  it("downloads the speech model once with `twr voice setup`, then reports it ready", async () => {
    const { DesktopVoice } = await import("../desktop/voice");
    const { mkdtempSync, writeFileSync, chmodSync, readFileSync, rmSync } =
      await import("node:fs");
    const { join } = await import("node:path");
    const { tmpdir } = await import("node:os");
    const dir = mkdtempSync(join(tmpdir(), "twr-voice-"));
    onTestFinished(() => rmSync(dir, { recursive: true, force: true }));
    const log = join(dir, "log");
    const model = join(dir, "model");
    const twr = join(dir, "twr");
    // A stand-in `twr voice`: status says only the model is missing until setup made it.
    writeFileSync(
      twr,
      `#!/bin/sh
echo "$*" >> "${log}"
if [ "$2" = setup ]; then sleep 0.2; touch "${model}"; exit 0; fi
if [ -f "${model}" ]; then echo '{"available":true,"engine":"whisper","local":true,"pause_ms":3500,"listen_while_speaking":true}';
else echo '{"available":false,"local":false,"problem":"no speech model yet","setup":true}'; fi
`,
    );
    chmodSync(twr, 0o755);
    const voice = new DesktopVoice(
      () => twr,
      () => process.env,
      () => {},
    );
    expect(await voice.status()).toMatchObject({
      available: false,
      setup: true,
    });
    const [a, b] = await Promise.all([voice.setup(), voice.setup()]);
    expect(a).toMatchObject({
      available: true,
      setup: false,
      pauseMs: 3500,
      listenWhileSpeaking: true,
    });
    expect(b).toMatchObject({ available: true });
    const calls = readFileSync(log, "utf8").trim().split("\n");
    expect(calls.filter((c) => c === "voice setup")).toHaveLength(1);
  });
  it("says a usage error's own line, not clap's last one", () => {
    // As `twr speak --control stdio --bogus-flag` prints it (a twr older than a flag).
    const clap =
      "error: unexpected argument '--bogus-flag' found\n\nUsage: twr speak --control <MODE>\n\nFor more information, try '--help'.\n";
    expect(stderrError(clap)).toBe("unexpected argument '--bogus-flag' found");
    expect(stderrError("twr: first\ntwr: the recognizer is not local\n")).toBe(
      "the recognizer is not local",
    );
    expect(
      stderrError(
        "2026-11-27 10:00:00 twr speak: default: connected\ntwr speak: no engine\n",
        /^.*twr speak:\s*/,
      ),
    ).toBe("no engine");
    expect(stderrError("\n\n")).toBeUndefined();
    // An `error:` line said earlier in a run that ended for another reason is not why.
    const stale =
      "error: speech engine: say not found on PATH\n2026-11-27 10:00:00 twr speak: default: connected\ntwr speak: the hub went away\n";
    expect(stderrError(stale, /^.*twr speak:\s*/, 1)).toBe("the hub went away");
    expect(stderrError(stale, /^.*twr speak:\s*/)).toBe("the hub went away");
    // Clap ended it (exit code 2): its error line, whatever follows it.
    expect(
      stderrError(
        "error: invalid value 'x' for '--rate <WPM>'\n\nUsage: twr speak [OPTIONS]\n       twr speak --ssh <HOST>\n\nFor more information, try '--help'.\n",
        undefined,
        2,
      ),
    ).toBe("invalid value 'x' for '--rate <WPM>'");
    // An error line that is the last one is the reason.
    expect(stderrError("twr: starting\nerror: no voice\n", undefined, 1)).toBe(
      "no voice",
    );
  });
  it.runIf(existsSync(builtTwr))(
    "says the built twr's usage error",
    async () => {
      const run = await runWithInput(
        builtTwr,
        ["speak", "--control", "stdio", "--bogus-flag"],
        undefined,
        process.env,
        10000,
      );
      expect(run.code).toBe(2);
      expect(run.stderr.trim().split("\n").pop()).toMatch(/--help/);
      expect(stderrError(run.stderr)).toBe(
        "unexpected argument '--bogus-flag' found",
      );
    },
  );
  it("says why the download failed", async () => {
    const { DesktopVoice } = await import("../desktop/voice");
    const voice = new DesktopVoice(
      () => "/bin/sh",
      () => process.env,
      () => {},
    );
    // `sh voice setup`: no such script, a nonzero exit with a line on stderr.
    await expect(voice.setup()).rejects.toThrow(/voice/);
  });
});

describe("desktop voice: the recognizer kept warm and the speaker", async () => {
  const { DesktopVoice, speakerName } = await import("../desktop/voice");
  const {
    mkdtempSync,
    writeFileSync,
    chmodSync,
    readFileSync,
    rmSync,
    existsSync,
  } = await import("node:fs");
  const { join } = await import("node:path");
  const { tmpdir } = await import("node:os");
  /**
   * A stand-in `twr` (Node): `voice serve --stdio` answers per `MODE` (`ok`, `error`, `crash`
   * on the first request, `old`: an older twr without it), `voice transcribe` answers "from
   * cli", `speak` says it is attached. Every run and request is logged. `speak.engine`: the
   * engine its first line names (`spd`; empty: none); `speak.instance`: the instance it names
   * (none by default, as an older twr); `speak.stopped`: its last line as it quits (`true`,
   * `false`, or `none`: no such line).
   */
  const fake = (
    mode: string,
    options = {},
    silence = "ok",
    speak: {
      engine?: string;
      instance?: string;
      stopped?: "true" | "false" | "none";
    } = {},
  ) => {
    const dir = mkdtempSync(join(tmpdir(), "twr-voice-serve-"));
    onTestFinished(() => rmSync(dir, { recursive: true, force: true }));
    const log = join(dir, "log");
    const twr = join(dir, "twr");
    writeFileSync(
      twr,
      `#!${process.execPath}
const fs = require("fs");
const log = (s) => fs.appendFileSync(${JSON.stringify(log)}, s + "\\n");
const [cmd, sub] = process.argv.slice(2);
const mode = ${JSON.stringify(mode)};
const silence = ${JSON.stringify(silence)};
const engine = ${JSON.stringify(speak.engine ?? "spd")};
const stoppedLine = ${JSON.stringify(speak.stopped ?? "true")};
const instance = ${JSON.stringify(speak.instance ?? "")};
const speakerLine = (extra) => JSON.stringify({ type: "speaker", device: "dev-1", name: "x", ...(engine ? { engine } : {}), ...(instance ? { instance } : {}), ...extra });
// As \`twr speak\` quits: its last line, then its exit.
const quit = () => stoppedLine === "none" ? process.exit(0)
  : process.stdout.write(JSON.stringify({ type: "stopped", silenced: stoppedLine === "true" }) + "\\n", () => process.exit(0));
log(process.argv.slice(2).join(" "));
// Writes \`s\` in two, \`ñ\`'s two bytes on either side.
const split = (stream, s) => new Promise((done) => {
  const b = Buffer.from(s);
  const i = b.indexOf(Buffer.from("ñ")) + 1;
  stream.write(b.subarray(0, i), () => setTimeout(() => stream.write(b.subarray(i), done), 60));
});
if (cmd === "speech" && sub === "silence") {
  // As \`spd-say -C\`, waited for: it takes a while.
  if (silence === "slow") setTimeout(() => { log("silence done"); process.exit(0); }, 400);
  else if (silence === "fail") { process.stderr.write("twr: spd-say -C failed\\n"); process.exit(1); }
  else if (silence === "hang") setInterval(() => {}, 1000);
  else { log("silence done"); process.exit(0); }
} else if (cmd === "voice" && sub === "serve") {
  if (mode === "old" || mode === "command-old") { process.stderr.write("error: unrecognized subcommand 'serve'\\n"); process.exit(2); }
  process.stdout.write(JSON.stringify(mode === "unfeatured" ? { type: "ready", protocol: 1 } : { type: "ready", protocol: 1, features: mode==="pair"?["local_only","adaptive"]:["local_only"] }) + "\\n");
  let buf = "";
  process.stdin.on("data", (d) => {
    buf += d;
    let end;
    while ((end = buf.indexOf("\\n")) >= 0) {
      const req = JSON.parse(buf.slice(0, end));
      buf = buf.slice(end + 1);
      log("request " + req.op + " " + (req.hint || []).join(",") + " " + (req.wav ? Buffer.from(req.wav, "base64").length : 0) + (req.local_only === true ? " local" : ""));
      if (mode === "crash") process.exit(1);
      if (mode === "hang") continue;
      const answer = req.op === "warm" ? { id: req.id, warm: true }
        : req.adaptive && req.local_only ? {id:req.id,text:req.preview?"draft":"",via:req.preview?"small":"withheld"}
        : mode === "error" ? { id: req.id, error: "whisper-cli: no text after 60 seconds" }
        : mode === "command" && req.local_only ? { id: req.id, error: "the recognizer is not local" }
        : mode === "split" ? { id: req.id, text: "hasta mañana", via: "whisper-server" }
        : { id: req.id, text: "from serve", via: "whisper-server" };
      if (mode === "split") split(process.stdout, JSON.stringify(answer) + "\\n");
      else process.stdout.write(JSON.stringify(answer) + "\\n");
    }
  });
  process.stdin.on("end", () => { log("eof"); process.exit(0); });
  // As a twr whose blocking read of stdin held its exit up: SIGTERM alone never ends it.
  if (mode === "hang") process.on("SIGTERM", () => log("term"));
} else if (cmd === "voice" && sub === "transcribe") {
  if (mode.startsWith("command") && process.argv.includes("--local-only")) { process.stderr.write("twr: the recognizer is not local\\n"); process.exit(1); }
  process.stdin.resume();
  process.stdin.on("end", () => console.log(JSON.stringify({ text: "from cli" })));
} else if (cmd === "speak" && (mode === "detach" || mode === "old-detach")) {
  const say = (v) => console.log(JSON.stringify(v));
  const state = (ws, playing, reading) => say({ type: "state", workspace: ws, playing, paused: false, queued: 0, live: true, following: false, error: null, ...(reading ? { reading } : {}) });
  const note = (s) => setTimeout(() => process.stderr.write(s + "\\n"), 0);
  process.stdout.write(speakerLine(mode === "detach" ? { features: ["detached"] } : {}) + "\\n");
  const at = (ms, f) => setTimeout(f, ms);
  at(50, () => { say({ type: "attached", device: "dev-1", workspace: "default", attachment: "att-1" }); say({ type: "attached", device: "dev-1", workspace: "ws-2", attachment: "att-2" }); });
  // ws-2's reply is read (every workspace's line says the speaker speaks).
  at(100, () => { state("ws-2", true, { thread: "c-2", seq: 3 }); state("default", true); });
  if (mode === "detach") {
    // ws-2 disconnects while its request is still said: it goes on being reported.
    at(150, () => { say({ type: "detached", workspace: "ws-2" }); note("twr speak: ws-2: disconnected (the hub stopped)"); });
    at(200, () => { state("ws-2", false); });
    at(250, () => say({ type: "attached", device: "dev-1", workspace: "ws-2", attachment: "att-3" }));
    // A note of a disconnect read after the reconnect's line: not the speaker's word on it.
    at(300, () => note("twr speak: ws-2: disconnected (late)"));
  } else {
    at(150, () => note("2026-11-27 10:00:00 twr speak: ws-2: disconnected (the hub stopped)"));
  }
  // Another workspace's idle update: the speaker is quiet now.
  at(350, () => state("default", false));
  at(400, () => log("speak done"));
  process.stdin.on("data", (d) => { if (String(d).includes("quit")) quit(); });
} else if (cmd === "speak" && mode === "split-speak") {
  console.log(JSON.stringify({ type: "speaker", device: "dev-1", name: "x" }));
  split(process.stdout, JSON.stringify({ type: "state", workspace: "default", playing: false, paused: false, queued: 0, live: true, following: false, error: "mañana falló" }) + "\\n")
    .then(() => split(process.stderr, "twr speak: mañana no habla\\n"))
    .then(() => process.exit(1));
} else if (cmd === "speak") {
  if (mode === "stale-error") { process.stderr.write("error: speech engine: say not found on PATH\\n2026-11-27 10:00:00 twr speak: default: connected; live reading on\\ntwr speak: the state file is unreadable\\n"); process.exit(1); }
  if (mode === "early-exit") { console.log(speakerLine({})); setTimeout(() => { process.stderr.write("twr speak: the state file is unreadable\\n"); process.exit(1); }, 20); return; }
  if (mode === "standby") {
    console.log(speakerLine({}));
    setTimeout(() => process.stderr.write("twr speak: standing by: another speaker of this machine speaks for these hubs\\n"), 20);
    process.stdin.on("data", (d) => { if (String(d).includes("quit")) quit(); });
    return;
  }
  if (mode === "unknown-flag") { process.stderr.write("error: unexpected argument '--request-only' found\\n\\n  tip: to pass '--request-only' as a value, use '-- --request-only'\\n\\nUsage: twr speak --control <MODE>\\n\\nFor more information, try '--help'.\\n"); process.exit(2); }
  console.log(speakerLine({}));
  let n = 0;
  const attached = (ws) => console.log(JSON.stringify(mode === "old-speak" ? { type: "attached", device: "dev-1" } : { type: "attached", device: "dev-1", workspace: ws, attachment: "att-" + ++n, ...(process.argv.includes("--request-only") ? { request_only: true } : {}) }));
  setTimeout(() => attached("default"), 50);
  setTimeout(() => attached("ws-2"), 100);
  setTimeout(() => process.stderr.write("2026-11-27 10:00:00 twr speak: ws-2: disconnected (the hub stopped)\\n"), 150);
  setTimeout(() => process.stderr.write("twr speak: standing by: another speaker of this machine speaks for these hubs\\n"), 200);
  setTimeout(() => attached("default"), 300);
  if (mode === "reading") {
    const state = (reading) => console.log(JSON.stringify({ type: "state", workspace: "default", playing: !!reading, paused: false, queued: 0, live: false, following: false, error: null, ...(reading ? { reading } : {}), request_only: true }));
    setTimeout(() => state({ thread: "c-1", seq: 7, chunk: 2, of: 3, text: "The api tests pass." }), 350);
    setTimeout(() => state({ thread: "c-1", seq: 7, chunk: "two", text: 5 }), 375);
    setTimeout(() => state(undefined), 400);
  }
  if (mode === "follow") {
    const state = (playing, following) => console.log(JSON.stringify({ type: "state", workspace: "default", playing, paused: false, queued: 0, live: false, following, error: null }));
    setTimeout(() => state(true, true), 350);
    setTimeout(() => state(false, true), 400);
    setTimeout(() => state(false, false), 450);
  }
  if (mode === "deaf-speak" || mode === "stubborn-speak") {
    // As a speaker standing by in an older twr: its controls are not read.
    process.stdin.on("data", () => {});
    process.on("SIGTERM", () => { log("speak term"); if (mode === "deaf-speak") process.exit(0); });
    setInterval(() => {}, 1000);
  } else process.stdin.on("data", (d) => { if (String(d).includes("quit")) quit(); });
}
`,
    );
    chmodSync(twr, 0o755);
    const events: {
      speaker: {
        playing?: boolean;
        following?: boolean;
        attached?: boolean;
        attachedWorkspaces?: string[];
        attachments?: Record<string, string>;
        device?: string;
        running?: boolean;
      };
    }[] = [];
    const voice = new DesktopVoice(
      () => twr,
      () => process.env,
      (e) => events.push(e as never),
      options,
    );
    const runs = () =>
      existsSync(log) ? readFileSync(log, "utf8").trim().split("\n") : [];
    return { voice, runs, events };
  };
  const wav = encodeWav(new Float32Array(16000));
  const until = async (ok: () => boolean) => {
    for (let i = 0; i < 200 && !ok(); i++)
      await new Promise((r) => setTimeout(r, 10));
    expect(ok()).toBe(true);
  };
  it("recognizes through `twr voice serve`, warmed when capture starts", async () => {
    const f = fake("ok");
    f.voice.warm();
    await until(() => f.runs().includes("request warm  0"));
    expect(await f.voice.transcribe(wav, ["api", "docs"])).toEqual({
      text: "from serve",
    });
    expect(await f.voice.transcribe(wav, [])).toEqual({ text: "from serve" });
    const runs = f.runs();
    expect(runs.filter((r) => r === "voice serve --stdio")).toHaveLength(1);
    expect(runs).toContain(`request transcribe api,docs ${wav.length}`);
    expect(runs.some((r) => r.startsWith("voice transcribe"))).toBe(false);
    f.voice.dispose();
    await until(() => f.runs().includes("eof"));
  });
  it("never falls back to a command after a disagreement or on an old engine", async () => {
    for (const mode of ["pair", "ok"]) {
      const f = fake(mode);
      try {
        if (mode === "pair")
          expect(
            await f.voice.transcribe(wav, [], { manual: "preview" }),
          ).toEqual({ text: "draft" });
        await expect(
          f.voice.transcribe(wav, [], { manual: "adaptive" }),
        ).rejects.toThrow(mode === "pair" ? "disagreed" : "Update TWR");
        expect(f.runs().some((r) => r.startsWith("voice transcribe"))).toBe(
          false,
        );
      } finally {
        f.voice.dispose();
      }
    }
  });
  it("asks for a local recognizer only when told, on either path", async () => {
    const f = fake("command");
    // Through serve: `local_only`, and its refusal is the error.
    await expect(
      f.voice.transcribe(wav, [], { localOnly: true }),
    ).rejects.toThrow("not local");
    expect(await f.voice.transcribe(wav, [])).toEqual({ text: "from serve" });
    expect(await f.voice.transcribe(wav, [], { localOnly: false })).toEqual({
      text: "from serve",
    });
    const requests = f.runs().filter((r) => r.startsWith("request transcribe"));
    expect(requests).toEqual([
      `request transcribe  ${wav.length} local`,
      `request transcribe  ${wav.length}`,
      `request transcribe  ${wav.length}`,
    ]);
    await expect(
      f.voice.transcribe(wav, [], { localOnly: "yes" }),
    ).rejects.toThrow();
    f.voice.dispose();
    // A serve that does not say it takes `local_only` is not asked: the CLI is, with
    // `--local-only`.
    const old = fake("unfeatured");
    expect(await old.voice.transcribe(wav, [], { localOnly: true })).toEqual({
      text: "from cli",
    });
    expect(old.runs()).toContain("voice transcribe --json --local-only");
    expect(
      old.runs().filter((r) => r.startsWith("request transcribe")),
    ).toEqual([]);
    old.voice.dispose();
    // The CLI's refusal is the error (no serve: an older twr).
    const cli = fake("command-old");
    await expect(
      cli.voice.transcribe(wav, [], { localOnly: true }),
    ).rejects.toThrow("not local");
    expect(cli.runs()).toContain("voice transcribe --json --local-only");
  });
  it("says the recognizer's error as the CLI would", async () => {
    const f = fake("error");
    await expect(f.voice.transcribe(wav, [])).rejects.toThrow(
      "whisper-cli: no text after 60 seconds",
    );
    f.voice.dispose();
  });
  it("restarts a crashed serve once, then uses the CLI; the recording is never lost", async () => {
    const f = fake("crash");
    expect(await f.voice.transcribe(wav, [])).toEqual({ text: "from cli" });
    expect(await f.voice.transcribe(wav, [])).toEqual({ text: "from cli" });
    expect(await f.voice.transcribe(wav, [])).toEqual({ text: "from cli" });
    const runs = f.runs();
    expect(runs.filter((r) => r === "voice serve --stdio")).toHaveLength(2);
    expect(runs.filter((r) => r.startsWith("voice transcribe"))).toHaveLength(
      3,
    );
  });
  it("retires a serve that stops answering at once: its stdin closed, the next recording on a new one", async () => {
    const f = fake("hang", { transcribeTimeout: 300 });
    expect(await f.voice.transcribe(wav, [])).toEqual({ text: "from cli" });
    // Retired as it timed out, not once it exits: its stdin ends it.
    await until(() => f.runs().filter((r) => r === "eof").length === 1);
    expect(await f.voice.transcribe(wav, [])).toEqual({ text: "from cli" });
    await until(() => f.runs().filter((r) => r === "eof").length === 2);
    // Two that hung: the CLI from now on, at once.
    expect(await f.voice.transcribe(wav, [])).toEqual({ text: "from cli" });
    const runs = f.runs();
    expect(runs.filter((r) => r === "voice serve --stdio")).toHaveLength(2);
    expect(runs.filter((r) => r.startsWith("request transcribe"))).toHaveLength(
      2,
    );
    expect(runs.filter((r) => r.startsWith("voice transcribe"))).toHaveLength(
      3,
    );
  });
  it("uses the CLI with a twr that has no serve, without trying it again", async () => {
    const f = fake("old");
    f.voice.warm();
    expect(await f.voice.transcribe(wav, ["api"])).toEqual({
      text: "from cli",
    });
    expect(await f.voice.transcribe(wav, [])).toEqual({ text: "from cli" });
    const runs = f.runs();
    expect(runs.filter((r) => r === "voice serve --stdio")).toHaveLength(1);
    expect(runs).toContain("voice transcribe --json --expect api");
  });
  it("starts the speaker for one workspace when given one", async () => {
    const f = fake("ok");
    await f.voice.speakerControl("start", "ws-2");
    await until(() => f.runs().some((r) => r.startsWith("speak ")));
    expect(f.runs().find((r) => r.startsWith("speak "))).toMatch(
      /^speak --workspace=ws-2 --control stdio /,
    );
    await f.voice.speakerControl("stop");
  });
  it("starts the speaker request-only when asked, without announcements", async () => {
    const plain = fake("ok");
    await plain.voice.speakerControl("start");
    await until(() => plain.runs().some((r) => r.startsWith("speak ")));
    expect(plain.runs().find((r) => r.startsWith("speak "))).toMatch(
      /^speak --control stdio --announce --name /,
    );
    await plain.voice.speakerControl("stop");
    const only = fake("reading", { requestOnly: true });
    await only.voice.speakerControl("start");
    await until(() => only.runs().some((r) => r.startsWith("speak ")));
    const run = only.runs().find((r) => r.startsWith("speak "))!;
    expect(run).toMatch(/^speak --control stdio --request-only --name /);
    expect(run).not.toContain("--announce");
    // Each registration says it: published once attached, cleared while it stands by.
    const requestOnly = () =>
      only.events.map((e) => [
        e.speaker.attached,
        (e.speaker as { requestOnly?: boolean }).requestOnly,
      ]);
    await until(() => requestOnly().some(([a, r]) => a && r === true));
    await until(() =>
      requestOnly().some(
        ([a, r], i, all) =>
          !a && r === false && all.slice(0, i).some(([, r]) => r === true),
      ),
    );
    await until(() => requestOnly().at(-1)?.[1] === true);
    expect(
      plain.events.some(
        (e) => (e.speaker as { requestOnly?: boolean }).requestOnly,
      ),
    ).toBe(false);
    // The message being said, by its ids, then none.
    const reading = () =>
      only.events.map((e) => (e.speaker as { reading?: unknown }).reading);
    await until(() => reading().some((r) => r !== undefined));
    await until(() => reading().at(-1) === undefined);
    // With the utterance being said and its words; what is not a count or words is left out.
    expect(reading().filter((r) => r !== undefined)).toEqual([
      {
        workspace: "default",
        thread: "c-1",
        seq: 7,
        chunk: 2,
        of: 3,
        text: "The api tests pass.",
      },
      { workspace: "default", thread: "c-1", seq: 7 },
    ]);
    await only.voice.speakerControl("stop");
  });
  it("says why a twr older than --request-only refused it", async () => {
    const f = fake("unknown-flag", { requestOnly: true });
    await f.voice.speakerControl("start");
    const error = () =>
      f.events
        .map((e) => (e.speaker as { error?: string }).error)
        .find(Boolean);
    await until(() => error() !== undefined);
    expect(error()).toBe("unexpected argument '--request-only' found");
    expect(f.events.at(-1)?.speaker.running).toBe(false);
  });
  it("publishes a follow under way between its messages, while nothing plays", async () => {
    const f = fake("follow");
    await f.voice.speakerControl("start");
    const seen = () =>
      f.events.map((e) => [e.speaker.playing, e.speaker.following]);
    await until(() =>
      seen().some(([playing, following]) => !playing && following === false),
    );
    const states = seen().filter(([, following]) => following !== undefined);
    expect(states).toEqual([
      [true, true],
      [false, true],
      [false, false],
    ]);
    await f.voice.speakerControl("stop");
  });
  it("publishes attached once the hub registered the speaker, and not while it stands by", async () => {
    const f = fake("ok");
    const s = await f.voice.speakerControl("start");
    expect(s.attached).toBe(false);
    expect(s.attachedWorkspaces).toEqual([]);
    const attached = () => f.events.map((e) => e.speaker.attached);
    await until(() => attached().includes(true));
    expect(f.events.at(-1)!.speaker.device).toBe("dev-1");
    await until(() => attached().lastIndexOf(false) > attached().indexOf(true));
    await until(() => attached().at(-1) === true);
    await f.voice.speakerControl("stop");
    await until(() => f.events.at(-1)!.speaker.attached === false);
    expect(f.events.at(-1)!.speaker).toMatchObject({
      running: false,
      attachedWorkspaces: [],
    });
  });
  it("names the workspaces whose hubs registered the speaker", async () => {
    const f = fake("ok");
    await f.voice.speakerControl("start");
    const seen = () =>
      f.events.map((e) => [
        e.speaker.attached,
        (e.speaker.attachedWorkspaces ?? []).join(","),
      ]);
    await until(() => seen().filter(([a]) => a).length >= 4);
    // Each change once: attached to default, to ws-2 as well, ws-2 disconnected, standing
    // by (none), attached to default again.
    const changes = seen().filter(
      (v, i, all) => i === 0 || v.join() !== all[i - 1].join(),
    );
    expect(changes).toEqual([
      [false, ""],
      [true, "default"],
      [true, "default,ws-2"],
      [true, "default"],
      [false, ""],
      [true, "default"],
    ]);
    await f.voice.speakerControl("stop");
    await until(() => f.events.at(-1)!.speaker.running === false);
    expect(f.events.at(-1)!.speaker.attachedWorkspaces).toEqual([]);
  });
  it("names each workspace's registration of the speaker, until it is gone", async () => {
    const f = fake("ok");
    const s = await f.voice.speakerControl("start");
    expect(s.attachments).toEqual({});
    const seen = () =>
      f.events.map((e) => JSON.stringify(e.speaker.attachments ?? {}));
    await until(() => seen().includes(JSON.stringify({ default: "att-3" })));
    const changes = seen().filter((v, i, all) => i === 0 || v !== all[i - 1]);
    // Attached to default, to ws-2 as well, ws-2 disconnected, standing by (none), attached
    // to default again: a new registration, a new id.
    expect(changes.map((c) => JSON.parse(c))).toEqual([
      {},
      { default: "att-1" },
      { default: "att-1", "ws-2": "att-2" },
      { default: "att-1" },
      {},
      { default: "att-3" },
    ]);
    await f.voice.speakerControl("stop");
    await until(() => f.events.at(-1)!.speaker.running === false);
    expect(f.events.at(-1)!.speaker.attachments).toEqual({});
  });
  it("stops a speaker that ignores quit: SIGTERM, then SIGKILL", async () => {
    const grace = { speakerQuitGrace: 200, speakerTermGrace: 300 };
    const ended = (f: ReturnType<typeof fake>) =>
      f.events.at(-1)?.speaker.running === false;
    const deaf = fake("deaf-speak", grace);
    await deaf.voice.speakerControl("start");
    await until(() => deaf.events.some((e) => e.speaker.attached));
    const t0 = Date.now();
    await deaf.voice.speakerControl("stop");
    await until(() => ended(deaf));
    expect(Date.now() - t0).toBeGreaterThanOrEqual(150);
    expect(deaf.runs()).toContain("speak term");

    const stubborn = fake("stubborn-speak", grace);
    await stubborn.voice.speakerControl("start");
    await until(() => stubborn.events.some((e) => e.speaker.attached));
    const t1 = Date.now();
    await stubborn.voice.speakerControl("stop");
    await until(() => ended(stubborn));
    expect(Date.now() - t1).toBeGreaterThanOrEqual(450);
    expect(stubborn.runs()).toContain("speak term");

    // One that quits when told is never signalled.
    const ok = fake("ok", grace);
    await ok.voice.speakerControl("start");
    await ok.voice.speakerControl("stop");
    await until(() => ended(ok));
    await new Promise((r) => setTimeout(r, 600));
    expect(ok.runs()).not.toContain("speak term");
  });
  it("forgets a workspace that disconnected once what it still said of it is over", async () => {
    const f = fake("detach");
    await f.voice.speakerControl("start");
    type Seen = {
      playing?: boolean;
      reading?: unknown;
      attachments?: Record<string, string>;
    };
    const seen = () => f.events.map((e) => e.speaker as Seen);
    await until(() => f.runs().includes("speak done"));
    // Detached (its registration gone) while its request is still read: still playing.
    const both = seen().findIndex((s) => s.attachments?.["ws-2"] === "att-2");
    expect(both).toBeGreaterThan(0);
    const detached = seen().findIndex(
      (s, i) => i > both && s.attachments && !("ws-2" in s.attachments),
    );
    expect(detached).toBeGreaterThan(both);
    expect(seen()[detached]).toMatchObject({
      playing: true,
      reading: { workspace: "ws-2", thread: "c-2", seq: 3 },
    });
    // Its idle line, then another workspace's: quiet, nothing being read. The late note of
    // the disconnect drops nothing of the registration made since.
    expect(seen().at(-1)).toMatchObject({
      playing: false,
      reading: undefined,
      attachments: { default: "att-1", "ws-2": "att-3" },
    });
    await f.voice.speakerControl("stop");
  });
  it("with an older twr, forgets a workspace's state at its disconnect", async () => {
    const f = fake("old-detach");
    await f.voice.speakerControl("start");
    await until(() => f.runs().includes("speak done"));
    const last = f.events.at(-1)!.speaker as {
      playing?: boolean;
      reading?: unknown;
      attachedWorkspaces?: string[];
    };
    // Without it, ws-2's last state (playing, reading c-2) would stay for good.
    expect(last).toMatchObject({
      playing: false,
      reading: undefined,
      attachedWorkspaces: ["default"],
    });
    expect(
      f.events.some(
        (e) =>
          (e.speaker as { reading?: { thread: string } }).reading?.thread ===
          "c-2",
      ),
    ).toBe(true);
    await f.voice.speakerControl("stop");
  });
  it("says why the speaker could not start, once it is over", async () => {
    const events: { speaker: { running?: boolean; error?: string } }[] = [];
    const voice = new DesktopVoice(
      () => join(tmpdir(), "no-such-twr-here"),
      () => process.env,
      (e) => events.push(e as never),
    );
    await voice.speakerControl("start");
    await until(() => events.at(-1)?.speaker.running === false);
    expect(events.at(-1)!.speaker.error).toMatch(/ENOENT/);
    expect(events.filter((e) => e.speaker.running === false)).toHaveLength(1);
  });
  it("says why the speaker ended, not an error line it said before", async () => {
    const f = fake("stale-error");
    await f.voice.speakerControl("start");
    await until(() => f.events.at(-1)?.speaker.running === false);
    expect((f.events.at(-1)!.speaker as { error?: string }).error).toBe(
      "the state file is unreadable",
    );
  });
  it("decodes a character split between reads of serve and of the speaker", async () => {
    const f = fake("split");
    const { text } = await f.voice.transcribe(wav, []);
    expect(text).toBe("hasta mañana");
    const s = fake("split-speak");
    await s.voice.speakerControl("start");
    await until(() =>
      s.events.some(
        (e) => (e.speaker as { error?: string }).error === "mañana falló",
      ),
    );
    await until(() => s.events.at(-1)?.speaker.running === false);
    expect((s.events.at(-1)!.speaker as { error?: string }).error).toBe(
      "mañana no habla",
    );
  });
  it("silences a speaker's engine before saying a killed speaker ended", async () => {
    const grace = { speakerQuitGrace: 100, speakerTermGrace: 150 };
    // Ignores quit and SIGTERM: killed. Its end is said only once the silence is over.
    const f = fake("stubborn-speak", grace, "slow");
    const seen: string[][] = [];
    const voice = f.voice as unknown as { emit: (e: unknown) => void };
    const emit = voice.emit;
    voice.emit = (e) => {
      if ((e as { speaker?: { running?: boolean } }).speaker?.running === false)
        seen.push(f.runs());
      emit(e);
    };
    await f.voice.speakerControl("start");
    await until(() => f.events.some((e) => e.speaker.attached));
    await f.voice.speakerControl("stop");
    // The engine it named on its first line.
    await until(() => f.runs().includes("speech silence --engine spd"));
    // A start meanwhile waits for it: the new speaker can't be cut by it.
    const started = f.voice.speakerControl("start");
    await until(
      () => f.events.at(-1)?.speaker.running === false || seen.length > 0,
    );
    expect(seen).toHaveLength(1);
    expect(seen[0]).toContain("silence done");
    const end = f.events.find((e) => e.speaker.running === false)!.speaker;
    expect((end as { silenced?: boolean }).silenced).toBe(true);
    // The engine it named stays on its end, for a host's own silence.
    expect((end as { engine?: string }).engine).toBe("spd");
    await started;
    const speak = "speak --control stdio --announce --name " + speakerName();
    await until(() => f.runs().filter((r) => r === speak).length === 2);
    const runs = f.runs();
    expect(runs.lastIndexOf(speak)).toBeGreaterThan(
      runs.indexOf("silence done"),
    );
    await until(() => f.events.at(-1)?.speaker.running === true);
    expect((f.events.at(-1)!.speaker as { silenced?: boolean }).silenced).toBe(
      undefined,
    );
    await f.voice.speakerControl("stop");
    await until(() => f.events.at(-1)?.speaker.running === false);
  });
  it("names a killed speaker's instance to its silence", async () => {
    const grace = { speakerQuitGrace: 100, speakerTermGrace: 150 };
    const id = "0123456789abcdef0123456789abcdef";
    const f = fake("stubborn-speak", grace, "ok", { instance: id });
    await f.voice.speakerControl("start");
    await until(() => f.events.some((e) => e.speaker.attached));
    await f.voice.speakerControl("stop");
    await until(() => f.events.at(-1)?.speaker.running === false);
    expect(f.runs()).toContain(`speech silence --engine spd --speaker ${id}`);
    // Kept on its end, for a host's own silence.
    expect((f.events.at(-1)!.speaker as { instance?: string }).instance).toBe(
      id,
    );
    expect((f.events.at(-1)!.speaker as { silenced?: boolean }).silenced).toBe(
      true,
    );
    // Not an instance twr gives: not passed on.
    const odd = fake("stubborn-speak", grace, "ok", { instance: "../x" });
    await odd.voice.speakerControl("start");
    await until(() => odd.events.some((e) => e.speaker.attached));
    await odd.voice.speakerControl("stop");
    await until(() => odd.events.at(-1)?.speaker.running === false);
    expect(odd.runs()).toContain("speech silence --engine spd");
  });
  it("says a silence that failed or did not finish", async () => {
    const grace = {
      speakerQuitGrace: 100,
      speakerTermGrace: 150,
      speakerSilenceTimeout: 300,
    };
    const silenced = (f: ReturnType<typeof fake>) =>
      (f.events.at(-1)!.speaker as { silenced?: boolean }).silenced;
    // SIGTERM ends it, after it was escalated to; `twr speech silence --engine spd` fails
    // (`spd-say` gone since): not silenced, though its exit was 0.
    const failing = fake("deaf-speak", grace, "fail");
    await failing.voice.speakerControl("start");
    await until(() => failing.events.some((e) => e.speaker.attached));
    await failing.voice.speakerControl("stop");
    await until(() => failing.events.at(-1)?.speaker.running === false);
    expect(failing.runs()).toContain("speech silence --engine spd");
    expect(silenced(failing)).toBe(false);

    const hung = fake("deaf-speak", grace, "hang");
    await hung.voice.speakerControl("start");
    await until(() => hung.events.some((e) => e.speaker.attached));
    await hung.voice.speakerControl("stop");
    await until(() => hung.events.at(-1)?.speaker.running === false);
    expect(silenced(hung)).toBe(false);

    // Killed, its first line naming no engine: nothing to aim a silence at, not silenced.
    const nameless = fake("stubborn-speak", grace, "ok", { engine: "" });
    await nameless.voice.speakerControl("start");
    await until(() => nameless.events.some((e) => e.speaker.attached));
    await nameless.voice.speakerControl("stop");
    await until(() => nameless.events.at(-1)?.speaker.running === false);
    expect(nameless.runs().some((r) => r.startsWith("speech silence"))).toBe(
      false,
    );
    expect(silenced(nameless)).toBe(false);
  });
  it("takes a clean quit's word on its engine from its last line", async () => {
    const silenced = (f: ReturnType<typeof fake>) =>
      (f.events.at(-1)!.speaker as { silenced?: boolean }).silenced;
    const quit = async (f: ReturnType<typeof fake>) => {
      await f.voice.speakerControl("start");
      await until(() => f.events.some((e) => e.speaker.attached));
      await f.voice.speakerControl("stop");
      await until(() => f.events.at(-1)?.speaker.running === false);
    };
    // Its own stop worked: silenced, nothing run.
    const clean = fake("ok");
    await quit(clean);
    await new Promise((r) => setTimeout(r, 300));
    expect(clean.runs().some((r) => r.startsWith("speech silence"))).toBe(
      false,
    );
    expect(silenced(clean)).toBe(true);

    // Its `spd-say -C` failed, though it exited 0: not silenced, the mic must not open.
    const failed = fake("ok", {}, "ok", { stopped: "false" });
    await quit(failed);
    expect(failed.runs().some((r) => r.startsWith("speech silence"))).toBe(
      false,
    );
    expect(silenced(failed)).toBe(false);

    // No last line: the engine it named is silenced before its end is said.
    const unsaid = fake("ok", {}, "slow", { stopped: "none" });
    const seen: string[][] = [];
    const voice = unsaid.voice as unknown as { emit: (e: unknown) => void };
    const emit = voice.emit;
    voice.emit = (e) => {
      if ((e as { speaker?: { running?: boolean } }).speaker?.running === false)
        seen.push(unsaid.runs());
      emit(e);
    };
    await quit(unsaid);
    expect(seen[0]).toContain("speech silence --engine spd");
    expect(seen[0]).toContain("silence done");
    expect(silenced(unsaid)).toBe(true);

    // Neither a last line nor an engine: not silenced, nothing run.
    const blank = fake("ok", {}, "ok", { engine: "", stopped: "none" });
    await quit(blank);
    expect(blank.runs().some((r) => r.startsWith("speech silence"))).toBe(
      false,
    );
    expect(silenced(blank)).toBe(false);
  });
  it("silences nothing for a speaker no hub attached", async () => {
    const grace = { speakerQuitGrace: 100, speakerTermGrace: 150 };
    const silenced = (f: ReturnType<typeof fake>) =>
      (f.events.at(-1)!.speaker as { silenced?: boolean }).silenced;
    const nothingRun = (f: ReturnType<typeof fake>) =>
      expect(f.runs().some((r) => r.startsWith("speech silence"))).toBe(false);
    // Ended by itself (an error) before it attached: its end said at once.
    const crashed = fake("stale-error");
    await crashed.voice.speakerControl("start");
    await until(() => crashed.events.at(-1)?.speaker.running === false);
    nothingRun(crashed);
    expect(silenced(crashed)).toBe(undefined);
    const early = fake("early-exit");
    await early.voice.speakerControl("start");
    await until(() => early.events.at(-1)?.speaker.running === false);
    nothingRun(early);
    expect(silenced(early)).toBe(undefined);
    expect((early.events.at(-1)!.speaker as { error?: string }).error).toBe(
      "the state file is unreadable",
    );

    // Standing by for another speaker, then quit (it played nothing).
    const standing = fake("standby", grace, "ok", { stopped: "none" });
    await standing.voice.speakerControl("start");
    await until(() => standing.runs().some((r) => r.startsWith("speak ")));
    await new Promise((r) => setTimeout(r, 100));
    await standing.voice.speakerControl("stop");
    await until(() => standing.events.at(-1)?.speaker.running === false);
    await new Promise((r) => setTimeout(r, 200));
    nothingRun(standing);
    expect(silenced(standing)).toBe(undefined);

    // Quit before any hub attached it.
    const soon = fake("ok", {}, "ok", { stopped: "none" });
    await soon.voice.speakerControl("start");
    await soon.voice.speakerControl("stop");
    await until(() => soon.events.at(-1)?.speaker.running === false);
    await new Promise((r) => setTimeout(r, 200));
    nothingRun(soon);
    expect(silenced(soon)).toBe(undefined);
  });
  it("with an older twr, whose attached line names no workspace, says only attached", async () => {
    const f = fake("old-speak");
    await f.voice.speakerControl("start");
    await until(() => f.events.some((e) => e.speaker.attached));
    expect(f.events.at(-1)!.speaker.attachedWorkspaces).toEqual([]);
    await f.voice.speakerControl("stop");
  });
});

const tick = () => new Promise((r) => setTimeout(r, 0));

describe("voice session races (review regressions)", () => {
  it("resumes the speaker it paused when recognition fails", async () => {
    const r = rig();
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    await r.session.press();
    expect(r.log).toContain("speaker:pause");
    r.events().error("whisper timed out");
    await tick();
    expect(r.log.slice(-1)).toEqual(["speaker:resume"]);
    expect(r.session.state.phase).toBe("error");
  });
  it("refuses a new recording while one is being sent, and never loses the release", async () => {
    let finish!: (v: Record<string, string>) => void;
    const r = rig(undefined, {
      submit: () => new Promise((resolve) => (finish = resolve)),
    });
    await r.session.begin();
    r.events().speechStart();
    r.events().final("check the docs");
    await tick();
    expect(r.session.state.phase).toBe("sending");
    expect(r.session.idle).toBe(false);
    await r.session.press();
    expect(r.log.filter((l) => l === "start:hands-free")).toHaveLength(1);
    finish({ action: "delegate" });
    await tick();
    await tick();
    expect(r.session.state.phase).toBe("listening");
    expect(r.session.idle).toBe(false);
    await r.session.end();
    expect(r.session.idle).toBe(true);
  });
  it("holds the speaker until the last of overlapping utterances is handled", async () => {
    let finish!: (v: Record<string, string>) => void;
    const r = rig(undefined, {
      submit: () => new Promise((resolve) => (finish = resolve)),
    });
    r.session.options.listenWhileSpeaking = true;
    await r.session.begin();
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    r.events().speechStart();
    r.events().final("first message");
    await tick();
    r.events().speechStart();
    finish({ action: "delegate" });
    await tick();
    await tick();
    expect(r.log).not.toContain("speaker:resume");
    expect(r.session.state.phase).toBe("hearing");
    r.events().final("");
    await tick();
    await tick();
    expect(r.log.slice(-2)).toEqual(["speaker:skip", "speaker:resume"]);
    expect(r.session.state.phase).toBe("listening");
  });
  it("stops a hold-to-talk released while the microphone was opening", async () => {
    let open!: () => void;
    const r = rig(undefined, {
      start: () => new Promise<void>((resolve) => (open = resolve)),
    });
    const pressing = r.session.press();
    await tick();
    await r.session.release();
    expect(r.log).not.toContain("stop");
    open();
    await pressing;
    expect(r.log).toContain("stop");
  });
  it("resumes what was read when the hub hands a transcript back", async () => {
    const r = rig({ action: "confirm", reason: "reads as an answer" });
    r.session.options.listenWhileSpeaking = true;
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    await r.session.begin();
    r.events().speechStart();
    await r.say("allow it");
    expect(r.log.slice(-1)).toEqual(["speaker:resume"]);
    expect(r.log).not.toContain("speaker:skip");
    expect(r.session.state.heard?.outcome).toBe("confirm");
  });
  it("pauses a speaker it can't see, and checks for its echo", async () => {
    const r = rig();
    await r.session.begin();
    r.session.speakerState({
      playing: false,
      paused: false,
      queued: 0,
      unknown: true,
    });
    r.events().speechStart();
    expect(r.log).toContain("speaker:pause");
    await r.say("api needs your permission");
    expect(r.sent).toEqual(["api needs your permission"]);
  });
  it("drops an announcement heard back", async () => {
    const r = rig(undefined, {});
    const { announcements } = await import("../shared/voice");
    expect(
      isLikelyEcho(
        "api needs your permission",
        announcements([{ name: "api" }]),
      ),
    ).toBe(true);
  });
  it("still listens when the device's speaker can't start", async () => {
    const r = rig();
    const failing = new VoiceSession({
      capture: {
        status: async () => ({ available: true, local: true }),
        start: async () => {},
        stop: async () => {},
        cancel: async () => {},
      },
      speaker: {
        control: async () => {},
        live: async () => {
          throw new Error("Unsupported mobile operation");
        },
      },
      draft: () => {},
      submit: async () => ({}),
      hint: () => [],
      spoken: () => [],
      onChange: () => {},
    });
    await failing.begin();
    expect(failing.state.phase).toBe("listening");
    expect(failing.state.error).toMatch(/not read aloud/);
    void r;
  });
});

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

describe("hands-free while its own voice reads", () => {
  it("stops listening while a reply is read, and for a moment after", async () => {
    const r = rig();
    r.session.options.echoTailMs = 30;
    await r.session.begin();
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    expect(r.log).toContain("deaf:true");
    expect(r.session.state.deaf).toBe(true);
    // Its own voice, heard back and recognized: never sent, and the reading goes on.
    r.events().speechStart();
    r.events().partial?.("the delete cards have already been approved");
    expect(r.session.state.partial).toBe("");
    await r.say("the delete cards have already been approved");
    expect(r.sent).toEqual([]);
    expect(r.log).not.toContain("speaker:pause");
    expect(r.session.state.phase).toBe("listening");
    // It ended: the end of its echo is still dropped.
    r.session.speakerState({ playing: false, paused: false, queued: 0 });
    expect(r.session.state.deaf).toBe(true);
    r.events().speechStart();
    await r.say("are waiting for review");
    expect(r.sent).toEqual([]);
    await wait(40);
    expect(r.log.slice(-1)).toEqual(["deaf:false"]);
    expect(r.session.state.deaf).toBe(false);
    r.events().speechStart();
    await r.say("Check on the api worker");
    expect(r.sent).toEqual(["Check on the api worker"]);
  });
  it("listens again soon after the user stops the reading", async () => {
    const r = rig();
    r.session.options.echoTailMs = 30;
    await r.session.begin();
    r.session.speakerState({ playing: true, paused: false, queued: 2 });
    // The Quiet button: the speaker stops and reports it.
    r.session.speakerState({ playing: false, paused: false, queued: 0 });
    await wait(40);
    r.events().speechStart();
    await r.say("what did the docs worker say");
    expect(r.sent).toEqual(["what did the docs worker say"]);
  });
  it("goes deaf at once when Listen while speaking is turned off mid-reply", async () => {
    const r = rig();
    r.session.options.listenWhileSpeaking = true;
    r.session.options.echoTailMs = 30;
    await r.session.begin();
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    // Headphones: it listens through the reply.
    expect(r.session.state.deaf).toBeFalsy();
    // Turned off while the reply plays: deaf now, without waiting for the speaker.
    r.session.setOptions({ listenWhileSpeaking: false });
    expect(r.session.state.deaf).toBe(true);
    expect(r.log).toContain("deaf:true");
    r.events().speechStart();
    await r.say("its own voice heard back");
    expect(r.sent).toEqual([]);
    // And for the echo tail once it stops.
    r.session.speakerState({ playing: false, paused: false, queued: 0 });
    expect(r.session.state.deaf).toBe(true);
    await wait(40);
    expect(r.session.state.deaf).toBe(false);
    // Turned on again mid-reply: it hears at once.
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    expect(r.session.state.deaf).toBe(true);
    r.session.setOptions({ listenWhileSpeaking: true });
    expect(r.session.state.deaf).toBe(false);
  });
  it("is deaf at once when a session begins over a reply being read", async () => {
    const r = rig();
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    expect(r.log).not.toContain("deaf:true");
    await r.session.begin();
    expect(r.log).toContain("deaf:true");
    await r.session.end();
    expect(r.log.slice(-1)).toEqual(["deaf:false"]);
    expect(r.session.state.deaf).toBe(false);
  });
  it("holds a reply that starts while the user is talking, then reads it in full", async () => {
    const r = rig();
    await r.session.begin();
    r.events().speechStart();
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    expect(r.log).toContain("speaker:pause");
    expect(r.log).not.toContain("deaf:true");
    r.session.speakerState({ playing: true, paused: true, queued: 0 });
    await r.say("and the threads are waiting for review");
    expect(r.sent).toEqual(["and the threads are waiting for review"]);
    // What it was about to read is not skipped: the user did not talk over it.
    expect(r.log.slice(-1)).toEqual(["speaker:resume"]);
    expect(r.log).not.toContain("speaker:skip");
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    expect(r.log.slice(-1)).toEqual(["deaf:true"]);
  });
  it("never goes deaf in push to talk, nor for a speaker it can't see", async () => {
    const r = rig();
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    await r.session.press();
    expect(r.log).toContain("speaker:pause");
    await r.say("Check on the api worker");
    expect(r.sent).toEqual([]);
    expect(r.drafted).toEqual(["Check on the api worker"]);
    expect(r.log).not.toContain("deaf:true");
    const unseen = rig();
    await unseen.session.begin();
    unseen.session.speakerState({
      playing: false,
      paused: false,
      queued: 0,
      unknown: true,
    });
    expect(unseen.log).not.toContain("deaf:true");
  });
  it("talks over the reading with listen_while_speaking", async () => {
    const r = rig();
    r.session.options.listenWhileSpeaking = true;
    await r.session.begin();
    r.session.speakerState({ playing: true, paused: false, queued: 0 });
    expect(r.log).not.toContain("deaf:true");
    r.events().speechStart();
    expect(r.log).toContain("speaker:pause");
    await r.say("Stop the api worker");
    expect(r.sent).toEqual(["Stop the api worker"]);
    expect(r.log.slice(-2)).toEqual(["speaker:skip", "speaker:resume"]);
  });
});

describe("spoken approvals and briefings in a hands-free session", () => {
  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
  it("stays deaf through a read-back and its echo gap, even listening while speaking", async () => {
    const r = rig();
    r.session.options.listenWhileSpeaking = true;
    r.session.options.echoTailMs = 30;
    await r.session.begin();
    // A briefing (not strict) doesn't deafen a session that listens while speaking.
    r.session.ownVoice({ playing: true, strict: false });
    expect(r.log).not.toContain("deaf:true");
    r.session.ownVoice({ playing: false, strict: false });
    // A read-back does, and for the echo gap after it.
    r.session.ownVoice({ playing: true, strict: true });
    expect(r.log.slice(-1)).toEqual(["deaf:true"]);
    expect(r.session.state.deaf).toBe(true);
    r.session.ownVoice({ playing: false, strict: false });
    expect(r.session.state.deaf).toBe(true);
    await wait(10);
    expect(r.log.slice(-1)).toEqual(["deaf:true"]);
    await wait(40);
    expect(r.log.slice(-1)).toEqual(["deaf:false"]);
    expect(r.session.state.deaf).toBe(false);
  });
  it("drops what is said while the read-back plays: nothing reaches the approval", async () => {
    const heard: string[] = [];
    const r = rig(undefined, {
      extra: {
        confirming: () => true,
        confirmHeard: async (text) => {
          heard.push(text);
          return "sent";
        },
      },
    });
    r.session.options.listenWhileSpeaking = true;
    await r.session.begin();
    r.session.ownVoice({ playing: true, strict: true });
    // The read-back heard by the microphone: begun while deaf, so dropped.
    r.events().speechStart();
    await r.say("To allow it, say confirm allow, or never mind.");
    expect(heard).toEqual([]);
    expect(r.sent).toEqual([]);
  });
  it("cuts an utterance under way when the read-back starts", async () => {
    const heard: string[] = [];
    const r = rig(undefined, {
      extra: {
        confirming: () => true,
        confirmHeard: async (text) => {
          heard.push(text);
          return "sent";
        },
      },
    });
    r.session.options.listenWhileSpeaking = true;
    r.session.options.echoTailMs = 0;
    await r.session.begin();
    r.events().speechStart();
    r.session.ownVoice({ playing: true, strict: true });
    r.session.ownVoice({ playing: false, strict: false });
    await wait(5);
    // A capture that went deaf gives no transcript for it; the next one is heard.
    r.events().speechStart();
    await r.say("confirm allow");
    expect(heard).toEqual(["confirm allow"]);
    expect(r.session.state.phase).toBe("listening");
  });
  it("tells a hand-back whether it was heard over a speaker (one it can't see counts)", async () => {
    const how: boolean[] = [];
    const r = rig(
      { action: "confirm", reason: "x" },
      {
        extra: {
          handBack: (_result, _text, h) => {
            how.push(h.overSpeaker);
            return false;
          },
        },
      },
    );
    await r.session.begin();
    r.events().speechStart();
    await r.say("allow");
    // Another speaker of this computer runs: it may be what was heard.
    r.session.speakerState({
      playing: false,
      paused: false,
      queued: 0,
      unknown: true,
    });
    r.events().speechStart();
    await r.say("allow");
    expect(how).toEqual([false, true]);
  });
  it("while an approval waits, sends only to it, and keeps Quiet and stop listening local", async () => {
    const heard: { text: string; startedAt?: number }[] = [];
    let confirming = true;
    const r = rig(undefined, {
      extra: {
        confirming: () => confirming,
        confirmHeard: async (text, utterance) => {
          heard.push({ text, startedAt: utterance.startedAt });
          return text === "never mind" ? "cancelled" : "sent";
        },
      },
    });
    await r.session.begin();
    r.events().speechStart(1);
    await r.say("confirm allow", 1);
    r.events().speechStart(2);
    await r.say("deploy the docs", 2);
    r.events().speechStart(3);
    await r.say("never mind", 3);
    expect(heard.map((h) => h.text)).toEqual([
      "confirm allow",
      "deploy the docs",
      "never mind",
    ]);
    // Each began when its speechStart said, the capture naming the same utterance.
    expect(heard.every((h) => typeof h.startedAt === "number")).toBe(true);
    expect(r.session.state.heard).toEqual({
      text: "never mind",
      outcome: "control",
    });
    // Nothing went to the orchestrator.
    expect(r.sent).toEqual([]);
    // Quiet is this device's own, never the approval's.
    r.events().speechStart();
    await r.say("stop");
    expect(heard).toHaveLength(3);
    expect(r.session.state.heard?.outcome).toBe("control");
    confirming = false;
    r.events().speechStart();
    await r.say("deploy the docs");
    expect(r.sent).toEqual(["deploy the docs"]);
    // And "stop listening" ends hands-free, as ever.
    confirming = true;
    await r.say("stop listening");
    expect(heard).toHaveLength(3);
    expect(r.session.state.phase).toBe("off");
  });
  it("answers “catch me up”, “brief me” and “what needs me” said alone with a briefing, never a message", async () => {
    const asked: string[] = [];
    const r = rig(undefined, {
      extra: { briefing: (kind) => void asked.push(kind) },
    });
    await r.session.begin();
    for (const text of ["Catch me up.", "brief me", "What needs me?"]) {
      r.events().speechStart();
      await r.say(text);
    }
    expect(asked).toEqual(["catchUp", "catchUp", "needsMe"]);
    expect(r.sent).toEqual([]);
    r.events().speechStart();
    await r.say("catch me up on the api tests");
    expect(r.sent).toEqual(["catch me up on the api tests"]);
  });
  it("hands Skip, Repeat and Quiet to this device's own reading first", async () => {
    const controls: string[] = [];
    let reading = true;
    const r = rig(undefined, {
      extra: {
        own: {
          control: (control) => {
            if (!reading) return false;
            controls.push(control);
            if (control === "quiet") reading = false;
            return true;
          },
        },
      },
    });
    await r.session.begin();
    for (const text of ["skip", "repeat", "stop"]) {
      r.events().speechStart();
      await r.say(text);
    }
    expect(controls).toEqual(["skip", "repeat", "quiet"]);
    expect(r.sent).toEqual([]);
  });
  it("offers no review for a hand-back that became a spoken approval", async () => {
    const backs: string[] = [];
    const r = rig(
      { action: "confirm", reason: "reads as an answer", heard: "allow it" },
      {
        extra: {
          handBack: (_result, text) => {
            backs.push(text);
            return true;
          },
        },
      },
    );
    await r.session.begin();
    r.events().speechStart();
    await r.say("allow it");
    expect(backs).toEqual(["allow it"]);
    expect(r.session.state.confirm).toBeUndefined();
    expect(r.session.state.phase).toBe("listening");
  });
});

describe("only an utterance begun inside the window can confirm (fail closed)", () => {
  const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
  function confirmRig() {
    const heard: { text: string; startedAt?: number; over: boolean }[] = [];
    const r = rig(undefined, {
      extra: {
        confirming: () => true,
        confirmHeard: async (text, utterance) => {
          heard.push({
            text,
            startedAt: utterance.startedAt,
            over: utterance.overOwnVoice,
          });
          return "sent";
        },
        spoken: () => [],
        ownSpoken: () => [
          "web wants to run git push. To allow it, say confirm allow, or never mind.",
        ],
      },
    });
    r.session.options.echoTailMs = 0;
    return { ...r, heard };
  }
  it("a final of an utterance begun before the read-back, recognized after it, never reaches the approval", async () => {
    const r = confirmRig();
    await r.session.begin();
    // Said before the read-back; its recognition is still under way when it starts.
    r.events().speechStart(1);
    r.session.ownVoice({ playing: true, strict: true });
    r.session.ownVoice({ playing: false, strict: false });
    await wait(5);
    // The capture didn't drop it (a slow recognizer, a platform final): it comes now.
    await r.say("confirm allow", 1);
    expect(r.heard).toEqual([]);
    expect(r.sent).toEqual([]);
    // The next utterance is heard, with when it began.
    r.events().speechStart(2);
    await r.say("confirm allow", 2);
    expect(r.heard.map((h) => h.text)).toEqual(["confirm allow"]);
    expect(typeof r.heard[0].startedAt).toBe("number");
  });
  it("a final heard while deaf never reaches the approval", async () => {
    const r = confirmRig();
    await r.session.begin();
    r.session.ownVoice({ playing: true, strict: true });
    // No speechStart at all (iOS's final on silence, a replacement pass).
    await r.say("confirm allow");
    await r.say("confirm allow", 9);
    expect(r.heard).toEqual([]);
    r.session.ownVoice({ playing: false, strict: false });
  });
  it("a final the capture doesn't tie to its start can't say when it began", async () => {
    const r = confirmRig();
    await r.session.begin();
    // An older phone: no utterance ids.
    r.events().speechStart();
    await r.say("confirm allow");
    // A stray unnamed final from a capture that names them takes no other one's start.
    r.events().speechStart(4);
    await r.say("confirm allow");
    await r.say("never mind", 4);
    expect(r.heard).toEqual([
      { text: "confirm allow", startedAt: undefined, over: false },
      { text: "never mind", startedAt: expect.any(Number), over: false },
    ]);
  });
  it("words a phone's recognizer gives with no start (no id) can't say when they began", async () => {
    const r = confirmRig();
    await r.session.begin();
    r.events().speechStart(1);
    await r.say("allow it", 1);
    // Results with no speechStart (a recognizer that skipped it): an unnamed final.
    await r.say("confirm allow");
    expect(r.heard).toEqual([
      { text: "allow it", startedAt: expect.any(Number), over: false },
      { text: "confirm allow", startedAt: undefined, over: false },
    ]);
    // With nothing waiting for a confirmation, the same words are a message.
    const m = rig();
    await m.session.begin();
    await m.say("ask the api thread");
    expect(m.sent).toEqual(["ask the api thread"]);
  });
  it("checks only what was said over this device's own voice for its echo", async () => {
    const r = confirmRig();
    await r.session.begin();
    // A speaker of this computer it can't see stands by: the read-back is no echo of it.
    r.session.speakerState({
      playing: false,
      paused: false,
      queued: 0,
      unknown: true,
    });
    r.events().speechStart(1);
    await r.say("confirm allow", 1);
    expect(r.heard).toEqual([
      { text: "confirm allow", startedAt: expect.any(Number), over: false },
    ]);
    expect(r.session.state.heard?.outcome).toBe("answer");
    // Said over its own voice (a briefing, listening while speaking): its echo is dropped,
    // and never sent.
    const b = rig(undefined, {
      extra: { ownSpoken: () => ["web finished the docs build."] },
    });
    b.session.options.listenWhileSpeaking = true;
    await b.session.begin();
    b.session.ownVoice({ playing: true, strict: false });
    b.events().speechStart(1);
    b.session.ownVoice({ playing: false, strict: false });
    await b.say("web finished the docs build", 1);
    expect(b.session.state.heard?.outcome).toBe("echo");
    // Not over it: the same words are a message.
    b.events().speechStart(2);
    await b.say("web finished the docs build", 2);
    expect(b.sent).toEqual(["web finished the docs build"]);
  });
  it("ends hands-free when listening ended for good (the app left the screen)", async () => {
    const r = confirmRig();
    await r.session.begin();
    r.events().error("Voice mode stops in the background", {
      terminal: true,
    });
    await wait(5);
    expect(r.session.state.phase).toBe("off");
    expect(r.session.state.error).toMatch(/background/);
  });
});

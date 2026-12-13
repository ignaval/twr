// The desktop's half of voice mode (docs/voice.md): recognizing a recording with the bundled
// `twr` (`twr voice serve --stdio`, which keeps the model loaded, else `twr voice transcribe`
// per recording), and running this computer's own speaker (`twr speak --control stdio`) so
// voice mode can pause it the moment the user talks. The renderer records; no audio leaves
// this computer unless `[voice] engine = "command"` sends it somewhere.
import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { corrections } from "./voiceMemory";
import { manualWords, isVoiceWord } from "../shared/voiceWords";
import { hostname } from "node:os";
import { z } from "zod";
import type { DesktopEvent } from "../shared/types";
import { speakerReading, type SpeakerReading } from "../shared/speakerReading";

/** `twr voice transcribe`'s limit: two minutes of 16 kHz 16-bit mono, and a header. */
export const MAX_RECORDING = 16000 * 2 * 120 + 4096;
/**
 * `twr voice` keeps `[voice] timeout_secs` (at most 600) itself; this only bounds a `twr` that
 * stopped answering. It is asked to stop first (SIGTERM: it kills its recognizer and removes
 * its copy of the recording), and killed only if it doesn't.
 */
const TRANSCRIBE_TIMEOUT = 630_000;
const STOP_GRACE = 5_000;
/**
 * How long the speaker has to end after `quit` before it is asked to (SIGTERM), and then
 * before it is killed (SIGKILL). An older `twr speak` standing by for another speaker of this
 * computer did not read its controls until it took over.
 */
export const SPEAKER_QUIT_GRACE = 1_500;
export const SPEAKER_TERM_GRACE = 3_000;
/**
 * How long `twr speech silence --engine` may take once a speaker ended without quitting
 * cleanly, or without saying whether it silenced its engine (it bounds itself to 3 seconds;
 * this bounds a `twr` that stopped answering).
 */
export const SPEAKER_SILENCE_TIMEOUT = 5_000;
/**
 * This client sets `silenced` on every end of a speaker a hub attached (see
 * {@link SpeakerEvent.silenced}): a host may wait for it before opening a microphone. An
 * older client has no such export.
 */
export const SPEAKER_REPORTS_SILENCE = true;
/** How long `twr voice serve` may take to say it is ready before the CLI is used instead. */
const SERVE_READY_TIMEOUT = 10_000;
/** `twr voice setup` downloads 148 MB: generous for a slow connection. */
const SETUP_TIMEOUT = 30 * 60_000;

export const recordingSchema = z
  .instanceof(Uint8Array)
  .refine((b) => b.byteLength > 44 && b.byteLength <= MAX_RECORDING, {
    message: "The recording is empty or longer than two minutes",
  });
export const hintSchema = z.array(z.string().refine(isVoiceWord)).max(64);
/**
 * `DesktopVoice.transcribe`'s options. `localOnly`: recognized only by a recognizer that keeps
 * the audio on this computer, as `[voice]` names it when `twr` takes the recording (not as
 * the last `status()` said: it may have changed since); with another (a `command` engine) it
 * fails ("... not local ...") and nothing is run. A host passes it for what the user has not
 * finished saying: `createWebCapture`'s `{ speculative: true }`.
 */
export const transcribeOptionsSchema = z
  .object({
    localOnly: z.boolean().optional(),
    manual: z.enum(["local", "adaptive", "preview"]).optional(),
  })
  .optional();
export type TranscribeHostOptions = z.infer<typeof transcribeOptionsSchema>;

export const speakerOpSchema = z.enum([
  "start",
  "stop",
  "pause",
  "resume",
  "skip",
  "silence",
]);

/** This computer's speaker name in `/read status` (1-64 printable characters). */
export function speakerName(host = hostname()) {
  const short =
    host
      .split(".")[0]
      .replace(/[^A-Za-z0-9_-]/g, "")
      .slice(0, 48) || "this computer";
  return `${short} desktop`;
}

interface Run {
  stdout: string;
  stderr: string;
  code: number | null;
}

/**
 * Runs `program` with `args` (no shell), `input` on its stdin, until it ends or `timeout`
 * (then it fails with `late`). Its output is read as UTF-8, decoded across reads.
 */
export function runWithInput(
  program: string,
  args: string[],
  input: Uint8Array | undefined,
  env: NodeJS.ProcessEnv,
  timeout: number,
  late = "Speech recognition took too long",
): Promise<Run> {
  return new Promise((resolve, reject) => {
    const child = spawn(program, args, { env, stdio: "pipe" });
    // Decoded as a stream: a character split between two reads stays whole.
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    let stdout = "";
    let stderr = "";
    const timer = setTimeout(() => {
      child.kill("SIGTERM");
      setTimeout(() => child.kill("SIGKILL"), STOP_GRACE).unref();
      reject(new Error(late));
    }, timeout);
    child.stdout.on("data", (d) => {
      if (stdout.length < 256 * 1024) stdout += d;
    });
    child.stderr.on("data", (d) => {
      if (stderr.length < 16 * 1024) stderr += d;
    });
    child.on("error", (error) => {
      clearTimeout(timer);
      reject(error);
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      resolve({ stdout, stderr, code });
    });
    child.stdin.on("error", () => {});
    child.stdin.end(input ? Buffer.from(input) : undefined);
  });
}

/** A line clap prints after a usage error's own (`error: ...`). */
const USAGE_TRAILER = /^(tip:|Usage:|For more information)/;

/**
 * Why a `twr` that failed says it did, from its stderr (and its exit `code`): the line of a
 * usage error (`error: unexpected argument '--request-only' found`, from a `twr` older than a
 * flag; its last line is only "For more information, try '--help'."), without its `error:`;
 * else the last line. A usage error is the last `error:` line when clap ended the run (exit
 * code 2), or when only clap's own lines (`tip:`, `Usage:`, "For more information") follow
 * it: an `error:` line said earlier in a run that ended for another reason is not the
 * reason. Each line without `prefix` (`twr:`, `twr speak:`, a timestamp before it).
 */
export function stderrError(
  stderr: string,
  prefix = /^twr:\s*/,
  code?: number | null,
): string | undefined {
  const lines = stderr
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
  let at = lines.length - 1;
  while (at >= 0 && !/^error:/.test(lines[at])) at--;
  if (
    at >= 0 &&
    (code === 2 || lines.slice(at + 1).every((l) => USAGE_TRAILER.test(l)))
  ) {
    const usage = lines[at].replace(/^error:\s*/, "");
    if (usage) return usage;
  }
  return lines.pop()?.replace(prefix, "").trim() || undefined;
}

const cliError = (run: Run) =>
  stderrError(run.stderr, undefined, run.code) || `twr exited with ${run.code}`;

/** What the speaker plays for one workspace (its `state` lines). */
interface WorkspaceState {
  playing: boolean;
  paused: boolean;
  queued: number;
  following: boolean;
  reading?: SpeakerReading;
  error?: string;
}

/** Nothing of that workspace is under way: it adds nothing to what is shown. */
const idle = (w: WorkspaceState) =>
  !w.playing && !w.queued && !w.following && !w.reading;

export interface SpeakerEvent {
  running: boolean;
  /** The device id it speaks as, shared by every speaker of this computer. */
  device?: string;
  /** Whether it speaks now (false: another speaker of this computer does, it stands by). */
  active: boolean;
  name: string;
  playing: boolean;
  paused: boolean;
  queued: number;
  /**
   * A followed answer is being read (`following` of `twr speak`'s state lines): from the
   * follow's start until it is over and said, also between two of its messages while
   * `playing` is false. Wait for it to go false, not `playing`, to know the answer was read.
   * (An older `twr` never says: false.)
   */
  following?: boolean;
  /**
   * A hub has registered this speaker (`{"type":"attached"}` from `twr speak`), again after
   * a reconnect: that workspace's speech reaches it now. True while any workspace's hub has
   * it (`attachedWorkspaces`); false until then, while it stands by, once every workspace it
   * was attached to disconnected, and once it ends.
   */
  attached?: boolean;
  /**
   * The workspaces whose hubs have registered this speaker, by the id their `speech.status`
   * gives as `workspace` (`default` for the root's): one is added with each `attached` line
   * that names it, and removed when that workspace disconnects; all are cleared while it
   * stands by and once it ends. A program speaking through one hub waits for that hub's
   * workspace here. (An older `twr` names none: only `attached` then.)
   */
  attachedWorkspaces?: string[];
  /**
   * The id each workspace's hub gave this speaker's registration (`attachment` of its
   * `attached` line), by workspace: set with each `attached` line (a new one after each
   * reconnect), removed when that workspace disconnects, cleared while it stands by and once
   * it ends. A request or control naming it (`attachment`, for a hub whose `speech.status`
   * `features` list `attachment`) reaches this speaker only, never another of this computer
   * that took its place, and fails ("speaker is gone") once it is gone. (An older `twr` or
   * hub names none: that workspace has no entry.)
   */
  attachments?: Record<string, string>;
  /**
   * Every registration it has says it is request-only (`"request_only": true` on the
   * `attached` line of each workspace in `attachedWorkspaces`; `twr speak --request-only`,
   * {@link DesktopVoiceOptions.requestOnly}): it says only what a request naming it sends.
   * Set with each `attached` line; false while it has none (before its first, while it
   * stands by, once every workspace disconnected, once it ends), and from an older `twr`.
   */
  requestOnly?: boolean;
  /**
   * The message being said, or paused in (`reading` of `twr speak`'s state lines): its
   * workspace, thread and seq (a followed answer's by the seq its latest part came with).
   * Absent when none is (idle, between two messages, an announcement), and from an older
   * `twr`. With the utterance being said of how many, and its words, from a `twr` that
   * reports them (the conversation highlights it).
   */
  reading?: { workspace: string } & SpeakerReading;
  /**
   * Set as it ends (`running: false`), once a hub had attached it at least once: whether its
   * engine is known to be silent, decided before `running: false` is published (wait for it
   * before listening). After a clean quit (told to, in time, exit 0), its last line
   * (`{"type":"stopped","silenced":…}`) says it: false when its own stop (`spd-say -C`)
   * failed or did not finish. Without that line, and when it did not quit cleanly (asked to
   * stop with SIGTERM, killed with SIGKILL, or ended by itself), `twr speech silence --engine
   * <engine> --speaker <instance>` (the engine and instance its first line named; without an
   * instance, from an older `twr`, `--engine` alone) first waits until the guard of every
   * utterance of that speaker confirmed its program gone, then stops what that engine may still play
   * outside it (speech-dispatcher's queue): true once that said the machine is silent, false when it
   * failed, did not finish within {@link SPEAKER_SILENCE_TIMEOUT}, or the engine is unknown
   * (nothing is run then). Absent while it runs, when it could not be started, and when no
   * hub attached it (it played nothing: nothing is run, which would cut other programs'
   * speech).
   */
  silenced?: boolean;
  /**
   * The engine the running speaker plays with (`engine` of its first line: say, avspeech,
   * spd, command, neural), kept on its `running: false`; absent before that line and from an
   * older `twr`.
   */
  engine?: string;
  /**
   * The running speaker's instance (`instance` of its first line, 32 lowercase hex digits),
   * kept on its `running: false`: a host that runs its own silence passes it as `twr speech
   * silence --speaker`. Absent before that line and from an older `twr`.
   */
  instance?: string;
  error?: string;
}

/** An answer of `twr voice serve` (crates/twr-voice/src/serve.rs, docs/voice.md). */
interface ServeAnswer {
  id?: unknown;
  type?: unknown;
  features?: unknown;
  via?: unknown;
  text?: unknown;
  error?: unknown;
  warm?: unknown;
  reason?: unknown;
}

/** `twr voice serve --stdio`, running. */
interface Serve {
  child: ChildProcessWithoutNullStreams;
  /** Its first line came (`{"type":"ready"}`): it takes requests. False: it ended first. */
  ready: Promise<boolean>;
  /** What its ready line said it takes beyond protocol 1 (`local_only`). */
  features: string[];
  pending: Map<number, (answer: ServeAnswer | undefined) => void>;
  stderr: string;
  /**
   * Gives up on it (it did not answer in time): no request goes to it any more, what it was
   * asked is recognized by the CLI, and the next recording uses a new one (or the CLI, after
   * a second). Its stdin is closed and it is asked to stop (SIGTERM), then killed.
   */
  retire: () => void;
}

/** How long `DesktopVoice` waits on `twr voice serve`, and on its speaker, before it gives up. */
export interface DesktopVoiceOptions {
  /** For a recording ({@link TRANSCRIBE_TIMEOUT} by default). */
  transcribeTimeout?: number;
  /** For it to say it is ready ({@link SERVE_READY_TIMEOUT} by default). */
  readyTimeout?: number;
  /** For the speaker to end after `quit` ({@link SPEAKER_QUIT_GRACE} by default). */
  speakerQuitGrace?: number;
  /** For it to end after SIGTERM ({@link SPEAKER_TERM_GRACE} by default). */
  speakerTermGrace?: number;
  /** For `twr speech silence` ({@link SPEAKER_SILENCE_TIMEOUT} by default). */
  speakerSilenceTimeout?: number;
  /**
   * Start the speaker request-only (`twr speak --request-only`, without `--announce`): it
   * says only what a request or follow naming it sends, never the live feed, a catch-up or
   * an announcement, whatever live reading was saved, from its first attach on. For a
   * program that asks for each reply itself. Off by default (TWR's own app: live reading
   * and announcements as the user set them).
   */
  requestOnly?: boolean;
  cloudSpeaker?: import("./cloudSpeaker").CloudSpeaker;
}

export class DesktopVoice {
  private speaker?: ChildProcessWithoutNullStreams;
  private serve?: Serve;
  /** `twr voice serve` crashed once and was restarted; off: it can't be used, the CLI is. */
  private serveCrashes = 0;
  private serveOff = false;
  private disposed = false;
  private requestId = 0;
  /** The download under way: a second click waits for it rather than starting another. */
  private setupRun?: Promise<unknown>;
  /**
   * What it plays per workspace: the state shown is all of them together. A workspace's entry
   * goes once it disconnected and is idle: a speaker that says `detached` (`features` of its
   * first line) reports what it still says of that workspace until its idle line; with an
   * older one, at its disconnect (it says nothing more of it).
   */
  private workspaces = new Map<string, WorkspaceState>();
  /** The workspaces that disconnected (`detached` lines) and were not attached since. */
  private gone = new Set<string>();
  /** The workspaces whose hubs have the speaker attached (`attachedWorkspaces`). */
  private attachedTo = new Set<string>();
  /** Their hubs' ids of its registration (`attachments`). */
  private attachmentOf = new Map<string, string>();
  /** The workspaces whose registration said `request_only` (`requestOnly`). */
  private requestOnlyOf = new Set<string>();
  /** Speakers told to quit ({@link stopSpeaker}). */
  private quitAsked = new WeakSet<ChildProcessWithoutNullStreams>();
  /** Speakers asked to stop (SIGTERM) or killed after they did not quit in time. */
  private forced = new WeakSet<ChildProcessWithoutNullStreams>();
  /**
   * The silence under way after a speaker that did not quit cleanly ended, until its end was
   * published: a new speaker starts only once it is over (it could cut what the new one says).
   */
  private silencing?: Promise<void>;
  private state: SpeakerEvent = {
    running: false,
    active: false,
    attached: false,
    attachedWorkspaces: [],
    attachments: {},
    requestOnly: false,
    name: speakerName(),
    playing: false,
    paused: false,
    queued: 0,
  };
  constructor(
    private twr: () => string,
    private env: () => NodeJS.ProcessEnv,
    private emit: (event: DesktopEvent) => void,
    private options: DesktopVoiceOptions = {},
  ) {}

  async status() {
    const run = await runWithInput(
      this.twr(),
      ["voice", "status", "--json"],
      undefined,
      this.env(),
      15_000,
    );
    if (run.code !== 0)
      return { available: false, local: false, problem: cliError(run) };
    const value = JSON.parse(run.stdout);
    return {
      available: Boolean(value.available),
      local: Boolean(value.local),
      engine: typeof value.engine === "string" ? value.engine : undefined,
      problem: typeof value.problem === "string" ? value.problem : undefined,
      setup: value.setup === true,
      // `[voice]`'s listening settings; an older `twr` says none, and the defaults hold.
      pauseMs: typeof value.pause_ms === "number" ? value.pause_ms : undefined,
      listenWhileSpeaking: value.listen_while_speaking === true,
    };
  }

  private pairSetup?: Promise<void>;
  async installPair() {
    this.pairSetup ??= (async () => {
      for (const name of ["small", "large-v3-turbo-q5_0"]) {
        const run = await runWithInput(
          this.twr(),
          ["voice", "setup", "--model", name],
          undefined,
          this.env(),
          SETUP_TIMEOUT,
        );
        if (run.code !== 0) throw new Error(cliError(run));
      }
    })().finally(() => {
      this.pairSetup = undefined;
    });
    return this.pairSetup;
  }

  /** Downloads the default model (`twr voice setup`), then says what is there now. */
  async setup() {
    this.setupRun ??= runWithInput(
      this.twr(),
      ["voice", "setup"],
      undefined,
      this.env(),
      SETUP_TIMEOUT,
    )
      .then((run) => {
        if (run.code !== 0) throw new Error(cliError(run));
      })
      .finally(() => {
        this.setupRun = undefined;
      });
    await this.setupRun;
    return this.status();
  }

  /**
   * Starts the recognizer kept warm (`twr voice serve`, which loads the model now), so the
   * first recording is not slowed by loading it. Hosts call it when capture starts; it never
   * fails (without it, each recording runs `twr voice transcribe`).
   */
  warm(): void {
    const serve = this.startServe();
    if (!serve) return;
    void serve.ready.then((ready) => {
      if (ready) void this.request(serve, { op: "warm" }, 90_000);
    });
  }

  /**
   * The text of `recording` (a 16 kHz mono 16-bit WAV), expecting the words of `hint`: through
   * `twr voice serve` when it runs, else `twr voice transcribe`, with the same result and
   * errors either way. `options.localOnly`: see {@link transcribeOptionsSchema} (`local_only`
   * of `twr voice serve`, `--local-only` of `twr voice transcribe`; a `twr voice serve` that
   * does not say it takes it is not asked, the CLI is).
   */
  async transcribe(recording: unknown, hint: unknown, options?: unknown) {
    const wav = recordingSchema.parse(recording);
    let words = hintSchema.parse(hint);
    const opts = transcribeOptionsSchema.parse(options);
    const localOnly = !!opts?.manual || opts?.localOnly === true;
    const adaptive = opts?.manual === "adaptive" || opts?.manual === "preview";
    if (opts?.manual) {
      // Manual capture only. A corrupt preference must not disable dictation.
      try {
        const learned = corrections();
        if (learned.length) words = manualWords([...learned, ...words], 34);
      } catch {
        /* the editor reports read errors */
      }
    }
    const serve = this.startServe();
    if (
      serve &&
      (await this.waitReady(serve)) &&
      (!localOnly || serve.features.includes("local_only"))
    ) {
      if (adaptive && !serve.features.includes("adaptive"))
        throw new Error("Update TWR to enable adaptive recognition.");
      const answer = await this.request(
        serve,
        {
          op: "transcribe",
          wav: Buffer.from(wav).toString("base64"),
          hint: words,
          ...(adaptive
            ? { adaptive: true, preview: opts?.manual === "preview" }
            : {}),
          ...(localOnly ? { local_only: true } : {}),
        },
        this.options.transcribeTimeout ?? TRANSCRIBE_TIMEOUT,
      );
      // Undefined: it ended (crashed) or hung meanwhile; recognized once more, by the CLI.
      // An error is final: `twr voice serve` gives a whisper-server that fails or hangs only
      // a few seconds of its own and recognizes with the CLI in the time left, so its error
      // is the CLI's (or the recording's).
      if (answer) {
        if (typeof answer.error === "string") throw new Error(answer.error);
        if (answer.via === "withheld")
          throw new Error(
            "The local recognizers disagreed about the command. Nothing sent. Please repeat.",
          );
        return { text: typeof answer.text === "string" ? answer.text : "" };
      }
    }
    if (adaptive)
      throw new Error(
        "Adaptive recognition is unavailable. Check the local TWR engine.",
      );
    return this.transcribeOnce(wav, words, localOnly);
  }

  /** `twr voice transcribe`, for one recording. */
  private async transcribeOnce(
    wav: Uint8Array,
    words: string[],
    localOnly: boolean,
  ) {
    const args = ["voice", "transcribe", "--json"];
    if (words.length) args.push("--expect", words.join(" "));
    // An older twr refuses the flag: an error, never the audio sent elsewhere.
    if (localOnly) args.push("--local-only");
    const run = await runWithInput(
      this.twr(),
      args,
      wav,
      this.env(),
      TRANSCRIBE_TIMEOUT,
    );
    if (run.code !== 0) throw new Error(cliError(run));
    const text = JSON.parse(run.stdout).text;
    return { text: typeof text === "string" ? text : "" };
  }

  /** `twr voice serve`, started unless it can't be used. */
  private startServe(): Serve | undefined {
    if (this.serve) return this.serve;
    if (this.serveOff || this.disposed) return undefined;
    let child: ChildProcessWithoutNullStreams;
    try {
      child = spawn(this.twr(), ["voice", "serve", "--stdio"], {
        env: this.env(),
        stdio: "pipe",
      });
    } catch {
      this.serveOff = true;
      return undefined;
    }
    let ready!: (value: boolean) => void;
    let wasReady = false;
    let over = false;
    const serve: Serve = {
      child,
      ready: new Promise((resolve) => (ready = resolve)),
      features: [],
      pending: new Map(),
      stderr: "",
      retire: () => {
        // Retired now, not once it exits: one that ignores SIGTERM (a `twr` whose read of
        // stdin held its exit up) is never asked again. Counted as a crash.
        ended();
        child.stdin.end();
        child.kill("SIGTERM");
        setTimeout(() => {
          if (child.exitCode === null && child.signalCode === null)
            child.kill("SIGKILL");
        }, STOP_GRACE).unref();
      },
    };
    this.serve = serve;
    // Decoded as a stream, before lines are cut: a character split between two reads (`ñ`
    // of a transcript) stays whole.
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    let out = "";
    child.stdout.on("data", (chunk: string) => {
      out += chunk;
      let end;
      while ((end = out.indexOf("\n")) >= 0) {
        const line = out.slice(0, end);
        out = out.slice(end + 1);
        let v: ServeAnswer;
        try {
          v = JSON.parse(line);
        } catch {
          continue;
        }
        if (v.type === "ready") {
          if (Array.isArray(v.features))
            serve.features = v.features.filter(
              (f): f is string => typeof f === "string",
            );
          wasReady = true;
          ready(true);
        } else if (typeof v.id === "number") {
          const answer = serve.pending.get(v.id);
          serve.pending.delete(v.id);
          answer?.(v);
        }
      }
    });
    child.stderr.on("data", (chunk: string) => {
      serve.stderr = (serve.stderr + chunk).slice(-4096);
    });
    child.stdin.on("error", () => {});
    const ended = () => {
      if (over) return;
      over = true;
      if (this.serve === serve) this.serve = undefined;
      ready(false);
      // An older `twr` without it ends before its first line: the CLI from now on. One that
      // crashes is started again once, then the CLI is.
      if (!wasReady || ++this.serveCrashes > 1) this.serveOff = true;
      for (const answer of serve.pending.values()) answer(undefined);
      serve.pending.clear();
    };
    child.on("error", ended);
    child.on("close", ended);
    return serve;
  }

  /** Whether `serve` took requests within its time; else it is stopped and the CLI used. */
  private async waitReady(serve: Serve) {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const late = new Promise<boolean>((resolve) => {
      timer = setTimeout(
        () => resolve(false),
        this.options.readyTimeout ?? SERVE_READY_TIMEOUT,
      );
    });
    const ready = await Promise.race([serve.ready, late]);
    clearTimeout(timer);
    if (!ready) {
      this.serveOff = true;
      serve.retire();
    }
    return ready;
  }

  /** One request to `serve`; undefined if it ended or didn't answer within `timeout`. */
  private request(
    serve: Serve,
    request: Record<string, unknown>,
    timeout: number,
  ): Promise<ServeAnswer | undefined> {
    const id = ++this.requestId;
    return new Promise((resolve) => {
      if (!serve.child.stdin.writable) {
        resolve(undefined);
        return;
      }
      const timer = setTimeout(() => {
        serve.pending.delete(id);
        // Hung: retired at once (counted as a crash), and this one recognized by the CLI.
        serve.retire();
        resolve(undefined);
      }, timeout);
      serve.pending.set(id, (answer) => {
        clearTimeout(timer);
        resolve(answer);
      });
      serve.child.stdin.write(JSON.stringify({ id, ...request }) + "\n");
    });
  }

  private publish(patch: Partial<SpeakerEvent>) {
    this.state = { ...this.state, ...patch };
    this.emit({ type: "voice-speaker", speaker: this.state } as DesktopEvent);
  }

  /**
   * `attached`, `attachedWorkspaces` and `attachments` once `workspace` attached (true, its
   * hub naming the registration `attachment`, if it does) or left.
   */
  private attachedPatch(
    workspace: string,
    on: boolean,
    attachment?: string,
    requestOnly = false,
  ): Partial<SpeakerEvent> {
    if (on) this.attachedTo.add(workspace);
    else this.attachedTo.delete(workspace);
    // As the registration said it, each time: never kept past it.
    if (on && requestOnly) this.requestOnlyOf.add(workspace);
    else this.requestOnlyOf.delete(workspace);
    // A registration's id is never kept past it: a new attach without one (an older hub)
    // drops the one before.
    if (on && attachment) this.attachmentOf.set(workspace, attachment);
    else this.attachmentOf.delete(workspace);
    return {
      attached: this.attachedTo.size > 0,
      attachedWorkspaces: [...this.attachedTo],
      attachments: Object.fromEntries(this.attachmentOf),
      requestOnly:
        this.attachedTo.size > 0 &&
        [...this.attachedTo].every((w) => this.requestOnlyOf.has(w)),
    };
  }

  /**
   * `workspace` disconnected: its registration is gone, and its state with it once it is
   * idle (`now`: at once, an older speaker that says nothing more of it).
   */
  private leave(workspace: string, now: boolean) {
    this.gone.add(workspace);
    const state = this.workspaces.get(workspace);
    const forgot =
      state !== undefined &&
      (now || idle(state)) &&
      this.workspaces.delete(workspace);
    this.publish({
      ...this.attachedPatch(workspace, false),
      ...(forgot ? this.aggregate() : {}),
    });
  }

  /** What every workspace plays, together. */
  private aggregate(): Partial<SpeakerEvent> {
    const all = [...this.workspaces.values()];
    const reading = [...this.workspaces].find(([, w]) => w.reading);
    return {
      playing: all.some((w) => w.playing),
      paused: all.some((w) => w.paused),
      queued: all.reduce((n, w) => n + w.queued, 0),
      following: all.some((w) => w.following),
      reading: reading && { workspace: reading[0], ...reading[1].reading! },
      error: all.find((w) => w.error)?.error,
    };
  }

  /** Detached from every workspace (standing by, ended). */
  private detachedPatch(): Partial<SpeakerEvent> {
    this.attachedTo.clear();
    this.attachmentOf.clear();
    this.requestOnlyOf.clear();
    return {
      attached: false,
      attachedWorkspaces: [],
      attachments: {},
      requestOnly: false,
    };
  }

  /**
   * Starts this computer's speaker, or controls it. `workspace` (with `start`): the id of the
   * one workspace whose hub the speaker registers with; by default it registers with every
   * workspace, and a named request from any of them can replace what it is reading.
   */
  async speakerControl(op: unknown, workspace?: string) {
    const action = speakerOpSchema.parse(op);
    if (action === "start") return this.startSpeaker(workspace);
    if (action === "stop") {
      this.stopSpeaker();
      return this.state;
    }
    if (!this.speaker)
      throw new Error("This computer's speaker is not running");
    this.write(action === "silence" ? "stop" : action);
    return this.state;
  }

  /**
   * Tells the speaker to quit, then, if it is still there after {@link SPEAKER_QUIT_GRACE},
   * asks it to stop (SIGTERM), then kills it after {@link SPEAKER_TERM_GRACE} more. A speaker
   * started since is left alone.
   */
  private stopSpeaker() {
    const child = this.speaker;
    if (!child) return;
    this.write("quit");
    this.quitAsked.add(child);
    const running = () => child.exitCode === null && child.signalCode === null;
    setTimeout(() => {
      if (!running()) return;
      this.forced.add(child);
      child.kill("SIGTERM");
      setTimeout(() => {
        if (running()) child.kill("SIGKILL");
      }, this.options.speakerTermGrace ?? SPEAKER_TERM_GRACE).unref();
    }, this.options.speakerQuitGrace ?? SPEAKER_QUIT_GRACE).unref();
  }

  /**
   * `twr speech silence --engine <engine> [--speaker <instance>]`: whether it said what
   * `engine` (the one a speaker played with) may still play outside it is stopped, within
   * {@link SPEAKER_SILENCE_TIMEOUT}; with `instance` (the speaker's), only once none of that
   * speaker's programs is left (none can hand speech on after the cancel).
   */
  private async silence(engine: string, instance?: string) {
    try {
      const run = await runWithInput(
        this.twr(),
        [
          "speech",
          "silence",
          "--engine",
          engine,
          ...(instance !== undefined ? ["--speaker", instance] : []),
        ],
        undefined,
        this.env(),
        this.options.speakerSilenceTimeout ?? SPEAKER_SILENCE_TIMEOUT,
        "twr speech silence took too long",
      );
      return run.code === 0;
    } catch {
      return false;
    }
  }

  private write(line: string) {
    if (this.speaker && this.speaker.stdin.writable)
      this.speaker.stdin.write(line + "\n");
  }

  private async startSpeaker(workspace?: string) {
    // A speaker that ended uncleanly is silenced first, and its end published.
    while (this.silencing) await this.silencing;
    if (this.speaker || this.disposed) return this.state;
    const child = spawn(
      this.twr(),
      [
        "speak",
        ...(workspace === undefined ? [] : [`--workspace=${workspace}`]),
        "--control",
        "stdio",
        // Request-only: nothing but what is asked of it. Else `--announce`: in voice mode
        // you also hear when something needs you.
        this.options.requestOnly ? "--request-only" : "--announce",
        "--name",
        this.state.name,
      ],
      { env: this.env(), stdio: "pipe" },
    );
    this.speaker = child;
    this.workspaces.clear();
    this.gone.clear();
    // A control written as the speaker exits fails with EPIPE: its close says what happened.
    child.stdin.on("error", () => {});
    const replies = this.options.cloudSpeaker?.attach((line) => {
      if (child.stdin.writable) child.stdin.write(line + "\n");
    });
    /** It says each disconnect on stdout (`detached`): its notes are not read for them. */
    let saysDetached = false;
    /** Why it could not be started (`error` before it ran), said once it closed. */
    let spawnError: string | undefined;
    /** The engine it plays with (`engine` of its first line). */
    let engine: string | undefined;
    /**
     * Its instance (`instance` of its first line): `twr speech silence --speaker` waits out
     * its programs before it cancels the engine. Absent from an older `twr`.
     */
    let instance: string | undefined;
    /** A hub attached it at least once: it may have played something. */
    let everAttached = false;
    /** Its last line's word on its engine, as it quit (`stopped`). */
    let stopped: boolean | undefined;
    this.publish({
      running: true,
      active: false,
      ...this.detachedPatch(),
      silenced: undefined,
      engine: undefined,
      instance: undefined,
      error: undefined,
    });
    // Decoded as a stream, before lines are cut: a character split between two reads stays
    // whole.
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    let out = "";
    child.stdout.on("data", (chunk: string) => {
      out += chunk;
      let end;
      while ((end = out.indexOf("\n")) >= 0) {
        const line = out.slice(0, end);
        out = out.slice(end + 1);
        try {
          const v = JSON.parse(line);
          if (v.type === "reply" || v.type === "reply-cancel") {
            replies?.message(v);
            continue;
          }
          if (v.type === "speaker") {
            saysDetached =
              Array.isArray(v.features) && v.features.includes("detached");
            if (typeof v.engine === "string" && v.engine) engine = v.engine;
            if (
              typeof v.instance === "string" &&
              /^[0-9a-f]{32}$/.test(v.instance)
            )
              instance = v.instance;
            if (
              typeof v.device === "string" ||
              engine !== undefined ||
              instance !== undefined
            )
              this.publish({
                ...(typeof v.device === "string" ? { device: v.device } : {}),
                ...(engine !== undefined ? { engine } : {}),
                ...(instance !== undefined ? { instance } : {}),
              });
          }
          // A workspace's hub registered it (once connected, and again after each
          // reconnect).
          if (v.type === "attached" && typeof v.workspace === "string")
            this.gone.delete(v.workspace);
          if (v.type === "stopped" && typeof v.silenced === "boolean")
            stopped = v.silenced;
          if (v.type === "attached") everAttached = true;
          if (v.type === "attached")
            this.publish({
              ...(typeof v.workspace === "string"
                ? this.attachedPatch(
                    v.workspace,
                    true,
                    typeof v.attachment === "string" && v.attachment
                      ? v.attachment
                      : undefined,
                    v.request_only === true,
                  )
                : { attached: true, requestOnly: false }),
              ...(typeof v.device === "string" ? { device: v.device } : {}),
            });
          // Its registration is gone; what it still says of it comes in `state` lines,
          // until the idle one.
          if (v.type === "detached" && typeof v.workspace === "string")
            this.leave(v.workspace, false);
          if (v.type === "state" && typeof v.workspace === "string") {
            const state: WorkspaceState = {
              playing: Boolean(v.playing),
              paused: Boolean(v.paused),
              queued: Number(v.queued) || 0,
              following: v.following === true,
              reading: speakerReading(v.reading),
              error: typeof v.error === "string" ? v.error : undefined,
            };
            if (this.gone.has(v.workspace) && idle(state))
              this.workspaces.delete(v.workspace);
            else this.workspaces.set(v.workspace, state);
            this.publish({ active: true, ...this.aggregate() });
          }
        } catch {
          /* A line of a newer speaker. */
        }
      }
    });
    let err = "";
    let errLine = "";
    child.stderr.on("data", (chunk: string) => {
      err = (err + chunk).slice(-4096);
      errLine = (errLine + chunk).slice(-4096);
      let end;
      while ((end = errLine.indexOf("\n")) >= 0) {
        const line = errLine.slice(0, end);
        errLine = errLine.slice(end + 1);
        if (/standing by/.test(line)) {
          // An older speaker says nothing more of a workspace it stands by for.
          const had = this.workspaces.size;
          if (!saysDetached) {
            const ws = /twr speak: (.+?): another speaker of this device/.exec(
              line,
            );
            if (ws) this.workspaces.delete(ws[1]);
            else this.workspaces.clear();
          }
          this.publish({
            active: false,
            ...this.detachedPatch(),
            ...(this.workspaces.size !== had ? this.aggregate() : {}),
          });
        }
        // `twr speak: <workspace>: disconnected (why)`, a timestamp before it off a terminal:
        // read only from an older speaker, which has no `detached` line (from a newer one it
        // could come after the stdout of a reconnect that followed it).
        const gone = /twr speak: (.+?): disconnected \(/.exec(line);
        if (saysDetached) {
          /* Its `detached` lines say it. */
        } else if (gone) this.leave(gone[1], true);
        else if (/: disconnected \(/.test(line)) {
          const had = this.workspaces.size;
          this.workspaces.clear();
          this.publish({
            ...this.detachedPatch(),
            ...(had ? this.aggregate() : {}),
          });
        }
        if (/this speaker speaks now|connected; live reading/.test(line))
          this.publish({ active: true });
      }
    });
    // Running until it closed: `close` comes once it exited and its output ended (all its
    // lines read), also after an `error` that it could not be started; an `error` while it
    // runs (a signal that could not be sent) leaves it running. Its engines never hold its
    // stdout or stderr (twr speak gives them neither), so a speaker killed closes at once.
    child.on("error", (error) => {
      if (child.pid === undefined) spawnError = error.message;
    });
    child.on("close", (code, signal) => {
      replies?.close();
      if (this.speaker === child) this.speaker = undefined;
      else if (this.speaker) return;
      const last = stderrError(err, /^.*twr speak:\s*/, code);
      const ended = (silenced?: boolean) => {
        this.workspaces.clear();
        this.gone.clear();
        this.publish({
          running: false,
          active: false,
          ...this.detachedPatch(),
          playing: false,
          paused: false,
          queued: 0,
          following: false,
          reading: undefined,
          silenced,
          error: spawnError ?? (code ? last : undefined),
        });
      };
      // Never started, or never attached (it played nothing): its end is said at once, and
      // nothing is silenced (`spd-say -C` would cut every program's speech, another
      // speaker's or a screen reader's).
      if (spawnError !== undefined || !everAttached) {
        ended();
        return;
      }
      // Quit when told, in time, and exited 0: its last line says whether it silenced its
      // engine itself. Else (escalated, ended by itself, or no such line) what the engine it
      // played with may still play outside it is stopped before its end is said: whoever
      // listens next (voice mode's microphone) waits for that. An engine it never named
      // can't be: not silenced.
      const clean =
        this.quitAsked.has(child) &&
        !this.forced.has(child) &&
        code === 0 &&
        signal === null;
      if (clean && stopped !== undefined) {
        ended(stopped);
        return;
      }
      if (engine === undefined) {
        ended(false);
        return;
      }
      const silencing = this.silence(engine, instance).then((silenced) => {
        if (this.silencing === silencing) this.silencing = undefined;
        ended(silenced);
      });
      this.silencing = silencing;
    });
    return this.state;
  }

  /** Stops the speaker and the recognizer kept warm (the app quits). */
  dispose() {
    this.disposed = true;
    this.stopSpeaker();
    // The end of its input stops it (and its whisper-server) once what it was asked is
    // answered; SIGTERM at once if it is still there.
    const serve = this.serve?.child;
    serve?.stdin.end();
    setTimeout(() => serve?.kill("SIGTERM"), 1500).unref();
  }
}

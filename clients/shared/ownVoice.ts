// What this device says in twr's own words (docs/voice.md): a spoken approval's read-back
// and a briefing's lines, through the host's LocalSpeech (shared/localSpeech.ts). One thing
// at a time: a read-back cuts a briefing short. A briefing reads line by line, so Skip goes
// to the next line, Repeat says the line again and Quiet stops it, by button or by voice.
// Hands-free doesn't listen while it speaks (VoiceSession.ownVoice): for a read-back, not
// even with Listen while speaking on, since it says the confirmation phrase itself.
//
// Each reading ends with how it ended (`OwnVoiceOutcome`): only `completed` means every
// line was said to its end. A spoken approval's window opens on that alone.
import type { LocalSpeech } from "./localSpeech";

export type OwnVoiceKind = "readback" | "briefing" | "notice";

/**
 * How a reading ended. `completed`: every line was said to its end. `stopped`: Quiet, or the
 * platform cut it short (another app's audio, the speaker stopped). `failed`: nothing can be
 * said here (no voice, the engine failed). `preempted`: something else of twr's was said
 * instead.
 */
export type OwnVoiceOutcome = "completed" | "stopped" | "failed" | "preempted";

export interface OwnVoiceState {
  /** Saying something now. */
  playing: boolean;
  kind?: OwnVoiceKind;
  /** Hands-free stays deaf through it whatever its options: a read-back, or a briefing read
   * while spoken approvals are on. */
  strict: boolean;
  /** Which reading (a briefing's id), the line being said, and how many there are. */
  id?: string;
  index?: number;
  count?: number;
  /** The line being said. */
  text?: string;
  paused?: boolean;
}

export type OwnVoiceControl = "quiet" | "pause" | "resume" | "skip" | "repeat";

interface Job {
  kind: OwnVoiceKind;
  strict: boolean;
  id?: string;
  lines: string[];
  index: number;
  paused: boolean;
  /** What a control asked of the line being said (it was cut short for it). */
  next?: "skip" | "repeat" | "stop" | "pause";
  /** A line was skipped: it was not all said. */
  skipped?: boolean;
  resolve(outcome: OwnVoiceOutcome): void;
  wake?: () => void;
}

const idle: OwnVoiceState = { playing: false, strict: false };

export class OwnVoice {
  private job?: Job;
  private s: OwnVoiceState = idle;
  private listeners = new Set<(state: OwnVoiceState) => void>();
  private restore?: () => void;
  /** Called as it starts to say something, to quiet the hub's speaker on this device; what
   * it returns runs once it has finished (not after Quiet). */
  duck?: (kind: OwnVoiceKind) => Promise<(() => void) | undefined>;
  constructor(private speech: LocalSpeech | undefined) {}
  /** Whether this device can say anything at all. */
  get available() {
    return !!this.speech;
  }
  get state() {
    return this.s;
  }
  subscribe(listener: (state: OwnVoiceState) => void) {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }
  private set(state: OwnVoiceState) {
    this.s = state;
    for (const listener of [...this.listeners]) listener(state);
  }
  private publish(job: Job) {
    if (this.job !== job) return;
    this.set({
      playing: !job.paused,
      kind: job.kind,
      strict: job.strict,
      id: job.id,
      index: job.index,
      count: job.lines.length,
      text: job.lines[job.index],
      paused: job.paused || undefined,
    });
  }
  /** Whether a briefing (or another reading of lines) is under way, Skip and Repeat its own. */
  get reading() {
    return !!this.job && this.job.kind === "briefing";
  }
  /** Says one text. Resolves with how it ended (`OwnVoiceOutcome`). */
  say(text: string, kind: OwnVoiceKind = "notice") {
    return this.read([text], { kind });
  }
  /**
   * Says `lines` in turn, replacing whatever it was saying (which ends `preempted`).
   * Resolves with how it ended: `completed` once all were said to their end; without a
   * voice here, `failed` at once. `strict`: hands-free stays deaf through it whatever its
   * options (always for a read-back).
   */
  read(
    lines: string[],
    options: { kind: OwnVoiceKind; id?: string; strict?: boolean },
  ): Promise<OwnVoiceOutcome> {
    this.stop(false);
    const said = lines.map((l) => l.trim()).filter(Boolean);
    if (!this.speech || !said.length) {
      const restore = this.restore;
      this.restore = undefined;
      restore?.();
      return Promise.resolve(this.speech ? "completed" : "failed");
    }
    return new Promise<OwnVoiceOutcome>((resolve) => {
      const job: Job = {
        kind: options.kind,
        strict: options.kind === "readback" || !!options.strict,
        id: options.id,
        lines: said,
        index: 0,
        paused: false,
        resolve,
      };
      this.job = job;
      // Playing from now: hands-free goes deaf before the first word, not after it.
      this.publish(job);
      void this.run(job);
    });
  }
  private async run(job: Job) {
    const speech = this.speech!;
    // The hub's speaker on this device waits while this speaks; it goes on once this has
    // said all it had to (not after Quiet). A reading that replaces another keeps the
    // first one's promise to resume it.
    const restore = await this.duck?.(job.kind).catch(() => undefined);
    if (restore) {
      if (this.restore || this.job !== job) restore();
      else this.restore = restore;
    }
    while (this.job === job && job.index < job.lines.length) {
      if (job.paused) {
        this.publish(job);
        await new Promise<void>((wake) => (job.wake = wake));
        job.wake = undefined;
        continue;
      }
      this.publish(job);
      job.next = undefined;
      let end: unknown;
      try {
        end = await speech.say(job.lines[job.index]);
      } catch {
        // Nothing more can be said: what was asked stays on screen.
        this.finish(job, "failed");
        return;
      }
      if (this.job !== job) return;
      const next = job.next;
      job.next = undefined;
      if (next === "repeat") continue;
      if (next === "pause") {
        job.paused = true;
        continue;
      }
      if (next === "skip") {
        job.skipped = true;
        job.index++;
        continue;
      }
      if (end !== "completed") {
        // Cut short by something else than its own controls (the platform's voice stopped,
        // another app took the audio, an older host that doesn't say): it ends here.
        this.finish(job, "stopped");
        return;
      }
      job.index++;
    }
    if (this.job === job)
      this.finish(job, job.skipped ? "stopped" : "completed");
  }
  private finish(job: Job, outcome: OwnVoiceOutcome) {
    if (this.job !== job) return;
    this.job = undefined;
    job.wake?.();
    job.resolve(outcome);
    this.set(idle);
    // Not Quiet (which goes through `stop`): what it paused goes on.
    const restore = this.restore;
    this.restore = undefined;
    restore?.();
  }
  /** A control said or pressed while it reads. False: nothing of its own was playing. */
  control(control: OwnVoiceControl): boolean {
    const job = this.job;
    if (!job) return false;
    switch (control) {
      case "quiet":
        this.stop(true);
        return true;
      case "skip":
        if (job.paused) {
          job.index++;
          job.skipped = true;
          job.paused = false;
          if (job.index >= job.lines.length) this.finish(job, "stopped");
          else job.wake?.();
          return true;
        }
        job.next = "skip";
        this.speech?.stop();
        return true;
      case "repeat":
        if (job.paused) {
          job.paused = false;
          job.wake?.();
          return true;
        }
        job.next = "repeat";
        this.speech?.stop();
        return true;
      case "pause":
        if (job.paused) return true;
        job.next = "pause";
        this.speech?.stop();
        return true;
      case "resume":
        if (!job.paused) return true;
        job.paused = false;
        job.wake?.();
        return true;
    }
  }
  /** Stops what it says. `quieted` (the user's Quiet, or leaving): it ends `stopped`, and
   * what it quieted stays quiet; else (something else is to be said) it ends `preempted`,
   * and the promise to resume what it quieted passes on. */
  stop(quieted = true) {
    const job = this.job;
    if (!job) return;
    this.job = undefined;
    job.wake?.();
    job.resolve(quieted ? "stopped" : "preempted");
    this.speech?.stop();
    if (quieted) this.restore = undefined;
    this.set(idle);
  }
}

import { afterEach, describe, expect, it, vi } from "vitest";
import {
  createNativeCapture,
  createWebCapture,
  type VoiceCaptureEvents,
  type VoiceMode,
  type VoiceStartOptions,
} from "../shared/voice";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
const audio = (ms: number, amplitude = 0.2) =>
  Float32Array.from({ length: ms * 16 }, (_, i) =>
    i % 20 < 10 ? amplitude : -amplitude,
  );
const events = () =>
  ({
    speechStart: vi.fn(),
    final: vi.fn(),
    error: vi.fn(),
    level: vi.fn(),
    ended: vi.fn(),
  }) satisfies VoiceCaptureEvents;
function rig(local = true) {
  const contexts: FakeContext[] = [];
  class FakeContext {
    sampleRate = 16000;
    destination = {};
    node = {
      onaudioprocess: null as ((event: AudioProcessingEvent) => void) | null,
      connect: vi.fn(),
      disconnect: vi.fn(),
    };
    source = { connect: vi.fn(), disconnect: vi.fn() };
    close = vi.fn(async () => {});
    createMediaStreamSource = vi.fn(() => this.source);
    createScriptProcessor = vi.fn(() => this.node);
    constructor() {
      contexts.push(this);
    }
  }
  const microphone = () => {
    const stop = vi.fn();
    return {
      stop,
      stream: { getTracks: () => [{ stop }] } as unknown as MediaStream,
    };
  };
  const first = microphone();
  const getUserMedia = vi.fn(async () => first.stream);
  vi.stubGlobal("navigator", { mediaDevices: { getUserMedia } });
  vi.stubGlobal("AudioContext", FakeContext);
  const transcribe = vi.fn(
    async (
      _wav: Uint8Array,
      _hint: string[],
      _options?: { speculative: boolean },
    ) => "run the tests",
  );
  const capture = createWebCapture(transcribe, async () => ({
    available: true,
    local,
    pauseMs: 500,
  }));
  const feed = (samples: Float32Array, index = contexts.length - 1) =>
    contexts[index].node.onaudioprocess?.({
      inputBuffer: { getChannelData: () => samples },
    } as unknown as AudioProcessingEvent);
  const utterance = () => {
    feed(audio(600));
    feed(audio(600, 0.001));
  };
  const start = async (
    mode: VoiceMode = "one-shot",
    e = events(),
    hints = ["api"],
    options?: VoiceStartOptions,
  ) => {
    await capture.status();
    await capture.start(mode, e, hints, options);
    return e;
  };
  return {
    capture,
    transcribe,
    contexts,
    first,
    microphone,
    getUserMedia,
    feed,
    utterance,
    start,
  };
}
afterEach(() => vi.unstubAllGlobals());

describe("browser one-shot capture", () => {
  it("ends at configured silence and releases all audio before inference and its single final", async () => {
    const r = rig();
    const e = await r.start();
    r.transcribe.mockImplementation(async () => {
      expect(r.first.stop).toHaveBeenCalledTimes(1);
      expect(r.contexts[0].node.disconnect).toHaveBeenCalledOnce();
      expect(r.contexts[0].source.disconnect).toHaveBeenCalledOnce();
      expect(r.contexts[0].close).toHaveBeenCalledOnce();
      return "run the tests";
    });
    r.feed(audio(600));
    r.feed(audio(400, 0.001));
    expect(r.first.stop).not.toHaveBeenCalled();
    expect(r.transcribe).not.toHaveBeenCalled();
    r.feed(audio(120, 0.001));
    expect(r.first.stop).toHaveBeenCalledOnce();
    await flush();
    expect(e.speechStart).toHaveBeenCalledOnce();
    expect(e.final).toHaveBeenCalledExactlyOnceWith(
      "run the tests",
      expect.any(Number),
    );
    expect(r.transcribe.mock.calls[0][1]).toEqual(["api"]);
    expect(
      new DataView(r.transcribe.mock.calls[0][0].buffer).getUint32(24, true),
    ).toBe(16000);
    await r.capture.stop();
    await r.capture.stop();
    expect(r.transcribe).toHaveBeenCalledOnce();
  });
  it("says the utterance ended once the microphone closed, before its final", async () => {
    const r = rig();
    const e = await r.start();
    r.transcribe.mockImplementation(async () => {
      expect(e.ended).toHaveBeenCalledOnce();
      return "run the tests";
    });
    r.feed(audio(600));
    r.feed(audio(400, 0.001));
    await flush();
    expect(e.ended).not.toHaveBeenCalled();
    r.feed(audio(120, 0.001));
    await flush();
    expect(e.ended).toHaveBeenCalledOnce();
    expect(e.final).toHaveBeenCalledExactlyOnceWith(
      "run the tests",
      expect.any(Number),
    );
  });
  it("says nothing ended when a capture stops before speech", async () => {
    const r = rig();
    const e = await r.start();
    r.feed(audio(300, 0.001));
    await r.capture.stop();
    expect(e.ended).not.toHaveBeenCalled();
  });
  it("takes only the first of multiple utterances within one callback", async () => {
    const r = rig();
    const e = await r.start();
    const all = new Float32Array(2400 * 16);
    all.set(audio(600));
    all.set(audio(600, 0.001), 600 * 16);
    all.set(audio(600), 1200 * 16);
    all.set(audio(600, 0.001), 1800 * 16);
    r.feed(all);
    r.utterance();
    await flush();
    expect(e.speechStart).toHaveBeenCalledOnce();
    expect(e.final).toHaveBeenCalledOnce();
    expect(r.transcribe).toHaveBeenCalledOnce();
  });
  it("waits for speech through initial silence and clicks", async () => {
    const r = rig();
    const e = await r.start();
    r.feed(audio(2000, 0.001));
    r.feed(audio(40));
    r.feed(audio(1000, 0.001));
    await flush();
    expect(e.final).not.toHaveBeenCalled();
    expect(r.first.stop).not.toHaveBeenCalled();
    await r.capture.cancel();
  });
  it("stops a microphone granted after cancellation without opening an audio context", async () => {
    const r = rig();
    const permission = deferred<MediaStream>();
    r.getUserMedia.mockReturnValueOnce(permission.promise);
    const e = events();
    const starting = r.capture.start("one-shot", e, []);
    await r.capture.cancel();
    permission.resolve(r.first.stream);
    await starting;
    expect(r.first.stop).toHaveBeenCalledOnce();
    expect(r.contexts).toHaveLength(0);
    expect(e.speechStart).not.toHaveBeenCalled();
    expect(e.final).not.toHaveBeenCalled();
  });
  it("cancels before permission is requested while the previous context closes", async () => {
    const r = rig();
    await r.start();
    const closing = deferred<void>();
    r.contexts[0].close.mockReturnValueOnce(closing.promise);
    const e = events();
    const starting = r.capture.start("one-shot", e, []);
    await r.capture.cancel();
    closing.resolve();
    await starting;
    expect(r.getUserMedia).toHaveBeenCalledOnce();
    expect(e.speechStart).not.toHaveBeenCalled();
  });
  it("cancels active audio and ignores queued processor callbacks", async () => {
    const r = rig();
    const e = await r.start();
    r.feed(audio(600));
    const stale = r.contexts[0].node.onaudioprocess!;
    await r.capture.cancel();
    stale({
      inputBuffer: { getChannelData: () => audio(1000, 0.001) },
    } as unknown as AudioProcessingEvent);
    await flush();
    expect(r.first.stop).toHaveBeenCalledOnce();
    expect(e.final).not.toHaveBeenCalled();
    expect(r.transcribe).not.toHaveBeenCalled();
  });
  it.each([false, true])(
    "drops cancelled inference completion (reject: %s)",
    async (reject) => {
      const r = rig();
      const result = deferred<string>();
      r.transcribe.mockReturnValueOnce(result.promise);
      const e = await r.start();
      r.utterance();
      await flush();
      expect(r.transcribe).toHaveBeenCalledOnce();
      await r.capture.cancel();
      if (reject) result.reject(new Error("cancelled inference"));
      else result.resolve("stale text");
      await flush();
      expect(e.final).not.toHaveBeenCalled();
      expect(e.error).not.toHaveBeenCalled();
    },
  );
  it("isolates a replacement from old inference, hints and processor callbacks", async () => {
    const r = rig();
    const result = deferred<string>();
    r.transcribe.mockReturnValueOnce(result.promise);
    const old = await r.start();
    const stale = r.contexts[0].node.onaudioprocess!;
    r.utterance();
    await flush();
    const second = r.microphone();
    r.getUserMedia.mockResolvedValueOnce(second.stream);
    const hints = ["web"];
    const next = await r.start("one-shot", events(), hints);
    hints[0] = "mutated";
    stale({
      inputBuffer: { getChannelData: () => audio(600) },
    } as unknown as AudioProcessingEvent);
    r.utterance();
    await flush();
    expect(next.final).toHaveBeenCalledExactlyOnceWith(
      "run the tests",
      expect.any(Number),
    );
    expect(r.transcribe.mock.calls[1][1]).toEqual(["web"]);
    result.resolve("stale text");
    await flush();
    expect(old.final).not.toHaveBeenCalled();
    expect(next.speechStart).toHaveBeenCalledOnce();
    expect(second.stop).toHaveBeenCalledOnce();
  });
  it("disposes out-of-order microphone grants without touching the replacement", async () => {
    const r = rig();
    const pending = deferred<MediaStream>();
    r.getUserMedia.mockReturnValueOnce(pending.promise);
    const old = events();
    const starting = r.capture.start("one-shot", old, []);
    const second = r.microphone();
    r.getUserMedia.mockResolvedValueOnce(second.stream);
    const next = await r.start();
    pending.resolve(r.first.stream);
    await starting;
    expect(r.first.stop).toHaveBeenCalledOnce();
    expect(second.stop).not.toHaveBeenCalled();
    expect(r.contexts).toHaveLength(1);
    r.utterance();
    await flush();
    expect(next.final).toHaveBeenCalledOnce();
    expect(old.final).not.toHaveBeenCalled();
  });
  it("cancellation during context close prevents inference from starting", async () => {
    const r = rig();
    const e = await r.start();
    const closing = deferred<void>();
    r.contexts[0].close.mockReturnValueOnce(closing.promise);
    r.utterance();
    const cancelling = r.capture.cancel();
    closing.resolve();
    await cancelling;
    await flush();
    expect(r.transcribe).not.toHaveBeenCalled();
    expect(e.final).not.toHaveBeenCalled();
  });
  it("cleans up initialization failures and rejects permission failures", async () => {
    const r = rig();
    r.getUserMedia.mockRejectedValueOnce(new Error("permission denied"));
    await expect(r.start()).rejects.toThrow("permission denied");
    vi.stubGlobal(
      "AudioContext",
      class {
        constructor() {
          throw new Error("audio failed");
        }
      },
    );
    await expect(r.start()).rejects.toThrow("audio failed");
    expect(r.first.stop).toHaveBeenCalledOnce();
  });
});

describe("existing browser modes", () => {
  it("push records until stop; duplicate stops produce one final", async () => {
    const r = rig();
    const e = await r.start("push");
    r.feed(audio(600));
    r.feed(audio(1000, 0.001));
    expect(r.transcribe).not.toHaveBeenCalled();
    expect(e.speechStart).toHaveBeenCalledOnce();
    await Promise.all([r.capture.stop(), r.capture.stop()]);
    expect(e.final).toHaveBeenCalledOnce();
    expect(r.first.stop).toHaveBeenCalledOnce();
  });
  it("hands-free holds its microphone open and recognizes utterances in order", async () => {
    const r = rig();
    const first = deferred<string>();
    r.transcribe.mockReturnValueOnce(first.promise);
    const e = await r.start("hands-free");
    r.utterance();
    r.utterance();
    await flush();
    expect(r.transcribe).toHaveBeenCalledOnce();
    expect(r.first.stop).not.toHaveBeenCalled();
    first.resolve("first");
    await flush();
    expect(e.final.mock.calls.map((c) => c[0])).toEqual([
      "first",
      "run the tests",
    ]);
    await r.capture.stop();
    expect(r.first.stop).toHaveBeenCalledOnce();
  });
  it("cancelling hands-free drops in-flight and queued recognitions", async () => {
    const r = rig();
    const first = deferred<string>();
    r.transcribe.mockReturnValueOnce(first.promise);
    const e = await r.start("hands-free");
    r.utterance();
    r.utterance();
    await flush();
    await r.capture.cancel();
    first.resolve("stale");
    await flush();
    expect(r.transcribe).toHaveBeenCalledOnce();
    expect(e.final).not.toHaveBeenCalled();
  });
  it.each(["hands-free", "one-shot"] as const)(
    "%s preserves deaf and echo guards set before start",
    async (mode) => {
      const r = rig();
      r.capture.setDeaf!(true);
      r.capture.setEchoGuard!(true);
      const e = await r.start(mode);
      r.utterance();
      expect(e.speechStart).not.toHaveBeenCalled();
      r.capture.setDeaf!(false);
      r.feed(audio(500, 0.02));
      expect(e.speechStart).not.toHaveBeenCalled();
      r.utterance();
      await flush();
      expect(e.final).toHaveBeenCalledOnce();
      await r.capture.cancel();
    },
  );
});
describe("end of speech and speculative recognition", () => {
  /** The calls' `speculative` flags, and their recordings' lengths in samples. */
  const calls = (r: ReturnType<typeof rig>) =>
    r.transcribe.mock.calls.map((c) => ({
      speculative: c[2]?.speculative,
      samples: (c[0].length - 44) / 2,
    }));
  it("a capture's endSilenceMs overrides the configured pause, within its bounds", async () => {
    const r = rig();
    const e = await r.start("one-shot", events(), [], {
      endSilenceMs: 900,
      speculate: false,
    });
    r.feed(audio(600));
    r.feed(audio(700, 0.001));
    expect(r.first.stop).not.toHaveBeenCalled();
    r.feed(audio(240, 0.001));
    expect(r.first.stop).toHaveBeenCalledOnce();
    await flush();
    expect(e.final).toHaveBeenCalledOnce();
    // Below its minimum: the minimum (500 ms), not 10.
    const s = rig();
    await s.start("one-shot", events(), [], { endSilenceMs: 10 });
    s.feed(audio(600));
    s.feed(audio(400, 0.001));
    expect(s.first.stop).not.toHaveBeenCalled();
    s.feed(audio(120, 0.001));
    expect(s.first.stop).toHaveBeenCalledOnce();
  });
  it("recognizes during the closing pause and delivers that result without recognizing again", async () => {
    const r = rig();
    const result = deferred<string>();
    r.transcribe.mockReturnValueOnce(result.promise);
    const e = await r.start("one-shot", events(), ["api"], {
      endSilenceMs: 1300,
    });
    r.feed(audio(600));
    r.feed(audio(560, 0.001));
    expect(r.transcribe).not.toHaveBeenCalled();
    r.feed(audio(60, 0.001));
    await flush();
    // 600 ms of silence: the utterance so far, while the microphone is still open.
    expect(calls(r)).toEqual([
      { speculative: true, samples: expect.any(Number) },
    ]);
    expect(r.transcribe.mock.calls[0][1]).toEqual(["api"]);
    expect(r.first.stop).not.toHaveBeenCalled();
    result.resolve("open the api thread");
    await flush();
    expect(e.final).not.toHaveBeenCalled();
    r.feed(audio(700, 0.001));
    expect(r.first.stop).toHaveBeenCalledOnce();
    await flush();
    expect(e.final).toHaveBeenCalledExactlyOnceWith(
      "open the api thread",
      expect.any(Number),
    );
    expect(r.transcribe).toHaveBeenCalledOnce();
    // The speech (its first frames are the pre-roll here) and 300 ms of the pause after it.
    expect(calls(r)[0].samples).toBe((600 + 300) * 16);
  });
  it("a final waits for the speculation under way and uses it", async () => {
    const r = rig();
    const result = deferred<string>();
    r.transcribe.mockReturnValueOnce(result.promise);
    const e = await r.start("one-shot", events(), [], { endSilenceMs: 1300 });
    r.feed(audio(600));
    r.feed(audio(1400, 0.001));
    await flush();
    expect(r.first.stop).toHaveBeenCalledOnce();
    expect(e.final).not.toHaveBeenCalled();
    result.resolve("slow but right");
    await flush();
    expect(e.final).toHaveBeenCalledExactlyOnceWith(
      "slow but right",
      expect.any(Number),
    );
    expect(r.transcribe).toHaveBeenCalledOnce();
  });
  it("drops the speculation when speech resumes, and never delivers it", async () => {
    const r = rig();
    const first = deferred<string>();
    r.transcribe
      .mockReturnValueOnce(first.promise)
      .mockResolvedValueOnce("whole sentence");
    const e = await r.start("hands-free", events(), [], { endSilenceMs: 1300 });
    r.feed(audio(600));
    r.feed(audio(700, 0.001));
    await flush();
    expect(calls(r)).toHaveLength(1);
    // The user goes on: what was recognized of the first half is stale.
    r.feed(audio(400));
    first.resolve("first half");
    await flush();
    expect(e.final).not.toHaveBeenCalled();
    r.feed(audio(1400, 0.001));
    await flush();
    expect(e.final.mock.calls.map((c) => c[0])).toEqual(["whole sentence"]);
    const [a, b] = calls(r);
    expect(a.speculative).toBe(true);
    // The second pause's speculation, of the whole utterance, is the one delivered.
    expect(b.speculative).toBe(true);
    expect(b.samples).toBeGreaterThan(a.samples + 400 * 16);
    expect(r.transcribe).toHaveBeenCalledTimes(2);
  });
  it("recognizes the whole utterance normally when it ends during speech", async () => {
    const r = rig();
    const e = await r.start("hands-free", events(), [], { endSilenceMs: 1300 });
    r.transcribe
      .mockResolvedValueOnce("first half")
      .mockResolvedValueOnce("whole sentence");
    r.feed(audio(600));
    r.feed(audio(700, 0.001));
    await flush();
    r.feed(audio(400));
    await r.capture.stop();
    expect(e.final.mock.calls.map((c) => c[0])).toEqual(["whole sentence"]);
    expect(calls(r).map((c) => c.speculative)).toEqual([true, false]);
    expect(calls(r)[1].samples).toBeGreaterThan(calls(r)[0].samples);
  });
  it("skips a speculation gone stale before its turn", async () => {
    const r = rig();
    const e = await r.start("hands-free", events(), [], { endSilenceMs: 1300 });
    r.feed(audio(600));
    r.feed(audio(700, 0.001));
    // Speech again before the queued speculation ran: it never reaches the recognizer.
    r.feed(audio(400));
    await r.capture.stop();
    expect(calls(r).map((c) => c.speculative)).toEqual([false]);
    expect(e.final).toHaveBeenCalledOnce();
  });
  it("recognizes again, normally, when a speculation is declined", async () => {
    const r = rig();
    r.transcribe
      .mockRejectedValueOnce(new Error("busy"))
      .mockResolvedValueOnce("second try");
    const e = await r.start("one-shot", events(), [], { endSilenceMs: 1300 });
    r.feed(audio(600));
    r.feed(audio(1400, 0.001));
    await flush();
    await flush();
    expect(e.error).not.toHaveBeenCalled();
    expect(e.final).toHaveBeenCalledExactlyOnceWith(
      "second try",
      expect.any(Number),
    );
    expect(calls(r).map((c) => c.speculative)).toEqual([true, false]);
    expect(calls(r)[0].samples).toBe(calls(r)[1].samples);
  });
  it("cancelling during a speculation drops it, and its result", async () => {
    const r = rig();
    const result = deferred<string>();
    r.transcribe.mockReturnValueOnce(result.promise);
    const e = await r.start("one-shot", events(), [], { endSilenceMs: 1300 });
    r.feed(audio(600));
    r.feed(audio(700, 0.001));
    await flush();
    expect(r.transcribe).toHaveBeenCalledOnce();
    await r.capture.cancel();
    expect(r.first.stop).toHaveBeenCalledOnce();
    result.resolve("stale");
    await flush();
    expect(e.final).not.toHaveBeenCalled();
    expect(e.error).not.toHaveBeenCalled();
    expect(r.transcribe).toHaveBeenCalledOnce();
  });
  it("hands-free keeps utterances in order, a speculation queued behind the one before", async () => {
    const r = rig();
    const a = deferred<string>();
    r.transcribe.mockReturnValueOnce(a.promise).mockResolvedValueOnce("second");
    const e = await r.start("hands-free", events(), [], { endSilenceMs: 1300 });
    r.feed(audio(600));
    r.feed(audio(1400, 0.001));
    await flush();
    expect(calls(r).map((c) => c.speculative)).toEqual([true]);
    // While the first is recognized, a second utterance starts, pauses, and ends.
    r.feed(audio(600));
    r.feed(audio(1400, 0.001));
    await flush();
    expect(r.transcribe).toHaveBeenCalledOnce();
    a.resolve("first");
    await flush();
    await flush();
    expect(e.final.mock.calls).toEqual([
      ["first", 1],
      ["second", 2],
    ]);
    expect(calls(r).map((c) => c.speculative)).toEqual([true, true]);
    expect(r.first.stop).not.toHaveBeenCalled();
    await r.capture.cancel();
  });
  it("a speculation queued for an utterance dropped by deafness never runs", async () => {
    const r = rig();
    const a = deferred<string>();
    r.transcribe.mockReturnValueOnce(a.promise);
    const e = await r.start("hands-free", events(), [], { endSilenceMs: 1300 });
    r.utterance();
    r.feed(audio(800, 0.001));
    r.feed(audio(600));
    r.feed(audio(700, 0.001));
    // The device's own voice starts: what is under way is dropped, and so is the utterance
    // that ended before it and is still being recognized (its final would come after the
    // read-back, looking like an answer to it).
    r.capture.setDeaf!(true);
    a.resolve("first");
    await flush();
    await flush();
    expect(e.final).not.toHaveBeenCalled();
    // Not even sent to the recognizer: it went deaf before its turn came.
    expect(r.transcribe).not.toHaveBeenCalled();
    await r.capture.cancel();
  });
  it("names each utterance in its speechStart and its final, and never gives a final across deafness", async () => {
    const r = rig();
    const a = deferred<string>();
    r.transcribe.mockReturnValueOnce(a.promise).mockResolvedValueOnce("after");
    const e = await r.start("hands-free", events(), [], { speculate: false });
    r.utterance();
    await flush();
    // Recognized while the device's own voice starts and ends again.
    r.capture.setDeaf!(true);
    r.capture.setDeaf!(false);
    a.resolve("confirm allow");
    await flush();
    expect(e.final).not.toHaveBeenCalled();
    // The next one is heard, with its own id.
    r.utterance();
    await flush();
    await flush();
    expect(e.speechStart.mock.calls).toEqual([[1], [2]]);
    expect(e.final.mock.calls).toEqual([["after", 2]]);
    expect((await r.capture.status()).utterances).toBe(true);
    await r.capture.cancel();
  });
  it("push and speculate: false never speculate", async () => {
    const r = rig();
    const e = await r.start("push", events(), [], { endSilenceMs: 1300 });
    r.feed(audio(600));
    r.feed(audio(1400, 0.001));
    expect(r.transcribe).not.toHaveBeenCalled();
    await r.capture.stop();
    expect(calls(r).map((c) => c.speculative)).toEqual([false]);
    expect(e.final).toHaveBeenCalledOnce();
    const s = rig();
    await s.start("one-shot", events(), [], {
      endSilenceMs: 1300,
      speculate: false,
    });
    s.feed(audio(600));
    s.feed(audio(1400, 0.001));
    await flush();
    expect(calls(s).map((c) => c.speculative)).toEqual([false]);
  });
  it("speculates only with a local recognizer, unless asked to", async () => {
    // `[voice] engine = "command"`: maybe hosted, and the audio of an utterance the user
    // cancels or talks on through would already have gone to it.
    const r = rig(false);
    const e = await r.start("one-shot", events(), [], { endSilenceMs: 1300 });
    r.feed(audio(600));
    r.feed(audio(620, 0.001));
    await flush();
    expect(r.transcribe).not.toHaveBeenCalled();
    r.feed(audio(700, 0.001));
    await flush();
    expect(calls(r).map((c) => c.speculative)).toEqual([false]);
    expect(e.final).toHaveBeenCalledOnce();
    // Asked for: it speculates all the same.
    const s = rig(false);
    await s.start("one-shot", events(), [], {
      endSilenceMs: 1300,
      speculate: true,
    });
    s.feed(audio(600));
    s.feed(audio(620, 0.001));
    await flush();
    expect(calls(s).map((c) => c.speculative)).toEqual([true]);
    // Before any status, nothing says it is local: none.
    const t = rig(true);
    await t.capture.start("one-shot", events(), [], { endSilenceMs: 1300 });
    t.feed(audio(600));
    t.feed(audio(620, 0.001));
    await flush();
    expect(t.transcribe).not.toHaveBeenCalled();
  });
  it("leaves speculation out when the closing pause is too short for it", async () => {
    const r = rig();
    await r.start("one-shot", events(), [], { endSilenceMs: 700 });
    r.feed(audio(600));
    r.feed(audio(800, 0.001));
    await flush();
    expect(calls(r).map((c) => c.speculative)).toEqual([false]);
  });
});
it("rejects native one-shot without subscribing or starting native recognition", async () => {
  const native = {
    status: vi.fn(async () => ({ available: true, local: true })),
    start: vi.fn(async () => {}),
    stop: vi.fn(async () => {}),
    cancel: vi.fn(async () => {}),
    onEvent: vi.fn(() => () => {}),
  };
  await expect(
    createNativeCapture(native).start("one-shot", events(), []),
  ).rejects.toThrow("not supported");
  expect(native.start).not.toHaveBeenCalled();
  expect(native.onEvent).not.toHaveBeenCalled();
});

// This device saying twr's own words aloud (docs/voice.md): a spoken approval's read-back and
// a briefing. Replies are read by the hub's speaker (read-aloud.md); these words never go
// through the hub's speech feed, so each host says them itself: the desktop with `twr voices
// try` and the read-aloud voice (desktop/voices.ts), a phone with the platform's voice
// (mobile/src/voice.ts), and a browser with the Web Speech API where neither is there.
import type { DesktopAPI } from "./types";

/** How a text said ended: said to its end, or cut short (`stop`, another text, the platform
 * stopping it). A failure to say it is a rejection. */
export type SpeechEnd = "completed" | "stopped";

/** Says one text at a time. `say` resolves once it was said (`completed`), or cut short
 * (`stopped`); anything else (an older host's `undefined`) counts as cut short: a spoken
 * approval only opens after a read-back that was said to its end. */
export interface LocalSpeech {
  say(text: string): Promise<SpeechEnd | void>;
  stop(): void;
}

interface SpeechSynthesisLike {
  speak(utterance: unknown): void;
  cancel(): void;
}

/** The browser's own voice (an Electron renderer, a web view), when it has one. */
export function webSpeech(
  synth: SpeechSynthesisLike | undefined = (
    globalThis as { speechSynthesis?: SpeechSynthesisLike }
  ).speechSynthesis,
  Utterance:
    | (new (text: string) => {
        onend: (() => void) | null;
        onerror: ((event: { error?: string }) => void) | null;
      })
    | undefined = (globalThis as { SpeechSynthesisUtterance?: any })
    .SpeechSynthesisUtterance,
): LocalSpeech | undefined {
  if (!synth || !Utterance) return undefined;
  let finish: (() => void) | undefined;
  return {
    say(text) {
      finish?.();
      return new Promise<SpeechEnd>((resolve, reject) => {
        const utterance = new Utterance(text);
        const done = () => {
          if (finish === cut) finish = undefined;
        };
        const cut = () => {
          done();
          resolve("stopped");
        };
        finish = cut;
        utterance.onend = () => {
          // `stop` or another text ended it first: it was cut short.
          if (finish !== cut) return;
          done();
          resolve("completed");
        };
        utterance.onerror = (event) => {
          done();
          // Cut short by `stop` (or another utterance): said as far as it went.
          if (event?.error === "interrupted" || event?.error === "canceled")
            resolve("stopped");
          else reject(new Error(event?.error || "The voice could not play"));
        };
        synth.speak(utterance);
      });
    },
    stop() {
      const end = finish;
      finish = undefined;
      synth.cancel();
      end?.();
    },
  };
}

/** A host's way of saying twr's own words, or undefined where it has none. */
export function localSpeech(host: DesktopAPI): LocalSpeech | undefined {
  const native = host.nativeVoice;
  if (native?.say)
    return {
      say: (text) => native.say!(text),
      stop: () => void native.stopSaying?.().catch(() => {}),
    };
  const web = webSpeech();
  if (host.voiceSay) {
    // The read-aloud voice of this computer; the browser's own where `twr voices` can't say
    // it (no voice installed for it, an older twr).
    let fallback = false;
    return {
      async say(text) {
        if (fallback && web) return web.say(text);
        try {
          return await host.voiceSay!(text);
        } catch (error) {
          if (!web) throw error;
          fallback = true;
          return web.say(text);
        }
      },
      stop() {
        void host.voiceSayStop?.().catch(() => {});
        web?.stop();
      },
    };
  }
  return web;
}

interface ChimeContext {
  currentTime: number;
  destination: unknown;
  createOscillator(): {
    type: string;
    frequency: { value: number };
    connect(node: unknown): void;
    start(at: number): void;
    stop(at: number): void;
  };
  createGain(): {
    gain: {
      setValueAtTime(value: number, at: number): void;
      exponentialRampToValueAtTime(value: number, at: number): void;
    };
    connect(node: unknown): void;
  };
  close(): Promise<void>;
}

/**
 * The Confirming chime: two short rising notes, no words, as a spoken approval's window is
 * about to open (docs/voice.md, "In the apps"), from this device's own audio (Web Audio).
 * Played in the echo gap after the read-back, while hands-free still doesn't listen.
 * Resolves once it has played, or at once where it can't; it never fails.
 */
export async function playChime(
  Context: (new () => ChimeContext) | undefined = (
    globalThis as { AudioContext?: new () => ChimeContext }
  ).AudioContext,
): Promise<void> {
  if (!Context) return;
  try {
    const context = new Context();
    const at = context.currentTime;
    for (const [i, frequency] of [660, 880].entries()) {
      const osc = context.createOscillator();
      const gain = context.createGain();
      osc.type = "sine";
      osc.frequency.value = frequency;
      const start = at + i * 0.09;
      gain.gain.setValueAtTime(0.0001, start);
      gain.gain.exponentialRampToValueAtTime(0.12, start + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, start + 0.11);
      osc.connect(gain);
      gain.connect(context.destination);
      osc.start(start);
      osc.stop(start + 0.12);
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
    await context.close().catch(() => {});
  } catch {
    // No audio here: the countdown on screen says the window opened.
  }
}

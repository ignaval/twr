// This device saying twr's own words aloud (docs/voice.md): a spoken approval's read-back and
// a briefing. Replies are read by the hub's speaker (read-aloud.md); these words never go
// through the hub's speech feed, so each host says them itself: the desktop with `twr voices
// try` and the read-aloud voice (desktop/voices.ts), a phone with the platform's voice
// (mobile/src/voice.ts), and a browser with the Web Speech API where neither is there.
import type { DesktopAPI } from "./types";

/** Says one text at a time. `say` resolves once it was said, or cut short by `stop`. */
export interface LocalSpeech {
  say(text: string): Promise<void>;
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
      return new Promise<void>((resolve, reject) => {
        const utterance = new Utterance(text);
        const done = () => {
          if (finish === end) finish = undefined;
        };
        const end = () => {
          done();
          resolve();
        };
        finish = end;
        utterance.onend = end;
        utterance.onerror = (event) => {
          done();
          // Cut short by `stop` (or another utterance): said as far as it went.
          if (event?.error === "interrupted" || event?.error === "canceled")
            resolve();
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
          await host.voiceSay!(text);
        } catch (error) {
          if (!web) throw error;
          fallback = true;
          await web.say(text);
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

// This device's speaker as it reports itself (desktop: `voice-speaker` events of
// desktop/voice.ts; phone: the native plugin's `speaker` events). App keeps it for every page,
// so the voice dock starts from what the speaker does now, and the header can offer Quiet
// while it speaks on a page without the dock.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { UtteranceStore } from "./readingHighlight";
import { speakerReading } from "./speakerReading";
import type { DesktopAPI, DesktopEvent, Json } from "./types";
import type { SpeakerReading } from "./speakerReading";
import type { SpeakerState } from "./voice";

export type LocalSpeakerInfo = SpeakerState & {
  running?: boolean;
  /** Whether this speaker is the one speaking for the computer (else it stands by). */
  active?: boolean;
  name?: string;
  device?: string;
  reading?: { workspace: string } & SpeakerReading;
};

export interface LocalSpeaker {
  /** What it does; the same object while only the utterance it says changes (that is
   * `utterance`'s), so App doesn't redraw for each sentence. */
  info?: LocalSpeakerInfo;
  /**
   * What it says now (docs/read-aloud.md#highlighting): the message by its ids, the
   * utterance's count and words, while it plays or is paused in one. A phone's gateway
   * reports them on its `voice-device-speaker` events; an older one only sends each
   * utterance's words to be said (`voice-speak`), which then name no message.
   */
  utterance: UtteranceStore;
  /** How many reports came so far: a snapshot asked for now is newer than all of them. */
  mark(): number;
  /** A snapshot a call returned (starting a desktop speaker that runs already answers with
   * its state and reports nothing): taken unless a report came since `mark`. */
  seed(mark: number, info: NonNullable<DesktopEvent["speaker"]>): void;
}

/** What the voice session needs of it: a speaker of this computer standing by can't see
 * what the speaking one plays. */
export const sessionSpeakerState = (info: LocalSpeakerInfo): SpeakerState => ({
  ...info,
  unknown: Boolean(info.running && info.active === false),
});

/** Two reports alike but for the utterance being said (its count and words). */
function sameButUtterance(a: LocalSpeakerInfo, b: LocalSpeakerInfo) {
  const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
  for (const key of keys) {
    if (key === "reading") continue;
    if (a[key as keyof LocalSpeakerInfo] !== b[key as keyof LocalSpeakerInfo])
      return false;
  }
  return (
    a.reading?.workspace === b.reading?.workspace &&
    a.reading?.thread === b.reading?.thread &&
    a.reading?.seq === b.reading?.seq
  );
}

/** A gateway event of a phone's speaker, as `host.onEvent` passes it on. */
interface GatewaySpeakerEvent {
  type: string;
  speaker?: { playing?: boolean; paused?: boolean; reading?: unknown };
  text?: unknown;
}

export function useLocalSpeaker(host: DesktopAPI): LocalSpeaker {
  const [info, setInfo] = useState<LocalSpeakerInfo>();
  const reports = useRef(0);
  const [utterance] = useState(() => new UtteranceStore());
  useEffect(() => {
    const report = (next: LocalSpeakerInfo) => {
      reports.current++;
      setInfo((was) => (was && sameButUtterance(was, next) ? was : next));
    };
    // Whether the phone's gateway says what is read (`reading`); else each utterance's words.
    let gatewayReads = false;
    const off = host.onEvent((event) => {
      if (event.type === "voice-speaker" && event.speaker) {
        report(event.speaker);
        utterance.set(event.speaker.reading);
        return;
      }
      const gateway = event as GatewaySpeakerEvent;
      if (gateway.type === "voice-device-speaker" && gateway.speaker) {
        const reading = speakerReading(gateway.speaker.reading);
        if (reading) gatewayReads = true;
        if (reading || gatewayReads) utterance.set(reading);
        else if (!gateway.speaker.playing && !gateway.speaker.paused)
          utterance.set(undefined);
      } else if (
        gateway.type === "voice-speak" &&
        !gatewayReads &&
        typeof gateway.text === "string"
      )
        utterance.set({ text: gateway.text });
    });
    const native = host.nativeVoice?.onEvent((event) => {
      if (event.type === "speaker" && event.speaker) {
        report({ ...event.speaker, active: true });
        if (!event.speaker.playing && !event.speaker.paused)
          utterance.set(undefined);
      }
    });
    return () => {
      off();
      native?.();
    };
  }, [host, utterance]);
  const mark = useCallback(() => reports.current, []);
  const seed = useCallback(
    (at: number, snapshot: NonNullable<DesktopEvent["speaker"]>) => {
      if (reports.current !== at) return;
      setInfo(snapshot);
      utterance.set(snapshot.reading);
    },
    [utterance],
  );
  return useMemo(
    () => ({ info, mark, seed, utterance }),
    [info, mark, seed, utterance],
  );
}

/** Whether it reads aloud now (playing, not paused). */
export const speakerPlaying = (info?: LocalSpeakerInfo) =>
  !!info?.playing && !info.paused;

/**
 * Quiet: this device's speaker stops reading and empties its queue. When another speaker of
 * this computer speaks for it (the TUI's), the hub reaches that one by the shared device.
 */
export async function quietSpeaker(
  host: DesktopAPI,
  rpc: (method: string, params?: Json) => Promise<Json>,
  info?: LocalSpeakerInfo,
) {
  const local = host.voiceSpeaker
    ? () => host.voiceSpeaker!("silence")
    : host.nativeVoice?.speaker
      ? () => host.nativeVoice!.speaker!("silence")
      : undefined;
  if (local && info?.running && info.active !== false) await local();
  else
    await rpc("speech.control", {
      op: "stop",
      speaker: info?.device || info?.name || undefined,
    });
}

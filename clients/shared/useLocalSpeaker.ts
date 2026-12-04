// This device's speaker as it reports itself (desktop: `voice-speaker` events of
// desktop/voice.ts; phone: the native plugin's `speaker` events). App keeps it for every page,
// so the voice dock starts from what the speaker does now, and the header can offer Quiet
// while it speaks on a page without the dock.
import { useCallback, useEffect, useRef, useState } from "react";
import type { DesktopAPI, DesktopEvent, Json } from "./types";
import type { SpeakerState } from "./voice";

export type LocalSpeakerInfo = SpeakerState & {
  running?: boolean;
  /** Whether this speaker is the one speaking for the computer (else it stands by). */
  active?: boolean;
  name?: string;
  device?: string;
  reading?: { workspace: string; thread: string; seq: number };
};

export interface LocalSpeaker {
  info?: LocalSpeakerInfo;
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

export function useLocalSpeaker(host: DesktopAPI): LocalSpeaker {
  const [info, setInfo] = useState<LocalSpeakerInfo>();
  const reports = useRef(0);
  useEffect(() => {
    const off = host.onEvent((event) => {
      if (event.type === "voice-speaker" && event.speaker) {
        reports.current++;
        setInfo(event.speaker);
      }
    });
    const native = host.nativeVoice?.onEvent((event) => {
      if (event.type === "speaker" && event.speaker) {
        reports.current++;
        setInfo({ ...event.speaker, active: true });
      }
    });
    return () => {
      off();
      native?.();
    };
  }, [host]);
  const mark = useCallback(() => reports.current, []);
  const seed = useCallback(
    (at: number, snapshot: NonNullable<DesktopEvent["speaker"]>) => {
      if (reports.current === at) setInfo(snapshot);
    },
    [],
  );
  return { info, mark, seed };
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

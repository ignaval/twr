import { VolumeX } from "lucide-react";
import type { DesktopAPI, Json } from "./types";
import {
  quietSpeaker,
  speakerPlaying,
  type LocalSpeaker,
} from "./useLocalSpeaker";

/**
 * Quiet, in the header, while this device reads a reply aloud on a page without the voice
 * dock (Settings, the Threads grid…): the dock's Quiet is not on screen there, and reading
 * aloud goes on. Nothing while it is silent.
 */
export function SpeakingIndicator({
  host,
  rpc,
  speaker,
  onError,
}: {
  host: DesktopAPI;
  rpc: (method: string, params?: Json) => Promise<Json>;
  speaker: LocalSpeaker;
  onError: (error: unknown) => void;
}) {
  if (!speakerPlaying(speaker.info)) return null;
  return (
    <button
      type="button"
      className="toolbar-button speaking-indicator no-drag"
      aria-label="Quiet: stop reading aloud"
      title="Reading a reply aloud · Quiet stops it"
      onClick={() => void quietSpeaker(host, rpc, speaker.info).catch(onError)}
    >
      <VolumeX size={14} aria-hidden="true" />
      <span>Quiet</span>
    </button>
  );
}

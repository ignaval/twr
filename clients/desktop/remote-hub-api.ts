// The page's host while the desktop app shows a remote hub (renderer.tsx): the remote hub's
// API, with what belongs to this computer kept from the local one. Voice is split: the
// microphone, recognition (`twr voice`) and every word said aloud stay on this computer;
// everything said to a hub (`rpc`: messages, `voice.session`, `voice.listen`,
// `voice.confirm`, `briefing`) goes to the hub that is shown, because the page's `rpc` is the
// remote one. Replies are read aloud here by a speaker the hub's gateway runs for this app
// (desktop/remote-speaker.ts), and every request to read or control reading names it.
import type { VoiceGateway } from "../shared/gatewaySpeaker";
import type { DesktopAPI, DesktopEvent, Json } from "../shared/types";
import { createRemoteSpeaker } from "./remote-speaker";

/**
 * This computer's events a remote hub's view still takes: the app's menus and tray, its
 * screen reader, its theme, and its read-aloud voices' downloads and previews. Never
 * `voice-speaker` (this computer's `twr speak` reads this computer's hubs, not the one shown)
 * nor a local workspace's own events.
 */
export const LOCAL_EVENTS_FOR_REMOTE: ReadonlySet<DesktopEvent["type"]> =
  new Set([
    "menu-new",
    "menu-hands-free",
    "menu-catch-up",
    "screen-reader",
    "menu-palette",
    "menu-text-larger",
    "menu-text-smaller",
    "menu-text-reset",
    "menu-attention",
    "menu-settings",
    "inbox-poll",
    "theme",
    "voice-install",
    "voice-preview",
  ]);

/**
 * The gateway's events of a device's speaker and voices: the app's speaker
 * (desktop/remote-speaker.ts) takes them, and the page hears its `voice-speaker` events
 * instead. The voices' downloads and previews are this computer's (`voice-install` and
 * `voice-preview` from the local host).
 */
export const GATEWAY_VOICE_EVENTS: ReadonlySet<DesktopEvent["type"]> = new Set([
  "voice-speak",
  "voice-audio",
  "voice-speak-stop",
  "voice-device-speaker",
  "voice-preview-error",
  "voice-install",
]);

/** The hub methods that read aloud or control reading: they name this app's speaker. */
const SPEAKER_METHODS = new Set(["speech.request", "speech.control"]);

export type RemoteHubApi = DesktopAPI & {
  /** The app leaves this hub: its speaker there stops. */
  dispose(): Promise<void>;
};

/**
 * The host for a remote hub's view. With `gateway` (the hub connection's own calls) and a
 * voice on this computer, the app reads aloud here through a speaker the gateway runs for it;
 * without, nothing is read aloud (`voiceSpeaker` is left out).
 */
export function remoteHubApi(
  remote: DesktopAPI,
  local: DesktopAPI,
  gateway?: VoiceGateway,
): RemoteHubApi {
  const speaker =
    gateway && local.voiceSay ? createRemoteSpeaker(gateway, local) : undefined;
  return {
    ...remote,
    // This computer's screen reader, whichever hub is shown: spoken approvals stay off while
    // one runs (docs/voice.md, "In the apps").
    screenReader: local.screenReader,
    // Recording and recognition on this computer, with its own speech model.
    voiceStatus: local.voiceStatus,
    voiceSetup: local.voiceSetup,
    voiceReplies: local.voiceReplies,
    voiceCloud: local.voiceCloud,
    voiceCorrections: local.voiceCorrections,
    voicePair: local.voicePair,
    voiceArm: local.voiceArm,
    voiceTranscribe: local.voiceTranscribe,
    // Said on this computer, with its read-aloud voice: twr's own words through the speaker,
    // which holds the hub's sentences while they are said.
    voiceSay: speaker?.voiceSay ?? local.voiceSay,
    voiceSayStop: speaker?.voiceSayStop ?? local.voiceSayStop,
    readAloudVoices: local.readAloudVoices,
    voiceSpeaker: speaker?.voiceSpeaker,
    // What is read aloud, or how, without naming a speaker: this app's, never every speaker
    // of the hub (the hub machine's own would play it there).
    rpc: async (method: string, params?: Json) =>
      remote.rpc(
        method,
        speaker &&
          SPEAKER_METHODS.has(method) &&
          !params?.speaker &&
          !params?.attachment
          ? { ...params, ...(await speaker.target()) }
          : params,
      ),
    // `[voice] listen_while_speaking` is this computer's setting (its `voiceStatus` reads
    // it): written here, not into the remote hub's config.
    configSet: (table, key, value) =>
      table.length === 1 &&
      table[0] === "voice" &&
      key === "listen_while_speaking"
        ? local.configSet(table, key, value)
        : remote.configSet(table, key, value),
    onEvent: (callback) => {
      const offRemote = remote.onEvent((event) => {
        if (!GATEWAY_VOICE_EVENTS.has(event.type)) callback(event);
      });
      const offLocal = local.onEvent((event) => {
        if (LOCAL_EVENTS_FOR_REMOTE.has(event.type)) callback(event);
      });
      const offSpeaker = speaker?.onEvent(callback);
      return () => {
        offRemote();
        offLocal();
        offSpeaker?.();
      };
    },
    dispose: async () => {
      await speaker?.dispose();
    },
  };
}

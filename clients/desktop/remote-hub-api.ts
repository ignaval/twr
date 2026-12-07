// The page's host while the desktop app shows a remote hub (renderer.tsx): the remote hub's
// API, with what belongs to this computer kept from the local one. Voice is split: the
// microphone, recognition (`twr voice`), one-off speech (spoken approvals' read-backs,
// briefings) and the read-aloud voice stay on this computer; everything said to a hub
// (`rpc`: messages, `voice.session`, `voice.listen`, `voice.confirm`, `briefing`) goes to the
// hub that is shown, because the page's `rpc` is the remote one.
import type { DesktopAPI, DesktopEvent } from "../shared/types";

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
 * The host for a remote hub's view. `voiceSpeaker` is left out on purpose: this computer's
 * speaker (`twr speak --control stdio`) registers with this computer's hubs only, so on a
 * remote hub it would read another hub's replies and announce its requests, and live reading
 * turned on through the remote hub would never find it. Without it the voice dock still
 * dictates, sends hands-free and says read-backs and briefings here; replies are not read
 * aloud (docs/voice.md, "Where it plays").
 */
export function remoteHubApi(
  remote: DesktopAPI,
  local: DesktopAPI,
): DesktopAPI {
  return {
    ...remote,
    // This computer's screen reader, whichever hub is shown: spoken approvals stay off while
    // one runs (docs/voice.md, "In the apps").
    screenReader: local.screenReader,
    // Recording and recognition on this computer, with its own speech model.
    voiceStatus: local.voiceStatus,
    voiceSetup: local.voiceSetup,
    voiceArm: local.voiceArm,
    voiceTranscribe: local.voiceTranscribe,
    // Said once on this computer, with its read-aloud voice.
    voiceSay: local.voiceSay,
    voiceSayStop: local.voiceSayStop,
    readAloudVoices: local.readAloudVoices,
    voiceSpeaker: undefined,
    // `[voice] listen_while_speaking` is this computer's setting (its `voiceStatus` reads
    // it): written here, not into the remote hub's config.
    configSet: (table, key, value) =>
      table.length === 1 &&
      table[0] === "voice" &&
      key === "listen_while_speaking"
        ? local.configSet(table, key, value)
        : remote.configSet(table, key, value),
    onEvent: (callback) => {
      const offRemote = remote.onEvent(callback);
      const offLocal = local.onEvent((event) => {
        if (LOCAL_EVENTS_FOR_REMOTE.has(event.type)) callback(event);
      });
      return () => {
        offRemote();
        offLocal();
      };
    },
  };
}

// What the voice dock does with what only a phone has (docs/mobile.md, "Voice in the
// background"): the host's `phone` (mobile/src/voice.ts) is told the dock's state and the
// count of requests waiting (the notification, Now Playing, the Live Activity), plays a haptic
// as voice changes, keeps a Live Activity for each hands-free session, and hands the headset's
// and lock screen's buttons to the dock's own actions. All of it here, in one place, so the
// adapter can change under it. A computer has no `phone`: none of this runs there.
import { useCallback, useEffect, useRef, useState } from "react";
import type { SpokenApprovals } from "./spokenApprovals";
import type {
  NativePhone,
  PhoneCapabilities,
  PhoneRemoteAction,
  PhoneRemoteCommand,
  PhoneRemoteContext,
  PhoneVoiceState,
} from "./voice";

/** How long after twr fell silent a control still means "Quiet", never "start listening":
 * a press meant to stop the voice that lands just after it ended. */
export const RECENTLY_SPOKE_MS = 2000;

/**
 * What a media control does, where the adapter doesn't say (`NativePhone.remoteAction`):
 * play/pause is Quiet while twr speaks, else hands-free on or off; pause is Quiet or
 * hands-free off; a bare play does nothing (a lock screen's play must not start the
 * microphone); held (Android), push to talk while hands-free is off; stop ends voice. Off the
 * screen, and within RECENTLY_SPOKE_MS of twr falling silent, nothing starts listening.
 */
export function phoneRemoteAction(
  command: PhoneRemoteCommand,
  now: PhoneRemoteContext,
): PhoneRemoteAction | undefined {
  const action = ((): PhoneRemoteAction | undefined => {
    switch (command) {
      case "togglePlayPause":
        return now.speaking
          ? "quiet"
          : now.handsFree
            ? "endHandsFree"
            : "startHandsFree";
      case "play":
        return undefined;
      case "pause":
        return now.speaking
          ? "quiet"
          : now.handsFree
            ? "endHandsFree"
            : undefined;
      case "stop":
        return "stop";
      case "talkStart":
        return now.handsFree ? undefined : now.speaking ? "quiet" : "talkStart";
      case "talkEnd":
        return now.talking ? "talkEnd" : undefined;
    }
  })();
  return (now.background || now.recentlySpoke) && starts(action)
    ? undefined
    : action;
}

/** An action that opens the microphone. */
const starts = (action: PhoneRemoteAction | undefined) =>
  action === "startHandsFree" || action === "talkStart";

/** What the dock tells the phone and does for it. */
export interface PhoneControlsInput {
  state: PhoneVoiceState;
  /** Requests waiting on the user in the workspace. */
  waiting: number;
  handsFree: boolean;
  /** twr speaks now (a reply, or its own words). */
  speaking: boolean;
  /** Push to talk records. */
  talking: boolean;
  /** A voice session is on: hands-free, a recording, this phone's speaker running, its own
   * words being said. The buttons do nothing otherwise. */
  session: boolean;
  /** Spoken approvals: a haptic for an answer taken, refused or kept for the screen. */
  approvals?: SpokenApprovals;
  quiet(): void;
  startHandsFree(): void;
  endHandsFree(): void;
  talkStart(): void;
  talkEnd(): void;
  /** Voice off: quiet, and hands-free or a recording ended. */
  stop(): void;
}

export interface PhoneControls {
  /** A tick, for Quiet and Skip (by a button or a control). */
  tick(): void;
  /** Voice stopped while twr was off the screen: said once it is back, until dismissed. */
  notice?: string;
  dismissNotice(): void;
}

const NOTICE = "Voice stopped when twr left the screen";

export function usePhoneControls(
  phone: NativePhone | undefined,
  input: PhoneControlsInput,
): PhoneControls {
  const latest = useRef(input);
  latest.current = input;
  const [caps, setCaps] = useState<PhoneCapabilities>();
  const capsRef = useRef(caps);
  capsRef.current = caps;
  const [notice, setNotice] = useState<string>();
  /** twr is off the screen now (the plugin's `background` events). */
  const away = useRef(false);
  /** Voice was on as twr left the screen and did not go on there. */
  const stopped = useRef(false);
  const offScreen = () =>
    away.current ||
    (typeof document !== "undefined" && document.visibilityState === "hidden");

  useEffect(() => {
    if (!phone) return;
    let live = true;
    phone
      .capabilities()
      .then((c) => live && setCaps(c))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [phone]);

  // The notification, Now Playing and the Live Activity say what the dock says.
  const { state, waiting, handsFree } = input;
  useEffect(() => {
    phone?.show({ state, waiting });
  }, [phone, state, waiting]);

  // A haptic as voice changes: listening began, a confirmation waits. Each on the change,
  // never again while it lasts.
  const was = useRef(state);
  useEffect(() => {
    const before = was.current;
    was.current = state;
    if (!phone || before === state) return;
    if (state === "listening") phone.haptic("listening");
    else if (state === "confirming") phone.haptic("confirm");
  }, [phone, state]);

  // A spoken answer: taken (confirm), or refused or kept for the screen (warning).
  const approvals = input.approvals;
  useEffect(() => {
    if (!phone || !approvals) return;
    approvals.onOutcome = (outcome) =>
      phone.haptic(outcome === "confirmed" ? "confirm" : "warning");
    return () => {
      approvals.onOutcome = undefined;
    };
  }, [phone, approvals]);

  // The Live Activity: started with hands-free once it listens (the adapter starts one only
  // then, and iOS only on screen), told each change, ended with it and with the page (the
  // adapter ends it by itself too as hands-free ends). A start that came too early (the
  // adapter not yet listening) is tried again at the next change of state.
  const activity = useRef<"starting" | "on">(undefined);
  useEffect(() => {
    if (!phone) return;
    if (handsFree && !activity.current && state === "listening") {
      activity.current = "starting";
      void (async () => {
        const c =
          capsRef.current ??
          (await phone.capabilities().catch(() => undefined));
        const on =
          !!c?.liveActivity &&
          (await phone.liveActivity
            .start({
              state: latest.current.state,
              waiting: latest.current.waiting,
            })
            .catch(() => false));
        if (activity.current !== "starting") {
          // Hands-free ended meanwhile.
          if (on) phone.liveActivity.end();
          return;
        }
        activity.current = on ? "on" : undefined;
        if (on && !latest.current.handsFree) {
          activity.current = undefined;
          phone.liveActivity.end();
        }
      })();
    } else if (!handsFree && activity.current) {
      const on = activity.current === "on";
      activity.current = undefined;
      if (on) phone.liveActivity.end();
    }
  }, [phone, handsFree, state]);
  useEffect(() => {
    if (phone && activity.current === "on")
      phone.liveActivity.update({ state, waiting });
  }, [phone, state, waiting]);
  useEffect(() => {
    if (!phone) return;
    const end = () => {
      const on = activity.current === "on";
      activity.current = undefined;
      if (on) phone.liveActivity.end();
    };
    window.addEventListener("pagehide", end);
    return () => {
      window.removeEventListener("pagehide", end);
      end();
    };
  }, [phone]);

  // When twr last fell silent: a press just after is taken as Quiet that came late.
  const silentAt = useRef(0);
  const spoke = useRef(input.speaking);
  useEffect(() => {
    if (spoke.current && !input.speaking) silentAt.current = Date.now();
    spoke.current = input.speaking;
  }, [input.speaking]);

  // The headset's and the lock screen's buttons: only while a voice session is on, and
  // nothing that listens while twr is off the screen or just after it fell silent.
  useEffect(() => {
    if (!phone) return;
    return phone.onRemote((command) => {
      const now = latest.current;
      if (!now.session) return;
      // What the dock knows, with what the adapter knows of it (a newer one says what it
      // reads and whether it fell silent a moment ago).
      const adapter = phone.remoteState?.() ?? {};
      const background = offScreen() || !!adapter.background;
      const context: PhoneRemoteContext = {
        ...adapter,
        speaking: now.speaking || !!adapter.speaking,
        handsFree: now.handsFree || !!adapter.handsFree,
        recentlySpoke:
          !!adapter.recentlySpoke ||
          Date.now() - silentAt.current < RECENTLY_SPOKE_MS,
        talking: now.talking,
        background,
      };
      const action = phone.remoteAction
        ? phone.remoteAction(command, context)
        : phoneRemoteAction(command, context);
      if (!action || ((background || context.recentlySpoke) && starts(action)))
        return;
      switch (action) {
        case "quiet":
          phone.haptic("tick");
          now.quiet();
          break;
        case "startHandsFree":
          now.startHandsFree();
          break;
        case "endHandsFree":
          now.endHandsFree();
          break;
        case "talkStart":
          now.talkStart();
          break;
        case "talkEnd":
          now.talkEnd();
          break;
        case "stop":
          now.stop();
          break;
      }
    });
  }, [phone]);

  // Off the screen and back: nothing is shown meanwhile; voice that stopped as twr left
  // (the setting off, or the system ended it there) is said once twr is back.
  useEffect(() => {
    if (!phone) return;
    // Voice went on as twr left: a later `kept: false` means it ended there (the adapter
    // ended the session already).
    let wentOn = false;
    return phone.onBackground(({ background, kept }) => {
      away.current = background;
      if (background) {
        if (kept) wentOn = true;
        else if (wentOn || latest.current.session) stopped.current = true;
        if (!kept) wentOn = false;
      } else {
        wentOn = false;
        if (!stopped.current) return;
        stopped.current = false;
        const c = capsRef.current;
        setNotice(
          c?.background && !c.backgroundEnabled
            ? `${NOTICE} · Settings › Voice can keep it on`
            : NOTICE,
        );
      }
    });
  }, [phone]);
  // A new session makes the notice old news.
  useEffect(() => {
    if (handsFree) setNotice(undefined);
  }, [handsFree]);

  const tick = useCallback(() => phone?.haptic("tick"), [phone]);
  const dismissNotice = useCallback(() => setNotice(undefined), []);
  return { tick, notice, dismissNotice };
}

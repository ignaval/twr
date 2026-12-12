import { cloudLabels, type CloudNotice } from "./cloudSpeech";
// The voice dock (docs/voice.md, docs/read-aloud.md), for talking to the orchestrator and
// hearing it, folded into the message box (Composer's places, `slots`): its orb, right before
// Send, is push to talk (click to talk and click again, or hold it and let go); its tools
// after Upload are the briefings, Hands-free (listens until stopped), live reading's switch
// and the voice settings; a row at the box's foot says what voice does while it does
// something. While this device reads a reply aloud the row and the orb are Quiet (and so is
// Space, outside fields and controls).
// Cloud dictation is opt-in and push-only. Hands-free sends through `say` with
// `voice: true`, dictation fills the message box.
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from "react";
import {
  AudioLines,
  BellRing,
  Download,
  Headphones,
  KeyboardOff,
  Loader,
  Mic,
  MicOff,
  Newspaper,
  ShieldQuestion,
  SlidersHorizontal,
  Square,
  X,
} from "lucide-react";
import { createPortal, flushSync } from "react-dom";
import { ActionsMenu, type MenuItem } from "./ActionsMenu";
import { HandsFreeSheet } from "./HandsFreeSheet";
import { PhoneTalk, type PhoneVoiceProps } from "./PhoneVoice";
import { usePhoneControls } from "./phoneControls";
import { ReadAloudControl } from "./ReadAloudControl";
import type { ComposerVoiceSlots } from "./Composer";
import type { BriefingKind, DesktopAPI, Json } from "./types";
import type { OwnVoice, OwnVoiceState } from "./ownVoice";
import {
  SCREEN_READER_PROBLEM,
  SPOKEN_APPROVALS_DETAIL,
  type ApprovalState,
  type SpokenApprovals,
} from "./spokenApprovals";
import { confirmTimeLeft, useTicking } from "./VoiceConfirmCard";
import {
  VoiceSession,
  createNativeCapture,
  createWebCapture,
  commandHints,
  dictationPreferences,
  vocabularyWords,
  type VoiceCapture,
  type VoiceCaptureStatus,
  type VoiceSessionState,
  type VoiceSpeaker,
} from "./voice";
import {
  MODAL_OPEN,
  autoLive,
  dockModel,
  handsFreeHint,
  headphonesFrom,
  setAutoLive,
  spaceQuiets,
  voiceShortcut,
  confirmListening,
  dockAnnouncement,
  type DockConfirm,
  type DockModel,
} from "./voiceDockState";
import {
  quietSpeaker,
  sessionSpeakerState,
  speakerPlaying,
  useLocalSpeaker,
  type LocalSpeaker,
} from "./useLocalSpeaker";

const HOLD_MS = 350;
/** How long the dock says "Thinking" after a spoken message at most, with no reply read. */
const AWAIT_MS = 120_000;
/** A message sent while the orchestrator was idle: it has this long to start working. */
const AWAIT_START_MS = 4_000;
/** The tray's Start hands-free waits this long for the workspace to connect. */
const REQUEST_WAIT_MS = 15_000;

/**
 * Runs a call nobody waits for. A view's host calls fail once its hub connection is closed
 * (switching hubs, forgetting one): cleanup then has nothing left to undo.
 */
const quietly = (call: Promise<unknown> | undefined) => {
  void call?.catch(() => {});
};

/** Whether this host can listen (a microphone and a recognizer): hands-free can start. */
export const voiceAvailable = (host: DesktopAPI) =>
  !!host.nativeVoice || (!!host.voiceTranscribe && !!host.voiceStatus);

function voiceCapture(
  host: DesktopAPI,
  notice: (value: CloudNotice) => void,
): VoiceCapture | undefined {
  if (host.nativeVoice) return createNativeCapture(host.nativeVoice);
  if (host.voiceTranscribe && host.voiceStatus && navigator.mediaDevices)
    return createWebCapture(
      async (wav, hint, options) =>
        (await host.voiceTranscribe!(wav, hint, options)).text,
      () => host.voiceStatus!(),
      host.voiceCloud,
      notice,
    );
  return undefined;
}

/** Whether a screen reader seems to run (desktop only: phones' plugins don't say). */
function useScreenReader(host: DesktopAPI) {
  const [on, setOn] = useState(false);
  useEffect(() => {
    let live = true;
    void host
      .screenReader?.()
      .then((value) => live && setOn(!!value))
      .catch(() => {});
    const off = host.onEvent((event) => {
      if (event.type === "screen-reader") setOn(!!event.screenReader);
    });
    return () => {
      live = false;
      off();
    };
  }, [host]);
  return on;
}

/** Whether this desktop's sound goes to headphones (undefined: it can't tell). The browser
 * names devices only while the microphone is allowed (the desktop allows it only while armed,
 * desktop/main.ts), so they are read again as devices change, and by `read` once it is armed. */
function useHeadphones(enabled: boolean) {
  const [worn, setWorn] = useState<boolean>();
  const reread = useRef<() => void>(() => {});
  useEffect(() => {
    const media = navigator.mediaDevices;
    if (!enabled || !media?.enumerateDevices) return;
    let live = true;
    const read = () =>
      void media
        .enumerateDevices()
        .then((devices) => live && setWorn(headphonesFrom(devices)))
        .catch(() => {});
    reread.current = read;
    read();
    media.addEventListener?.("devicechange", read);
    return () => {
      live = false;
      reread.current = () => {};
      media.removeEventListener?.("devicechange", read);
    };
  }, [enabled]);
  const read = useCallback(() => reread.current(), []);
  return [worn, read] as const;
}

export interface VoiceDockProps {
  host: DesktopAPI;
  /** Changing conversation cancels recognition before it can reach a new draft. */
  context: string;
  workspace: string;
  rpc: (method: string, params?: Json) => Promise<Json>;
  connected: boolean;
  allowed: boolean;
  conversationAllowed: boolean;
  /** Sends a transcript to the orchestrator (`say`, `voice: true`). */
  submit(text: string): Promise<Json>;
  /** Dictation fills the current composer without sending. */
  draft(text: string): void;
  hint: string[];
  manualContext?: {
    threads: Parameters<typeof commandHints>[0];
    workspace: string;
  };
  /** The orchestrator's last messages: what this device may have read aloud. */
  spoken(): string[];
  /** Puts a transcript in the message box, to send as typed. */
  edit(text: string): void;
  onError(error: unknown): void;
  /** The words of the message the speaker reads (its `reading` ids), when they are on screen. */
  readingText?(thread: string, seq: number): string | undefined;
  /** The orchestrator runs a turn: a spoken message is being answered. */
  orchestratorBusy?: boolean;
  /** Settings › Voice: the read-aloud voice, speed and listening options. */
  openSettings?(): void;
  /** A request to start hands-free (the tray's Start hands-free), handled once. */
  handsFreeRequest?: number;
  onHandsFreeRequest?(): void;
  /** Spoken approvals (shared/spokenApprovals.ts): App's, shared with the attention dock. */
  approvals?: SpokenApprovals;
  /** What waits for its confirmation now (Confirming), as App last rendered it. */
  approval?: ApprovalState;
  /** This device's own words (read-backs, briefings): App's, kept across pages. */
  ownVoice?: OwnVoice;
  /** Catch me up / What needs me: a briefing in the conversation, read aloud. By button,
   * and by voice (the words said alone, in hands-free). */
  briefing?: (kind: BriefingKind) => void;
  /** This device's Spoken approvals setting, offered in the dock's Voice settings. */
  spokenApprovals?: { on: boolean; set(on: boolean): void };
  /** A phone (PhoneVoice.tsx): the Talk row in place of the dock unless ⌨ Type was chosen,
   * and hands-free as a full-screen sheet. */
  phone?: PhoneVoiceProps;
  /** This device's speaker as App keeps it across pages (useLocalSpeaker.ts); without it the
   * dock follows the speaker itself, from when it mounts. */
  localSpeaker?: LocalSpeaker;
  /** Requests waiting on the user in the workspace: a phone's notification and Live
   * Activity count them. */
  waiting?: number;
  /** The message box's places for the dock (Composer's `onVoiceSlots`): its state and
   * notices in the box, its tools in the box's bottom row, push to talk beside Send. `null`
   * while the box is not on screen yet; absent, the dock is a bar of its own. */
  slots?: ComposerVoiceSlots | null;
}

export function VoiceDock(props: VoiceDockProps) {
  const { host, rpc } = props;
  const [cloudState, setCloudState] = useState<CloudNotice>({});
  const capture = useMemo(() => voiceCapture(host, setCloudState), [host]);
  const mounted = useRef(true);
  const [state, setState] = useState<VoiceSessionState>({
    phase: "off",
    mode: "push",
    level: 0,
    partial: "",
  });
  const [status, setStatus] = useState<VoiceCaptureStatus>();
  /** Downloading the speech model (`twr voice setup`). Success needs no prompt. */
  const [setup, setSetup] = useState(false);
  // What the speaker does now: App's, kept across pages, else the dock's own from its mount.
  const ownSpeaker = useLocalSpeaker(host);
  const localSpeaker = props.localSpeaker ?? ownSpeaker;
  const localSpeakerRef = useRef(localSpeaker);
  localSpeakerRef.current = localSpeaker;
  const speakerInfo = localSpeaker.info;
  const speakerRef = useRef(speakerInfo);
  speakerRef.current = speakerInfo;
  const sessionRef = useRef<VoiceSession>(undefined);
  const latest = useRef(props);
  latest.current = props;
  /** This device's own words said lately (read-backs, briefings): echoes to drop. */
  const ownSaid = useRef<string[]>([]);
  /** Resumes for the hub's speaker paused while a spoken approval is under way. */
  const afterApproval = useRef<(() => void)[]>([]);
  const pressedAt = useRef(0);
  const readyRef = useRef<(mode: "push" | "hands-free") => Promise<boolean>>(
    async () => false,
  );
  const wasRecording = useRef(false);
  const screenReader = useScreenReader(host);
  const screenReaderRef = useRef(screenReader);
  screenReaderRef.current = screenReader;
  // `[voice] listen_while_speaking`, as this computer's config says (desktop only: phones
  // always stop listening while they read).
  const desktopVoice = !host.nativeVoice && !!host.voiceStatus;
  const [listenWhileSpeaking, setListenWhileSpeaking] = useState<boolean>();
  const [headphones, rereadHeadphones] = useHeadphones(
    desktopVoice && !!capture,
  );

  // This device's speaker: the desktop's own `twr speak`, or the mobile one. When it is not
  // the one speaking (another speaker of this computer is), controls go through the hub.
  const speaker = useMemo<VoiceSpeaker | undefined>(() => {
    const local = host.voiceSpeaker
      ? (op: "pause" | "resume" | "skip" | "stop") =>
          host.voiceSpeaker!(op === "stop" ? "silence" : op)
      : host.nativeVoice?.speaker
        ? (op: "pause" | "resume" | "skip" | "stop") =>
            host.nativeVoice!.speaker!(op === "stop" ? "silence" : op)
        : undefined;
    if (!local) return undefined;
    // Another speaker of this computer (the TUI's own) may speak for it while this one
    // stands by: they share the device id, so the hub reaches whichever speaks.
    const target = () =>
      speakerRef.current?.device || speakerRef.current?.name || undefined;
    return {
      async control(op) {
        const info = speakerRef.current;
        if (info?.running && info.active !== false) await local(op);
        else await rpc("speech.control", { op, speaker: target() });
      },
      async live(on) {
        if (host.voiceSpeaker) {
          const mark = localSpeakerRef.current.mark();
          const started = await host.voiceSpeaker(on ? "start" : "stop");
          if (!on) return;
          // A speaker that ran already answers with what it does and reports nothing: the
          // session starts from it (a reply being read keeps hands-free deaf).
          localSpeakerRef.current.seed(mark, started);
          if (localSpeakerRef.current.mark() === mark)
            sessionRef.current?.speakerState(sessionSpeakerState(started));
          const workspace = latest.current.workspace;
          const device = target() || started.device || started.name;
          const mine = async () => {
            const status = await rpc("speech.status");
            return (status.speakers as Json[] | undefined)?.find(
              (s) => s.device === device || s.name === device,
            );
          };
          // A screen reader reads the conversation already: hands-free leaves live reading
          // off, so two voices don't talk at once. What an earlier session turned on by
          // itself goes off again; what the user turned on stays (the dock's switch).
          if (screenReaderRef.current) {
            if (!autoLive(workspace)) return;
            try {
              if ((await mine())?.live)
                await rpc("speech.control", {
                  op: "live",
                  value: false,
                  speaker: device,
                });
              setAutoLive(workspace, false);
            } catch {}
            return;
          }
          // The speaker attaches in a moment; live reading is turned on once one of this
          // computer's has. On already, it was the user's doing or an earlier session's.
          let last: unknown;
          for (let tries = 0; tries < 20; tries++) {
            try {
              const speaker = await mine();
              if (speaker?.live) return;
              if (speaker) {
                await rpc("speech.control", {
                  op: "live",
                  value: true,
                  speaker: device,
                });
                setAutoLive(workspace, true);
                return;
              }
              last = new Error("This computer's speaker has not attached");
            } catch (error) {
              last = error;
            }
            await new Promise((r) => setTimeout(r, 250));
          }
          throw last;
        } else await host.nativeVoice?.speaker?.(on ? "start" : "stop");
      },
    };
  }, [host, rpc]);

  const session = useMemo(
    () =>
      capture
        ? new VoiceSession({
            capture,
            speaker,
            submit: async (text) => latest.current.submit(text),
            draft: (text) => latest.current.draft(text),
            repeat: async () => {
              await rpc("speech.request", {
                last: 1,
                ...(speakerRef.current?.name
                  ? { speaker: speakerRef.current.name }
                  : {}),
              });
            },
            hint: () => latest.current.hint,
            manualHints: () => {
              const context = latest.current.manualContext;
              return commandHints(context?.threads ?? [], [
                ...vocabularyWords(dictationPreferences().vocabulary),
                context?.workspace ?? "",
              ]);
            },
            quickTurns: () =>
              !latest.current.spokenApprovals?.on &&
              dictationPreferences().quick,
            // What may come back as an echo: the replies (also from a speaker of this
            // computer it can't see), and this device's own words, only of what was said
            // while they were (a read-back says the confirmation phrase itself).
            spoken: () => latest.current.spoken(),
            ownSpoken: () => ownSaid.current,
            prepare: (mode) => readyRef.current(mode),
            onChange: setState,
            handBack: (result, text, how) =>
              latest.current.approvals?.handBack(result as Json, text, how) ===
              "confirming",
            confirming: () => !!latest.current.approvals?.state,
            confirmHeard: (text, utterance) =>
              latest.current.approvals?.heard(text, utterance) ??
              Promise.resolve(false),
            briefing: (kind) =>
              latest.current.briefing?.(
                kind === "catchUp" ? "catch_up" : "needs_me",
              ),
            own: {
              control: (control) => {
                const own = latest.current.ownVoice;
                if (!own || (control !== "quiet" && !own.reading)) return false;
                return own.control(control);
              },
            },
          })
        : undefined,
    [capture, speaker, rpc],
  );
  sessionRef.current = session;

  // This device's own words (OwnVoice): hands-free doesn't hear them (a read-back: not even
  // with Listen while speaking); they are kept as echoes to drop; the hub's speaker on this
  // device waits while they are said (until a spoken approval is over, for a read-back).
  const ownVoice = props.ownVoice;
  const [own, setOwn] = useState<OwnVoiceState | undefined>(ownVoice?.state);
  useLayoutEffect(() => {
    if (!ownVoice) return;
    const changed = (next: OwnVoiceState) => {
      setOwn(next);
      session?.ownVoice({ playing: next.playing, strict: next.strict });
      if (next.playing && next.text && !ownSaid.current.includes(next.text))
        ownSaid.current = [...ownSaid.current, next.text].slice(-8);
    };
    changed(ownVoice.state);
    return ownVoice.subscribe(changed);
  }, [ownVoice, session]);
  useEffect(() => {
    if (!ownVoice) return;
    ownVoice.duck = async (kind) => {
      const info = speakerRef.current;
      if (kind === "readback") {
        // A spoken approval holds the speaker from its read-back to its end, playing or not:
        // a reply that came meanwhile would talk over the read-back, or keep hands-free deaf
        // through the window. A phone's speaker also keeps the gateway's utterances waiting.
        const native = host.nativeVoice;
        if (native?.holdSpeech) {
          native.holdSpeech(true);
          afterApproval.current.push(() => native.holdSpeech?.(false));
        }
        // Another speaker of this computer (the TUI's) is held through the hub. Paused by
        // the user already: it stays so after.
        if (!speaker || !info?.running || info.paused) return undefined;
        try {
          await speaker.control("pause");
        } catch {
          // Nothing keeps it from talking over the approval, nor can this device tell when it
          // does (another speaker of this computer): it ends.
          latest.current.approvals?.unheld();
          return undefined;
        }
        afterApproval.current.push(
          () => void speaker.control("resume").catch(() => {}),
        );
        return undefined;
      }
      if (!speaker || !info?.playing || info.paused) return undefined;
      await speaker.control("pause").catch(() => {});
      return () => void speaker.control("resume").catch(() => {});
    };
    return () => {
      ownVoice.duck = undefined;
    };
  }, [ownVoice, speaker, host]);
  // A spoken approval over: what it kept paused goes on, and hands-free hears again.
  const approvals = props.approvals;
  useEffect(() => {
    if (!approvals) return;
    approvals.onEnd = () => {
      session?.releaseKept();
      const resumes = afterApproval.current;
      afterApproval.current = [];
      for (const resume of resumes) resume();
      session?.recheck();
    };
    return () => {
      approvals.onEnd = undefined;
    };
  }, [approvals, session]);
  // A screen reader's voice can't be told from the user's, and it would say the read-back
  // and the phrase on screen: spoken approvals are off while one runs (desktop; a phone's
  // can't be told, so what is announced never has the phrase).
  useEffect(() => {
    approvals?.suppress(screenReader ? SCREEN_READER_PROBLEM : undefined);
  }, [approvals, screenReader]);

  // The session hears of the speaker as it reports, at once (it gates the microphone), and
  // starts from what it did before the dock was on screen: a reply read while another page
  // showed keeps a hands-free session begun now deaf, and Quiet is there.
  // (A snapshot taken as the speaker was started, which no report follows, counts too.)
  useLayoutEffect(() => {
    if (speakerInfo) session?.speakerState(sessionSpeakerState(speakerInfo));
  }, [speakerInfo, session]);
  // A spoken approval hears of it too: one that starts during the read-back talked over it.
  const speakerOn = speakerPlaying(speakerInfo);
  useLayoutEffect(() => {
    approvals?.speaker(speakerOn);
  }, [approvals, speakerOn]);
  useLayoutEffect(() => {
    const off = host.onEvent((event) => {
      if (event.type === "voice-speaker" && event.speaker)
        session?.speakerState(sessionSpeakerState(event.speaker));
    });
    const native = host.nativeVoice?.onEvent((event) => {
      if (event.type === "speaker" && event.speaker)
        session?.speakerState(
          sessionSpeakerState({ ...event.speaker, active: true }),
        );
    });
    return () => {
      off();
      native?.();
    };
  }, [host, session]);

  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      quietly(session?.end());
      quietly(host.voiceArm?.(false));
      // Another conversation, page or workspace: a spoken approval under way ends with it.
      const approvals = latest.current.approvals;
      quietly(approvals?.cancel("left"));
      approvals?.forget();
    };
  }, [props.context, session, host]);

  const ready = useCallback(
    async (mode: "push" | "hands-free") => {
      if (!capture) return false;
      const context = latest.current.context;
      const s = await capture.status().catch((error): VoiceCaptureStatus => ({
        available: false,
        local: false,
        problem: String(error),
      }));
      if (
        context !== latest.current.context ||
        !mounted.current ||
        !latest.current.connected ||
        !latest.current.allowed
      )
        return false;
      setStatus(s);
      // Spoken approvals take a confirmation only from a capture that vouches for when each
      // utterance began.
      latest.current.approvals?.setCapture({
        utterances: s.utterances === true,
      });
      if (!s.available) return false;
      if (desktopVoice) setListenWhileSpeaking(Boolean(s.listenWhileSpeaking));
      session?.setOptions({
        listenWhileSpeaking: Boolean(s.listenWhileSpeaking),
      });
      await host.voiceArm?.(true, mode);
      if (
        context !== latest.current.context ||
        !mounted.current ||
        !latest.current.connected ||
        !latest.current.allowed
      ) {
        await host.voiceArm?.(false);
        return false;
      }
      // Armed, the browser names the devices: headphones can be told now.
      rereadHeadphones();
      return true;
    },
    [capture, host, session, desktopVoice, rereadHeadphones],
  );
  readyRef.current = ready;

  // Listen while speaking, as the config says, for the dock's Voice settings and its
  // headphones offer, from the start (as Settings › Voice reads it).
  useEffect(() => {
    if (!desktopVoice || !capture) return;
    let live = true;
    void host.voiceStatus?.().then(
      (s) =>
        live &&
        setListenWhileSpeaking((old) => old ?? Boolean(s.listenWhileSpeaking)),
      () => live && setListenWhileSpeaking((old) => old ?? false),
    );
    return () => {
      live = false;
    };
  }, [host, desktopVoice, capture]);

  const setListening = useCallback(
    async (on: boolean) => {
      try {
        await host.configSet(["voice"], "listen_while_speaking", on);
        setListenWhileSpeaking(on);
        // At once: turned off mid-reply, hands-free stops hearing it now.
        session?.setOptions({ listenWhileSpeaking: on });
      } catch (error) {
        latest.current.onError(error);
      }
    },
    [host, session],
  );

  const downloadModel = useCallback(async () => {
    if (!host.voiceSetup) return;
    setSetup(true);
    try {
      const s = await host.voiceSetup();
      setStatus(s.available ? undefined : s);
      setSetup(false);
    } catch (error) {
      setSetup(false);
      setStatus({
        available: false,
        local: false,
        setup: true,
        problem: `The speech model did not download: ${error instanceof Error ? error.message : String(error)}`,
      });
    }
  }, [host]);

  // The microphone is granted while something is recorded or a session listens, and taken
  // back as soon as it isn't: push to talk finished, cancelled or dropped its recording, a
  // session ended (by its button, "stop listening", Dismiss) or failed.
  const armed =
    state.mode === "hands-free"
      ? !["off", "error"].includes(state.phase)
      : state.phase === "hearing";
  const wasArmed = useRef(false);
  useEffect(() => {
    if (wasArmed.current && !armed) quietly(host.voiceArm?.(false));
    wasArmed.current = armed;
  }, [armed, host]);

  // Losing the connection or permission cancels recognition, including late results.
  useEffect(() => {
    if ((!props.connected || !props.allowed) && state.phase !== "off")
      quietly(session?.end().then(() => host.voiceArm?.(false)));
  }, [props.connected, props.allowed, state.phase, session, host]);

  // Thinking: a spoken message was sent, and its reply has not started. It ends once this
  // device reads something, the orchestrator has finished (or never started), or a while
  // passed.
  const [awaiting, setAwaiting] = useState<{ text: string; at: number }>();
  const heard = state.heard;
  useEffect(() => {
    if (state.mode === "hands-free" && heard?.outcome === "sent")
      setAwaiting({ text: heard.text, at: Date.now() });
    else setAwaiting(undefined);
  }, [heard, state.mode]);
  const playing = !!speakerInfo?.playing && !speakerInfo.paused;
  useEffect(() => {
    if (!awaiting) return;
    if (playing || state.phase === "off" || state.phase === "hearing") {
      setAwaiting(undefined);
      return;
    }
    const age = Date.now() - awaiting.at;
    if (!props.orchestratorBusy && age >= AWAIT_START_MS) {
      setAwaiting(undefined);
      return;
    }
    const timer = setTimeout(
      () => setAwaiting((old) => (old === awaiting ? undefined : old)),
      props.orchestratorBusy
        ? Math.max(0, AWAIT_MS - age)
        : Math.max(0, AWAIT_START_MS - age),
    );
    return () => clearTimeout(timer);
  }, [awaiting, playing, state.phase, props.orchestratorBusy]);

  // Mod+Shift+Space: talk, then transcribe. Mod+Shift+L: a hands-free session on or off.
  // Space alone, while this device speaks: Quiet.
  const keys = useRef<(event: KeyboardEvent) => void>(() => {});
  useEffect(() => {
    const listener = (event: KeyboardEvent) => keys.current(event);
    window.addEventListener("keydown", listener);
    return () => window.removeEventListener("keydown", listener);
  }, []);

  const on = state.phase !== "off";
  const active = !["off", "ready", "error"].includes(state.phase);
  const recording = state.mode === "push" && state.phase === "hearing";
  // Hands-free is shown (its sheet, its error, its Stop button) until it is turned off; it
  // listens only while it hasn't failed (`armed`: a failed one has the microphone back).
  const handsFree = state.mode === "hands-free" && on;
  const handsFreeActive = handsFree && state.phase !== "error";
  const disabled = !props.allowed || !props.connected;
  // Busy: a recording is being opened, recognized or sent; a new one waits for it.
  const busy = !!session && !session.idle && !recording;
  // Hands-free ended or failed (its button, "stop listening", a lost connection, voice
  // ended on the phone): a spoken approval under way is cancelled, said on screen, and the
  // session is let go. One that listens again after a failure asks for a new one.
  const wasHandsFree = useRef(false);
  useEffect(() => {
    if (wasHandsFree.current && !handsFreeActive) {
      const approvals = latest.current.approvals;
      quietly(approvals?.cancel("left"));
      approvals?.forget();
    }
    wasHandsFree.current = handsFreeActive;
  }, [handsFreeActive]);

  const toggleHandsFree = useCallback(async () => {
    if (!session) return;
    try {
      if (
        session.state.mode === "hands-free" &&
        session.state.phase !== "off"
      ) {
        await session.end();
        await host.voiceArm?.(false);
        return;
      }
      // Spoken approvals: the session is asked for as hands-free starts, so the first
      // message has it.
      latest.current.approvals?.prepare();
      await session.begin();
    } catch (error) {
      latest.current.onError(error);
    }
  }, [session, host]);
  // Hands-free from a phone's control: begun again where it failed (not ended, as its
  // button would).
  const startHandsFree = useCallback(async () => {
    if (!session) return;
    try {
      latest.current.approvals?.prepare();
      await session.begin();
    } catch (error) {
      latest.current.onError(error);
    }
  }, [session]);

  // The tray's Start hands-free: once, when the dock can. A window it opened is still
  // connecting to the workspace: the request waits for that a while.
  const request = props.handsFreeRequest;
  const canTalk = props.connected && props.allowed && props.conversationAllowed;
  useEffect(() => {
    if (!request || !session) return;
    if (!canTalk) {
      const timer = setTimeout(() => {
        latest.current.onHandsFreeRequest?.();
        latest.current.onError(
          "Hands-free needs a connected orchestrator. Open the workspace's orchestrator, then try again.",
        );
      }, REQUEST_WAIT_MS);
      return () => clearTimeout(timer);
    }
    latest.current.onHandsFreeRequest?.();
    if (!(session.state.mode === "hands-free" && session.state.phase !== "off"))
      void toggleHandsFree();
  }, [request, session, toggleHandsFree, canTalk]);

  // A phone's hands-free is a sheet over the app: App keeps what it covers from answering.
  const sheetOpen = !!props.phone && handsFree;
  const onSheet = props.phone?.onSheet;
  useEffect(() => {
    if (!onSheet) return;
    onSheet(sheetOpen);
    return () => onSheet(false);
  }, [sheetOpen, onSheet]);

  // A phone's tick (phoneControls.ts), for Quiet and Skip.
  const tickRef = useRef<() => void>(() => {});
  const quiet = useCallback(() => {
    tickRef.current();
    latest.current.ownVoice?.stop();
    void speaker?.control("stop").catch(latest.current.onError);
  }, [speaker]);
  const skipBriefing = () => {
    tickRef.current();
    void latest.current.ownVoice?.control("skip");
  };

  // The words being read, worked out once per message (not on each of the level's ticks).
  // By its thread's id (a ULID, of one workspace only): the speaker names its workspace as
  // the hub does, which may not be how this view holds it.
  const reading = speakerInfo?.reading;
  const readingText = props.readingText;
  const readingWords = useMemo(
    () =>
      reading?.thread ? readingText?.(reading.thread, reading.seq) : undefined,
    [reading?.thread, reading?.seq, readingText],
  );
  // The sentence being said, when the speaker says it (docs/read-aloud.md#highlighting): the
  // dock and the hands-free sheet show it, else the start of its message.
  const utterance = useSyncExternalStore(
    localSpeaker.utterance.subscribe,
    localSpeaker.utterance.get,
  );
  const sentence = utterance?.text?.trim()
    ? `“${utterance.text.trim()}”`
    : undefined;
  // Confirming: a spoken approval waits. The dock says what it listens for (a phone's sheet
  // says the read-back in large words), and its countdown once the window opened.
  const approval = props.approval;
  const tick = useTicking(approval?.phase === "open");
  const left = approval ? confirmTimeLeft(approval, tick) : undefined;
  const confirming: DockConfirm | undefined = approval && {
    what:
      props.phone && handsFree
        ? `“${approval.proposal.readback}”`
        : approval.phase === "reading"
          ? "Reading the request back…"
          : approval.phase === "answering"
            ? "Answering…"
            : confirmListening(approval.proposal.confirm_phrase, state.deaf),
    heard: approval.heard,
    closesAt: approval.closesAt,
    windowMs: approval.windowMs,
    onCancel: () => quietly(latest.current.approvals?.cancel("never mind")),
  };
  const ownPlaying = !!own?.playing;
  const modelled: DockModel = dockModel({
    phase: state.phase,
    mode: state.mode,
    partial: state.partial,
    deaf: state.deaf,
    heard: state.heard,
    speaking: playing || ownPlaying,
    // A read-back's words are the confirmation card's (out of any live region).
    reading:
      ownPlaying && own?.text
        ? own.kind === "readback"
          ? "Reading the request back"
          : `“${own.text}”`
        : (sentence ?? readingWords),
    awaiting: awaiting?.text,
    confirming: confirming && {
      what: confirming.what,
      seconds: props.phone && handsFree ? left?.seconds : undefined,
    },
    hint: handsFreeHint(
      document.documentElement.dataset.platform || "",
      document.documentElement.dataset.mobile === "true",
    ),
  });
  // No microphone here (a speaker without recognition): idle is only reading aloud.
  const model: DockModel =
    !session && modelled.state === "idle"
      ? {
          state: "idle",
          title: "Read aloud",
          detail:
            "Orchestrator replies, on this computer, while live reading is on",
        }
      : modelled;

  // What the live regions announce: never the read-back or the phrase.
  const announced = dockAnnouncement(
    model,
    approval?.phase,
    own?.kind === "readback" && own.playing,
    !!state.deaf,
  );

  const start = async () => {
    if (!session) return;
    try {
      await session.press();
    } catch (error) {
      props.onError(error);
    }
  };

  // A phone: its notification and Live Activity follow the dock, haptics mark the changes,
  // and the headset's buttons are the dock's (phoneControls.ts).
  const phoneControls = usePhoneControls(host.nativeVoice?.phone, {
    state: model.state,
    waiting: props.waiting ?? 0,
    // Hands-free that listens: one that failed (voice ended on the phone) has no Live
    // Activity, and the headset starts it again.
    handsFree: handsFreeActive,
    speaking: model.state === "speaking",
    talking: recording,
    session:
      handsFreeActive || recording || !!speakerInfo?.running || ownPlaying,
    approvals: props.approvals,
    quiet,
    startHandsFree: () => {
      if (!handsFreeActive && !disabled && props.conversationAllowed)
        void startHandsFree();
    },
    endHandsFree: () => {
      if (handsFree) void toggleHandsFree();
    },
    talkStart: () => {
      if (!disabled && !handsFree && !busy && !recording) void start();
    },
    talkEnd: () => {
      if (recording) session?.release().catch(props.onError);
    },
    stop: () => {
      quiet();
      if (handsFree) void toggleHandsFree();
      else if (recording) quietly(session?.end());
    },
  });
  tickRef.current = phoneControls.tick;

  keys.current = (event) => {
    // A dialog over the page, or a terminal, takes its keys (as useAppShortcuts.ts).
    const modal = !!document.querySelector(MODAL_OPEN);
    const inTerminal = !!(event.target as Element | null)?.closest?.(
      ".terminal-surface",
    );
    if (
      model.state === "speaking" &&
      !modal &&
      !inTerminal &&
      !event.isComposing &&
      spaceQuiets(event, document.activeElement)
    ) {
      event.preventDefault();
      quiet();
      return;
    }
    if (!session) return;
    const mac = ["darwin", "ios"].includes(
      document.documentElement.dataset.platform || "",
    );
    const shortcut = voiceShortcut(event, { mac, inTerminal, modal });
    if (shortcut === "push") {
      event.preventDefault();
      if (disabled || handsFree) return;
      if (recording) session.release().catch(props.onError);
      else if (!busy) void start();
    } else if (shortcut === "hands-free") {
      event.preventDefault();
      if (!disabled && props.conversationAllowed) void toggleHandsFree();
    }
  };

  if (!session && !host.voiceSpeaker) return null;

  // A click starts recording and the next click transcribes; a long press is hold-to-talk, and
  // letting go transcribes.
  const micDown = (event: React.PointerEvent<HTMLButtonElement>) => {
    if (!session || disabled || handsFree || busy || event.button !== 0) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    pressedAt.current = Date.now();
    wasRecording.current = recording;
    if (!recording) void start();
  };
  const micUp = () => {
    if (!wasRecording.current && Date.now() - pressedAt.current > HOLD_MS)
      session?.release().catch(props.onError);
  };
  const micClick = (event: React.MouseEvent) => {
    if (!session) return;
    if (event.detail === 0 && !disabled && !handsFree && !busy) {
      if (recording) session.release().catch(props.onError);
      else void start();
      return;
    }
    if (wasRecording.current) session.release().catch(props.onError);
    wasRecording.current = false;
  };

  const unavailable = Boolean(status && !status.available);
  const awayNotice = phoneControls.notice;
  const problem = awayNotice ? (
    // Voice stopped while twr was off the screen: one line, said on return.
    <div className="voice-bar" role="status" aria-live="polite">
      <span className="voice-problem">{awayNotice}</span>
      <button
        type="button"
        onClick={() => {
          phoneControls.dismissNotice();
          if (state.error && !active) quietly(session?.end());
        }}
      >
        Dismiss
      </button>
    </div>
  ) : setup || unavailable || (!!state.error && !active) ? (
    <div className="voice-bar" role="status" aria-live="polite">
      {setup ? (
        <span className="voice-phase">
          <Download size={14} /> Downloading the speech model (148 MB)…
        </span>
      ) : status && !status.available && status.setup && host.voiceSetup ? (
        <span className="voice-problem voice-setup">
          <MicOff size={14} />
          {status.problem?.startsWith("The speech model did not download")
            ? status.problem
            : "Voice needs a speech model: whisper’s base.en, 148 MB, downloaded once and kept on this computer."}
        </span>
      ) : status && !status.available ? (
        <span className="voice-problem">
          <MicOff size={14} /> {status.problem}
        </span>
      ) : (
        <span className="voice-problem">{state.error}</span>
      )}
      {!setup && status?.setup && !status.available && host.voiceSetup && (
        <button type="button" onClick={() => void downloadModel()}>
          <Download size={14} /> Download model
        </button>
      )}
      {!setup && (
        <button
          type="button"
          onClick={() => {
            setStatus(undefined);
            setSetup(false);
            quietly(session?.end());
          }}
        >
          Dismiss
        </button>
      )}
    </div>
  ) : state.error && handsFree ? (
    // A session that goes on with a problem (nothing read aloud here) says so beside it.
    <div className="voice-bar" role="status" aria-live="polite">
      <span className="voice-problem">{state.error}</span>
    </div>
  ) : null;

  const review = state.confirm && (
    <div
      className="voice-confirm"
      role="alertdialog"
      aria-label="Confirm spoken message"
    >
      <p>
        Heard <b>“{state.confirm.text}”</b>. It reads as an answer to a request
        or a mode change, and a spoken message never gives one by itself.
      </p>
      <div>
        <button
          type="button"
          className="primary"
          onClick={() => {
            const text = state.confirm!.text;
            session?.dismissConfirm();
            // From a phone's hands-free sheet, which covers the message box: hands-free
            // ends first, so the box is there (and nothing more is heard) when it gets the
            // words and the focus.
            if (props.phone && handsFree && session)
              void toggleHandsFree().then(() => {
                // The sheet goes (and the page it made inert comes back) now, not later.
                flushSync(() => setState(session.state));
                latest.current.edit(text);
              });
            else props.edit(text);
          }}
        >
          Review in message box
        </button>
        <button type="button" onClick={() => session?.dismissConfirm()}>
          Discard
        </button>
      </div>
    </div>
  );

  // Headphones: talking interrupts the voice, when the config listens while it speaks.
  const badge =
    desktopVoice && headphones && (handsFree || playing) ? (
      listenWhileSpeaking ? (
        <span
          className="voice-dock-badge"
          title="Headphones: hands-free keeps listening while replies are read ([voice] listen_while_speaking)"
        >
          <Headphones size={13} aria-hidden="true" /> Talk to interrupt
        </span>
      ) : listenWhileSpeaking === false ? (
        <button
          type="button"
          className="voice-dock-offer"
          title="Headphones are on: keep listening while replies are read, so talking interrupts them ([voice] listen_while_speaking)"
          onClick={() => void setListening(true)}
        >
          <Headphones size={13} aria-hidden="true" /> Let me talk over replies
        </button>
      ) : null
    ) : null;

  const menu: MenuItem[] = [
    ...(props.openSettings
      ? [
          {
            key: "settings",
            label: "Voice and speed…",
            hint: "Settings › Voice: the read-aloud voice, its speed and speakers",
            onSelect: props.openSettings,
          },
        ]
      : []),
    ...(desktopVoice && capture
      ? [
          {
            key: "listen",
            label: "Listen while speaking",
            hint: "With headphones: talking interrupts a reply. Without them twr may hear itself.",
            pressed: !!listenWhileSpeaking,
            disabled: listenWhileSpeaking === undefined,
            onSelect: () => void setListening(!listenWhileSpeaking),
          },
        ]
      : []),
    ...(props.spokenApprovals && capture
      ? [
          {
            key: "spoken-approvals",
            label: "Spoken approvals",
            // Why they can't be used now, when they can't (a screen reader, the hub).
            hint: props.approvals?.problem || SPOKEN_APPROVALS_DETAIL,
            pressed: props.spokenApprovals.on,
            onSelect: () =>
              props.spokenApprovals!.set(!props.spokenApprovals!.on),
          },
        ]
      : []),
    ...(screenReader
      ? [
          {
            key: "screen-reader",
            label: "Screen reader detected",
            hint: "Hands-free leaves live reading off; the read-aloud button beside turns it on.",
            disabled: true,
            onSelect: () => {},
          },
        ]
      : []),
  ];

  const level = Math.max(0, Math.min(1, state.level || 0));
  const orbIcon: Record<DockModel["state"], ReactNode> = {
    idle: <Mic size={18} aria-hidden="true" />,
    listening: <Mic size={18} aria-hidden="true" />,
    thinking: <Loader size={18} aria-hidden="true" />,
    speaking: <AudioLines size={18} aria-hidden="true" />,
    confirming: <ShieldQuestion size={18} aria-hidden="true" />,
  };
  const stateIcon: Record<DockModel["state"], ReactNode> = {
    idle: <Mic size={14} aria-hidden="true" />,
    listening: <Mic size={14} aria-hidden="true" />,
    thinking: <Loader size={14} aria-hidden="true" />,
    speaking: <AudioLines size={14} aria-hidden="true" />,
    confirming: <ShieldQuestion size={14} aria-hidden="true" />,
  };
  const orbStyle = { "--voice-level": String(level) } as React.CSSProperties;
  // What the dock says is announced from a live region of its own, beside the row: it stays
  // in place as the row turns into the Quiet button and back (a region inside a button, or
  // one mounted afresh, is not reliably read).
  const text = (
    <span className="voice-dock-text">
      <span className="voice-dock-state">{model.title}</span>
      {model.detail && (
        <span className="voice-dock-detail">{model.detail}</span>
      )}
      {active && !handsFree && cloudState.provider && (
        <small className="voice-dock-leaves">
          Audio to {cloudLabels[cloudState.provider]}
        </small>
      )}
      {status && !status.local && active && (
        <small
          className="voice-dock-leaves"
          title="[voice] engine = command: your program receives the audio"
        >
          Audio leaves this device
        </small>
      )}
    </span>
  );
  // The orb, beside Send: push to talk while idle and while dictating; Stop hands-free while
  // it listens; Quiet while this device reads aloud; the state's sign otherwise.
  const pushes =
    !!session &&
    (model.state === "idle" || (model.state === "listening" && !handsFree));
  const orb =
    model.state === "speaking" ? (
      <button
        type="button"
        className="voice-orb"
        data-state={model.state}
        style={orbStyle}
        aria-label="Quiet: stop reading aloud"
        title="Quiet: stop reading aloud · Space"
        onClick={quiet}
        data-voice-orb-quiet
      >
        <Square size={16} aria-hidden="true" />
      </button>
    ) : pushes ? (
      <button
        type="button"
        className={`voice-orb ${recording ? "recording" : ""}`}
        data-state={model.state}
        style={orbStyle}
        aria-pressed={recording}
        aria-label={
          recording ? "Transcribe what you said" : "Dictate a message"
        }
        title={
          recording
            ? "Click or let go to add text to the message box"
            : `Dictate a message (click, or hold) · Mod+Shift+Space${model.detail ? ` · ${model.detail}` : ""}`
        }
        disabled={disabled || handsFree || busy}
        onPointerDown={micDown}
        onPointerUp={micUp}
        onPointerCancel={() => quietly(session?.end())}
        onClick={micClick}
        data-voice-push
      >
        {orbIcon[model.state]}
      </button>
    ) : model.state === "listening" && handsFree ? (
      <button
        type="button"
        className="voice-orb"
        data-state={model.state}
        style={orbStyle}
        aria-label="Stop hands-free voice"
        title="Stop listening · Mod+Shift+L"
        onClick={() => void toggleHandsFree()}
      >
        {orbIcon.listening}
      </button>
    ) : session ? (
      <span
        className="voice-orb"
        data-state={model.state}
        style={orbStyle}
        aria-hidden="true"
      >
        {orbIcon[model.state]}
      </span>
    ) : null;

  const phone = props.phone;
  // A briefing being read: its line, Quiet and Skip (the phone's mini voice bar).
  const briefingRead =
    own?.playing || own?.paused
      ? own.kind === "briefing"
        ? own
        : undefined
      : undefined;
  const brief = props.briefing;
  const sheet =
    phone && handsFree ? (
      <HandsFreeSheet
        model={model}
        level={level}
        place={phone.place}
        problem={
          problem || review ? (
            <>
              {problem}
              {review}
            </>
          ) : undefined
        }
        attention={phone.attention}
        confirm={
          confirming &&
          (phone.confirm || <ConfirmCountdown confirm={confirming} />)
        }
        headset={
          badge && listenWhileSpeaking
            ? "Headphones · talk any time to interrupt"
            : undefined
        }
        announce={announced}
        onQuiet={quiet}
        onLeave={() => void toggleHandsFree()}
      />
    ) : null;
  if (phone && !phone.typing)
    return (
      <>
        <PhoneTalk
          model={model}
          level={level}
          recording={recording}
          canTalk={!!session && !disabled && !handsFree}
          canHandsFree={!!session && !disabled && props.conversationAllowed}
          busy={busy}
          press={() => void start()}
          release={() => void session?.release().catch(props.onError)}
          cancel={() => quietly(session?.end())}
          handsFree={() => void toggleHandsFree()}
          quiet={quiet}
          catchUp={brief && (() => brief("catch_up"))}
          briefing={
            briefingRead && {
              text: briefingRead.text || "",
              at: (briefingRead.index ?? 0) + 1,
              of: briefingRead.count ?? 1,
              skip: skipBriefing,
              // Its words work only while hands-free hears them.
              listening: handsFreeActive && !briefingRead.strict,
            }
          }
          confirm={
            confirming && (
              <div className="phone-voice-confirm">
                <span>{confirming.what}</span>
                <ConfirmCountdown confirm={confirming} />
              </div>
            )
          }
          onType={() => phone.setTyping(true)}
          problem={sheet ? null : problem}
          review={sheet ? null : review}
        />
        {sheet}
      </>
    );

  const dictating =
    state.mode === "push" && ["hearing", "transcribing"].includes(state.phase);
  // The state in a line, only while something goes on (idle, the orb's title says what a
  // press does and the live region what was heard): what it hears, says or waits for, and
  // what goes with it (Quiet, the countdown, Skip, Cancel dictation, the headphones offer).
  const row = (model.state !== "idle" || !!badge || !!briefingRead) && (
    <div className="voice-dock-row">
      {model.state === "speaking" ? (
        <button
          type="button"
          className="voice-dock-main voice-quiet"
          aria-label={`Quiet: stop reading aloud. ${approval ? "" : model.detail}`}
          title="Quiet: stop reading aloud · Space"
          onClick={quiet}
        >
          <span className="voice-dock-icon" aria-hidden="true">
            {stateIcon.speaking}
          </span>
          {text}
          <span className="voice-dock-key" aria-hidden="true">
            <Square size={12} aria-hidden="true" /> Quiet <kbd>Space</kbd>
          </span>
        </button>
      ) : (
        <div className="voice-dock-main">
          <span className="voice-dock-icon" aria-hidden="true">
            {stateIcon[model.state]}
          </span>
          {text}
        </div>
      )}
      {confirming && <ConfirmCountdown confirm={confirming} />}
      {(badge || briefingRead || dictating) && (
        <div className="voice-dock-actions">
          {badge}
          {briefingRead && (
            <button
              type="button"
              className="voice-dock-button"
              aria-label="Skip to the next line of the briefing"
              title="Skip: the next line of the briefing"
              onClick={skipBriefing}
            >
              Skip ›
            </button>
          )}
          {dictating && (
            <button
              type="button"
              className="voice-dock-button"
              aria-label="Cancel dictation"
              title="Cancel dictation: drop what was recorded"
              onClick={() => quietly(session?.end())}
            >
              <X size={14} aria-hidden="true" />
              <span className="voice-dock-button-words">Cancel dictation</span>
            </button>
          )}
        </div>
      )}
    </div>
  );
  // A phone that types has room for few buttons beside the message: hands-free and the
  // briefings move into the voice menu (the Talk button, one tap away, has them too).
  const compact = !!phone;
  const briefings = brief && model.state !== "confirming";
  const handsFreeItem: MenuItem[] =
    compact && session
      ? [
          {
            key: "hands-free",
            label: handsFree ? "Stop hands-free" : "Hands-free",
            hint: "Talk with the orchestrator: each pause sends, replies are read aloud",
            pressed: handsFree,
            disabled: !handsFree && (disabled || !props.conversationAllowed),
            onSelect: () => void toggleHandsFree(),
          },
        ]
      : [];
  const briefingItems: MenuItem[] =
    compact && briefings
      ? [
          {
            key: "catch-up",
            label: "Catch me up",
            hint: "A line per worker, read aloud: what they did and what waits",
            onSelect: () => brief("catch_up"),
          },
          {
            key: "needs-me",
            label: "What needs me",
            hint: "Only what waits for you, read aloud",
            onSelect: () => brief("needs_me"),
          },
        ]
      : [];
  const items = [...handsFreeItem, ...briefingItems];
  const menuItems: MenuItem[] = items.length
    ? [
        ...items,
        ...menu.map((item, i) => (i ? item : { ...item, group: true })),
      ]
    : menu;
  const tools = (
    <>
      {phone && (
        <button
          type="button"
          className="voice-dock-button phone-voice-back"
          aria-label="Back to the Talk button"
          title="Hide the keyboard: talk instead"
          onClick={() => phone.setTyping(false)}
        >
          <KeyboardOff size={15} aria-hidden="true" />
        </button>
      )}
      {!compact && briefings && (
        <>
          <button
            type="button"
            className="voice-dock-button"
            aria-label="Catch me up"
            title="Catch me up: a line per worker, read aloud: what they did and what waits"
            onClick={() => brief("catch_up")}
            data-voice-catch-up
          >
            <Newspaper size={15} aria-hidden="true" />
          </button>
          <button
            type="button"
            className="voice-dock-button"
            aria-label="What needs me"
            title="What needs me: only what waits for you, read aloud"
            onClick={() => brief("needs_me")}
            data-voice-needs-me
          >
            <BellRing size={15} aria-hidden="true" />
          </button>
        </>
      )}
      {!compact && session && (
        <button
          type="button"
          className={`voice-dock-button voice-hands-free ${handsFree ? "on" : ""}`}
          aria-pressed={handsFree}
          aria-label={handsFree ? "Stop hands-free voice" : "Hands-free voice"}
          title={
            handsFree
              ? "Stop listening · Mod+Shift+L"
              : "Hands-free conversation: automatically send to the orchestrator and read replies aloud · Mod+Shift+L"
          }
          disabled={!handsFree && (disabled || !props.conversationAllowed)}
          onClick={() => void toggleHandsFree()}
          data-voice-hands-free
        >
          {handsFree ? (
            <>
              <Square size={12} aria-hidden="true" />
              <span className="voice-dock-button-words">Stop</span>
            </>
          ) : (
            <AudioLines size={15} aria-hidden="true" />
          )}
        </button>
      )}
      <ReadAloudControl
        // Each workspace's live setting from its own hub: a switch starts afresh.
        key={props.workspace}
        host={host}
        rpc={rpc}
        workspace={props.workspace}
        connected={props.connected}
        localSpeaker={localSpeaker}
      />
      {menuItems.length > 0 && (
        <ActionsMenu
          label="Voice settings"
          className="voice-dock-menu"
          icon={<SlidersHorizontal size={16} aria-hidden="true" />}
          items={menuItems}
        />
      )}
    </>
  );
  // In the box on a computer, the state row takes the box's top line, so the box neither
  // grows nor moves while voice works. A phone's or tablet's box keeps it at its foot: its
  // 44-point buttons don't fit in that line.
  const rowInLabel =
    !!props.slots &&
    !phone &&
    document.documentElement.dataset.mobile !== "true";
  const section = (inComposer: boolean) => (
    <section
      className={`voice-dock ${inComposer ? "in-composer" : ""}`}
      data-state={model.state}
      aria-label="Voice"
      data-hands-free={handsFree || undefined}
    >
      {!sheet && cloudState.problem && (
        <div className="voice-bar" role="status">
          <span>{cloudState.problem}</span>
          <button type="button" onClick={() => setCloudState({})}>
            Dismiss
          </button>
        </div>
      )}
      {!sheet && problem}
      {!sheet && review}
      {/* Kept mounted, and quiet while the hands-free sheet announces the same words. */}
      <span className="sr-only" role="status" aria-live="polite">
        {sheet ? "" : announced}
      </span>
      {!rowInLabel && row}
      {!inComposer && (
        <div className="voice-dock-tools">
          {tools}
          {orb}
        </div>
      )}
    </section>
  );
  // In the message box (Composer's slots): the state and its notices in the box, the tools
  // in its bottom row, the orb beside Send. Not yet mounted: nothing, for a moment.
  const slots = props.slots;
  if (slots === null) return sheet;
  if (slots)
    return (
      <>
        {createPortal(section(true), slots.top)}
        {rowInLabel &&
          row &&
          createPortal(
            <div className="voice-dock-status" data-state={model.state}>
              {row}
            </div>,
            slots.status,
          )}
        {createPortal(tools, slots.tools)}
        {orb && createPortal(orb, slots.talk)}
        {sheet}
      </>
    );
  return (
    <>
      {section(false)}
      {sheet}
    </>
  );
}

/** Confirming's countdown: the time left to say the confirmation (none until the read-back
 * was said), and Never mind. Its Confirm is the request card's (VoiceConfirmCard.tsx). */
export function ConfirmCountdown({ confirm }: { confirm: DockConfirm }) {
  const now = useTicking(confirm.closesAt !== undefined);
  const left =
    confirm.closesAt === undefined
      ? undefined
      : Math.max(0, confirm.closesAt - now);
  const share =
    left === undefined ? 1 : confirm.windowMs > 0 ? left / confirm.windowMs : 0;
  return (
    <div className="voice-dock-confirm">
      <span className="voice-dock-countdown">
        {left === undefined ? (
          "opens once read back"
        ) : (
          <span>
            closes in <b>{Math.ceil(left / 1000)}s</b>
          </span>
        )}
        <span
          className="voice-dock-countdown-bar"
          role="progressbar"
          aria-label="Time left to confirm"
          aria-valuemin={0}
          aria-valuemax={Math.round(confirm.windowMs / 1000)}
          aria-valuenow={
            left === undefined
              ? Math.round(confirm.windowMs / 1000)
              : Math.ceil(left / 1000)
          }
        >
          <i style={{ width: `${Math.round(share * 100)}%` }} />
        </span>
      </span>
      <button
        type="button"
        className="voice-dock-button"
        onClick={confirm.onCancel}
        data-voice-never-mind
      >
        Never mind
      </button>
    </div>
  );
}

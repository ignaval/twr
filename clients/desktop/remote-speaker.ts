// Reading aloud on this computer while the desktop app shows a remote hub (docs/voice.md,
// "Where it plays"). This computer's own `twr speak` registers with its own hubs only, so the
// app asks the remote hub's gateway for a speaker of its own there, as a phone does
// (`voice-speaker`, shared/gatewaySpeaker.ts): the gateway sends each sentence and this
// computer says it with its read-aloud voice (`voiceSay`, `twr voices try`). What the app
// asks the hub to read or control names that speaker (its attachment, else its device), so it
// never plays on the hub machine's own speakers.
import {
  createGatewaySpeaker,
  type GatewaySpeakerState,
  type UtterancePlayer,
  type VoiceGateway,
} from "../shared/gatewaySpeaker";
import { speakerReading } from "../shared/speakerReading";
import type { DesktopAPI, DesktopEvent, Json } from "../shared/types";

/** Why nothing is read aloud here: the hub's gateway is older than this app. */
export const OLD_GATEWAY =
  "Update twr on the hub's computer to read aloud on this one";

/** How long a speaker just started has to attach before a request gives up on it. */
export const ATTACH_WAIT_MS = 5_000;

/**
 * Says the gateway's utterances with this computer's read-aloud voice, one at a time
 * (`voiceSay` says one text, cutting short the last). `ended` hears each one said to its end
 * or failed; one stopped here (`stopSpeaking`) reports nothing, and one cut short by anything
 * else counts as failed, so the gateway goes on at once.
 */
export function voiceSayPlayer(
  local: Pick<DesktopAPI, "voiceSay" | "voiceSayStop">,
  ended: (id: number, error?: string) => void,
): UtterancePlayer {
  let saying: number | undefined;
  const stopped = new Set<number>();
  const end = (id: number, error?: string) => {
    if (saying === id) saying = undefined;
    if (stopped.delete(id)) return;
    ended(id, error);
  };
  return {
    async speak({ id, text }) {
      if (!local.voiceSay)
        throw new Error("This computer has no voice to read aloud with");
      saying = id;
      void local.voiceSay(text).then(
        (how) => end(id, how === "completed" ? undefined : "Cut short"),
        (error) => end(id, String(error?.message || error)),
      );
    },
    async playAudio() {
      // The gateway sends audio only for a natural voice chosen for this device there; the
      // app reads with this computer's own read-aloud voice and chooses none.
      throw new Error("The desktop app plays only its own read-aloud voice");
    },
    async stopSpeaking({ id }) {
      if (saying === undefined || (id !== undefined && id !== saying)) return;
      stopped.add(saying);
      saying = undefined;
      await local.voiceSayStop?.();
    },
  };
}

export interface RemoteSpeaker {
  /** `DesktopAPI.voiceSpeaker` for the remote hub: this app's speaker there. */
  voiceSpeaker(
    op: "start" | "stop" | "pause" | "resume" | "skip" | "silence",
  ): Promise<NonNullable<DesktopEvent["speaker"]>>;
  /** This computer's own words (read-backs, briefings), sharing the voice with the speaker. */
  voiceSay(text: string): Promise<"completed" | "stopped">;
  voiceSayStop(): Promise<void>;
  /**
   * What names this app's speaker in `speech.request` and `speech.control`: `{attachment}`,
   * or `{speaker: <device id>}` from an older hub. Starts the speaker (live reading as it
   * was) if it doesn't run, and waits for it to attach.
   */
  target(): Promise<Json>;
  /** `voice-speaker` events of this app's speaker. */
  onEvent(callback: (event: DesktopEvent) => void): () => void;
  /** The app leaves this hub: the speaker stops there and nothing more is said of it. */
  dispose(): Promise<void>;
}

export function createRemoteSpeaker(
  gateway: VoiceGateway,
  local: Pick<DesktopAPI, "voiceSay" | "voiceSayStop">,
): RemoteSpeaker {
  const listeners = new Set<(event: DesktopEvent) => void>();
  const waiters = new Set<() => void>();
  /** Whether the gateway runs a speaker for the desktop (`status`, `keep_live`): once known. */
  let newer: boolean | undefined;
  let disposed = false;
  const info = (
    state: GatewaySpeakerState,
  ): NonNullable<DesktopEvent["speaker"]> => {
    const reading = speakerReading(state.reading);
    return {
      running: state.running,
      // It speaks for this app: no other speaker of the computer stands in for it.
      active: true,
      name: state.name || "",
      ...(state.device ? { device: state.device } : {}),
      playing: state.playing,
      paused: state.paused,
      queued: state.queued,
      ...(reading && state.workspace
        ? { reading: { workspace: state.workspace, ...reading } }
        : {}),
      ...(state.error ? { error: state.error } : {}),
    };
  };
  const emit = (state: GatewaySpeakerState) => {
    if (disposed) return;
    const event: DesktopEvent = { type: "voice-speaker", speaker: info(state) };
    listeners.forEach((listener) => listener(event));
  };
  const core = createGatewaySpeaker(
    voiceSayPlayer(local, (id, error) => core.finished(id, error)),
    gateway,
    {
      // Live reading as saved: the app turns it on for hands-free or its switch only.
      start: { keep_live: true, kind: "desktop" },
      changed: () => {
        for (const wake of [...waiters]) wake();
      },
      reported: emit,
    },
  );
  const supported = async () => {
    if (newer !== undefined) return newer;
    try {
      await core.status();
      newer = true;
    } catch (error) {
      // An older gateway knows no `status` (nor `keep_live`): its speaker would turn live
      // reading on and could not be named. Anything else (the connection) is asked again.
      if (!/Unknown speaker operation/.test(String((error as Error)?.message)))
        throw error;
      newer = false;
    }
    return newer;
  };
  /** Until the speaker has attached (its device known), or `ATTACH_WAIT_MS`. */
  const attached = async () => {
    const until = Date.now() + ATTACH_WAIT_MS;
    while (core.running() && !core.state.attachment && !core.state.device) {
      const left = until - Date.now();
      if (left <= 0) return false;
      await new Promise<void>((resolve) => {
        const wake = () => {
          waiters.delete(wake);
          clearTimeout(timer);
          resolve();
        };
        const timer = setTimeout(wake, Math.min(left, 250));
        waiters.add(wake);
      });
    }
    return core.running();
  };
  const offConnection = gateway.onEvent((event) => {
    if (event.type === "connection" && !event.connected) {
      // The sentence being said can't be acked: it stops; the gateway goes on without it.
      core.interrupt();
      if (core.running()) emit({ ...core.state, playing: false });
    } else if (event.type === "authenticated" && newer)
      // Back: what the speaker does now (it may have ended while the app was away).
      void core
        .status()
        .then(emit)
        .catch(() => {});
  });
  return {
    async voiceSpeaker(op) {
      if (op === "start") {
        if (!(await supported())) throw new Error(OLD_GATEWAY);
        const started = await core.speaker("start");
        // Its device and attachment come once the hub has attached it: what controls it.
        if (started.running && !started.device && (await attached()))
          return info(core.state);
        return info(started);
      }
      return info(await core.speaker(op));
    },
    voiceSay: (text) => core.say(text),
    voiceSayStop: () => core.stopSaying(),
    async target() {
      if (!(await supported())) throw new Error(OLD_GATEWAY);
      if (!core.running()) await core.speaker("start");
      if (!(await attached()) || (!core.state.attachment && !core.state.device))
        throw new Error("This computer's speaker has not attached to the hub");
      return core.state.attachment
        ? { attachment: core.state.attachment }
        : { speaker: core.state.device! };
    },
    onEvent(callback) {
      listeners.add(callback);
      return () => {
        listeners.delete(callback);
      };
    },
    async dispose() {
      if (disposed) return;
      offConnection();
      const running = core.running();
      if (running)
        await Promise.race([
          core.speaker("stop").catch(() => {}),
          new Promise((resolve) => setTimeout(resolve, 2_000)),
        ]);
      disposed = true;
      core.dispose();
      void Promise.resolve(local.voiceSayStop?.()).catch(() => {});
      listeners.clear();
    },
  };
}

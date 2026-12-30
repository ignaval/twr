import type { SpeakerReading } from "./speakerReading";
import type { Appearance } from "./appearance";
export type Json = any;
/** How an action's form opens (App's `action`). `fixed`: opened from one thread (its
 * inspector, its ⋯ menu, a slash command naming it): the form is for that thread and says
 * so instead of asking. Otherwise a `thread` it is given is only the picker's default. */
export interface OperationOptions {
  fixed?: boolean;
}
export interface Thread {
  id: string;
  name: string;
  aliases?: string[];
  former_names?: string[];
  created_at?: string | null;
  project?: string;
  runtime: string;
  box_name: string;
  mode: string;
  model?: string;
  model_actual?: string;
  effort?: string;
  account?: string;
  status: string;
  status_label?: string;
  accent: string;
  is_orchestrator: boolean;
  worktree?: string;
  repo?: string;
  report?: Json;
  git?: Json;
  /** Stopped (`thread.stopped`): by someone, or only by the hub's own shutdown or its box's
   * runner stopping. */
  stopped?: boolean;
  /** Stopped only by the hub's own shutdown, or by its remote box's runner as the runner
   * stopped (only while `stopped`): the thread goes on, and a loop may start on it, as soon
   * as it is sent something (once its box is back). */
  stopped_by_hub?: boolean;
  /** Stopped with its remote box's runner (`thread.stopped` `box_stopped`; only with
   * `stopped_by_hub`): no crash, and no one stopped it. */
  box_stopped?: boolean;
  [key: string]: Json;
}
export interface Attention {
  attn_id: string;
  revision: number;
  thread: string;
  reason: string;
  summary: string;
  options: string[];
  note?: string;
  context?: Json;
  incomplete?: boolean;
  /** A confirm or delete card: the hub's own question only the user answers. */
  proposal?: boolean;
  /** A loop's setup card: only the user answers it (Start and save, Cancel). */
  loop_setup?: boolean;
  /** A stuck loop's item: only the user answers it (resume, stop); never dismissed. */
  loop_stuck?: boolean;
  /** The hub raised it because its machine has no internet connection (twr-core
   * `AttentionItem::offline_since`, RFC 3339): its notice on the hub's thread, or a thread's
   * stall while the connection was down. */
  offline_since?: string;
  /** A delete card in short (twr-core `DeleteBrief`): shown before its whole summary. */
  delete?: DeleteBrief;
  /** A land card in short: what landing would merge (`landOf`, land.ts reads it). */
  land?: LandBrief;
  /** The raise event's extras, from an engine that passes them on whole. */
  ext?: Json;
  /** Why it is answered on screen only, never by a spoken confirmation (twr-core
   * `AttentionItem::screen_only`): "it deletes or overwrites something". */
  screen_only?: string;
  /** What a spoken read-back may say of it (twr-core `AttentionItem::spoken`); absent when
   * it is screen only. */
  spoken?: SpokenRequest;
}
/** What may be said of a request (twr-core `spoken::SpokenRequest`): from the runtime's
 * structured fields, never the agent's prose. */
export interface SpokenRequest {
  tool: string;
  kind: "command" | "path" | "pattern" | "url" | "question";
  target?: string;
  /** Where a command runs or a search looks (checked by the hub against the worker's
   * folder). */
  path?: string;
  /** Settings beyond the command (extra sandbox or network grants). */
  unusual?: boolean;
  /** The runtime says it reaches outside what it may touch: screen only. */
  blocked?: boolean;
  /** A question with several parts. */
  several?: boolean;
}
/** `voice.session {}`'s result: the client's spoken-approval session, bound to its identity
 * and the process that connected; it ends when the client's last hub connection closes (ask
 * again after a reconnect, or when `say` hands back `voice_session_lost`). */
export interface VoiceSession {
  /** 64 hex digits; name it in `say`'s `voice_confirm` and in `voice.listen`,
   * `voice.confirm` and `voice.cancel`. */
  session: string;
}
/** `say {voice: true, voice_confirm: {session}}`'s spoken-approval proposal (docs/voice.md):
 * speak `readback`, call `voice.listen` once it was said, then send `voice.confirm` with what
 * was heard. */
export interface VoiceProposal {
  /** One use; burned by `voice.confirm`, `voice.cancel`, a second `voice.listen` or any
   * failure. */
  token: string;
  attn_id: string;
  revision: number;
  thread: string;
  thread_name: string;
  reason: string;
  option: string;
  option_index?: number | null;
  /** "allow", "deny", or a question's answer word ("yes"). */
  verb: string;
  /** Composed by the hub: "web wants to run git push origin twr/web. To allow it, say
   * confirm allow, or never mind." */
  readback: string;
  /** Exactly two words: "confirm allow". */
  confirm_phrase: string;
  /** RFC 3339: when the token dies unless `voice.listen` came first (60 s from issue). */
  expires_at: string;
  /** How long the hub waits for `voice.listen` (60 s), the read-back said meanwhile. */
  window_ms: number;
  /** How long the hub takes the confirmation once `voice.listen` came (15 s). */
  listen_ms?: number;
}
/** Extra fields of `say`'s `{action: "confirm"}` hand-back of a spoken message. */
export interface SayVoiceHandBack {
  action: "confirm";
  heard: string;
  reason: string;
  /** Present only with `voice_confirm` (the client's live session) and one whole answer to
   * one speakable item. */
  proposal?: VoiceProposal;
  /** The item it answers is answered on screen only (only with `voice_confirm`). */
  screen_only?: true;
  screen_only_reason?: string;
  attn_id?: string;
  /** `voice_confirm.session` is not (or no longer) this client's: call `voice.session`
   * again; nothing else of spoken approvals is in the hand-back. */
  voice_session_lost?: true;
}
/** `voice.confirm {token, session, phrase}`'s result. Refusals are RPC errors whose message
 * is a sentence to say: `voice_unknown`, `voice_expired`, `voice_mismatch`, `voice_changed`. */
export interface VoiceConfirmResult {
  applied: true;
  attn_id: string;
  revision: number;
  thread: string;
  option: string;
  verb: string;
  /** "Allowed web.", "Denied web.", "Answered yes for web." */
  said: string;
  /** The `attention.resolved` event. */
  event: HubEvent;
}
/** `voice.listen {token, session}`'s result: the hub takes the confirmation for `window_ms`
 * from now. Refusals are RPC errors whose message is a sentence to say. */
export interface VoiceListenResult {
  listening: true;
  window_ms: number;
}
/** `voice.cancel {token, session}`'s result. */
export interface VoiceCancelResult {
  cancelled: boolean;
}
export type BriefingKind = "catch_up" | "needs_me";
export type BriefingState =
  "waiting" | "working" | "failed" | "finished" | "idle";
/** One line of a briefing; the idle ones fold into one line with `thread: null` and
 * `count`. */
export interface BriefingLine {
  thread: string | null;
  thread_name: string | null;
  state: BriefingState;
  /** The line as shown: a finished worker's includes the first sentence of its report. */
  text: string;
  /** The line in the hub's own words only (no report sentence): what is said aloud while
   * spoken approvals are on. Older hubs leave it out. */
  spoken?: string;
  attn_id?: string;
  count?: number;
}
/** `briefing {workspace?, kind?, since?}`'s result (docs/voice.md#briefings). */
export interface Briefing {
  workspace: string;
  kind: BriefingKind;
  generated_at: string;
  since?: string;
  lines: BriefingLine[];
  /** "Only auth needs you right now.", "Nothing needs you.", "web needs you, 4 idle." */
  summary: string;
  counts: Record<BriefingState, number>;
}
/** A delete card in short (twr-core `DeleteBrief`, `AttentionItem::delete`). */
export interface DeleteBrief {
  /** The question: "Delete 5 threads?". */
  title: string;
  /** Why this card replaces another one. */
  note?: string;
  threads: {
    name: string;
    project?: string;
    /** What deleting it loses: "2 unpushed commits, 3 uncommitted files". */
    risk: string;
    /** It cannot be deleted as things are (the summary says why). */
    refused?: boolean;
    /** It loses nothing not kept elsewhere or in the trash. */
    clean?: boolean;
  }[];
  /** What goes for good, and how long the trash keeps the rest. */
  total?: string;
}
/** One thread of a land card: the branch, and what merging it into its base brings. */
export interface LandItem {
  thread: string;
  name: string;
  project?: string | null;
  branch: string;
  base: string;
  /** Newest first, at most 20 of `commit_count`. */
  commits?: { id: string; subject: string }[];
  commit_count: number;
  files?: number;
  insertions?: number;
  deletions?: number;
  /** What its last loop left open. */
  open_risks?: string[];
}
/** The card `thread.land` raises (`ext.twr.land`): only the user answers it. */
export interface LandBrief {
  by?: "user" | "orchestrator";
  threads: LandItem[];
}
/** What the hub found of a request's thread as the request closed. */
export interface RequestFact {
  thread: string;
  name: string;
  state: "landed" | "committed" | "uncommitted" | "no_changes" | "unknown";
  /** "3 commits on main (1a2b3c4)", "2 uncommitted files". */
  detail?: string;
  /** "clean, 2 fixed by codex"; null: not reviewed. */
  review?: string | null;
  open_risks?: string[];
}
/** What the user asked for, tracked to one ending (`request.list`). */
export interface HubRequest {
  id: string;
  title: string;
  state: "open" | "done" | "open_points" | "dropped";
  opened_at?: string;
  closed_at?: string | null;
  threads?: { thread: string; name: string; status?: string }[];
  summary?: string;
  changed?: string[];
  checked?: string[];
  open?: string[];
  facts?: RequestFact[];
}
export interface ViewState {
  /** The workspace's requests, from an engine whose view has them (none does yet: the app
   * asks `request.list`, requests.ts). */
  requests?: HubRequest[];
  threads: Thread[];
  attention: Attention[];
  decisions: [number, Json][];
  decisions_seen: number;
  head: number;
  went_on?: string[];
  /** Every account's latest subscription usage (twr-core `UsageEntry`s), as the hub
   * folds `account.usage`: its change is the cue to read `usage.get` again. */
  usage?: Json[];
}
export interface HubEvent {
  id: string;
  seq: number;
  kind: string;
  thread: string;
  turn?: number;
  ts: string;
  data: Json;
  /** Shared Rust classification; never inferred from attention text in the renderer. */
  routine?: boolean;
  /** Activity (the hub's word, twr-app `present_event`): it neither needs the user nor says
   * something finished, so the orchestrator's conversation folds it (activity.ts). An older
   * engine sets only `routine`. */
  activity?: boolean;
  stall?: string;
}
export interface DesktopEvent {
  type: string;
  scope?: "terminal" | "control";
  state?: ViewState;
  event?: HubEvent;
  connected?: boolean;
  /**
   * `connection` and `state` of the companion: the hub connection they are of, counted up
   * from 1 by each one it makes (docs/desktop.md#architecture-and-extension-points).
   */
  generation?: number;
  error?: string;
  thread?: string;
  /** `menu-attention`: the workspace to open it in, when it is not the one shown. */
  workspace?: string;
  subscription?: string;
  ended?: "replaced" | "error";
  sequence?: number;
  id?: string;
  data?: string;
  exitCode?: number;
  theme?: Record<string, string> | null;
  /** `voice-install`: a natural voice model's download (desktop/voices.ts). */
  install?: import("./readAloudVoices").VoiceInstall;
  /** `voice-preview`: the voice being previewed (none: it ended). */
  preview?: { voice?: string };
  /** `voice-speaker`: this computer's own speaker (desktop/voice.ts). */
  speaker?: {
    running: boolean;
    device?: string;
    active: boolean;
    name: string;
    playing: boolean;
    paused: boolean;
    queued: number;
    /** A followed answer is being read, also between its messages (desktop/voice.ts). */
    following?: boolean;
    /** The message being said, by its ids, with the utterance being said and its words
     * from a `twr` that reports them (desktop/voice.ts). */
    reading?: { workspace: string } & SpeakerReading;
    /** Each registration says it is request-only (desktop/voice.ts). */
    requestOnly?: boolean;
    /**
     * Set as it ends, once a hub had attached it: whether its engine is known to be silent
     * (its `stopped` line after a clean quit, else `twr speech silence --engine --speaker`), decided
     * before `running: false` (desktop/voice.ts).
     */
    silenced?: boolean;
    /** The engine the speaker plays with, from its first line (desktop/voice.ts). */
    engine?: string;
    /** The speaker's instance, from its first line (`twr speech silence --speaker`). */
    instance?: string;
    error?: string;
  };
  /** `screen-reader`: assistive technology (VoiceOver, Narrator, Orca) started or stopped
   * (desktop: Electron's `accessibility-support-changed`). */
  screenReader?: boolean;
}
export interface TerminalSession {
  id: string;
  title: string;
  workspace: string;
  exited?: boolean;
}
export interface DesktopAppearance {
  preference: Appearance;
  colorScheme: "dark" | "light";
  background: string;
}
export interface InboxSource {
  scanError?: boolean;
  provisional?: boolean;
  running?: boolean;
  updatedAt?: number;
  hubId: string;
  hubName: string;
  /** The workspace's id, which its hub reports as `workspace` (a rename leaves it). */
  workspace: string;
  /** Its name as shown, when known (`twr ws list`); its id otherwise. */
  workspaceName?: string;
  attention: Attention[];
  threads: Thread[];
  cached?: boolean;
  error?: string;
}
/** What a file dialog offers: its title, and the kinds of file to show (each with "All
 * files" after them). */
export interface FilePickRequest {
  title?: string;
  filters?: { name: string; extensions: string[] }[];
}
/** A running workspace hub whose engine differs from the app's (`shared/engineHubs`). */
export interface EngineHub {
  /** The workspace's id, which keys it (`twr ws list --json`'s `id`). */
  workspace: string;
  /** Its name as shown, when it is not its id (a renamed workspace). */
  name?: string;
  /** `"version"`: another twr version; `"build"`: the same version, another build. */
  difference: "version" | "build";
  version: string;
  build?: string;
}
export interface DesktopAPI {
  sendMessage?(message: import("./offline").DurableMessage): Promise<Json>;
  inboxSources?(): Promise<InboxSource[]>;
  /** Every running workspace hub whose engine differs from the app's bundled one. */
  engineHubs?(): Promise<EngineHub[]>;
  secureRead?(key: string): Promise<string | null>;
  secureWrite?(key: string, value: string): Promise<void>;
  secureDelete?(key: string): Promise<void>;
  setAppearance?(appearance: DesktopAppearance): Promise<void>;
  uploadFile?(
    file: File,
    thread: string,
    options?: import("./uploads").UploadOptions,
  ): Promise<{ path: string }>;
  cancelUpload?(
    resume: import("./uploads").UploadResume,
  ): Promise<import("./uploads").UploadCancelResult>;
  /** Voice mode (shared/voice.ts): desktop recognition through `twr voice`. */
  voiceStatus?(): Promise<import("./voice").VoiceCaptureStatus>;
  /** Downloads the speech model (`twr voice setup`), when the status says it is `setup`. */
  voiceSetup?(): Promise<import("./voice").VoiceCaptureStatus>;
  voiceReplies?: import("./replySpeech").ReplyAPI;
  voiceCloud?: import("./cloudSpeech").CloudAPI;
  voiceCorrections?: import("./SpeechCorrections").SpellingAPI;
  voicePair?(): Promise<void>;
  voiceArm?(on: boolean, mode?: "push" | "hands-free"): Promise<void>;
  /**
   * `options`: `createWebCapture`'s (`speculative`); the desktop app recognizes a speculative
   * recording only with a recognizer of this computer (`localOnly`, desktop/voice.ts).
   */
  voiceTranscribe?(
    recording: Uint8Array,
    hint: string[],
    options?: import("./voice").TranscribeOptions,
  ): Promise<{ text: string }>;
  voiceSpeaker?(
    op: "start" | "stop" | "pause" | "resume" | "skip" | "silence",
  ): Promise<NonNullable<DesktopEvent["speaker"]>>;
  /**
   * Whether a screen reader seems to run (desktop: Electron's
   * `app.isAccessibilitySupportEnabled()`, which other assistive tools can turn on too).
   * Hands-free then leaves live reading as it was instead of turning it on (VoiceDock.tsx).
   */
  screenReader?(): Promise<boolean>;
  /**
   * Says `text` once on this computer (`twr voices try` with the read-aloud voice): a
   * spoken approval's read-back, a briefing's lines. Resolves `completed` once it was said
   * to its end, `stopped` when cut short (`voiceSayStop`, another text); rejects when it
   * can't be said (shared/localSpeech.ts).
   */
  voiceSay?(text: string): Promise<"completed" | "stopped">;
  voiceSayStop?(): Promise<void>;
  /** Voice mode with the platform's own recognizer and voice (mobile). */
  nativeVoice?: import("./voice").NativeVoice;
  /** Settings › Read-aloud voice: this device's voices and twr's natural ones. */
  readAloudVoices?: import("./readAloudVoices").ReadAloudVoices;
  quit(): Promise<void>;
  copyText(text: string): Promise<void>;
  bootstrap(): Promise<{
    workspace: string;
    /** `workspace` is a name a person gave (the desktop app's `TWR_WORKSPACE`), not an id. */
    typed?: boolean;
    hostId?: string;
    scopes?: string[];
    allowed_methods?: string[];
    platform: string;
    home: string;
    version: string;
    theme: Record<string, string> | null;
    terminals: TerminalSession[];
  }>;
  /**
   * Connects workspace `workspace`: a name or an id (`/ws`, a name typed), or with `byId` an id
   * the app holds (from a listing, the bootstrap, a push, an inbox source), reached by that id
   * alone: once it is gone, never another workspace renamed into it.
   */
  connect(workspace: string, options?: { byId?: boolean }): Promise<Json>;
  rpc(method: string, params?: Json): Promise<Json>;
  cli(
    args: string[],
  ): Promise<{ stdout: string; stderr: string; code: number }>;
  catalog(): Promise<import("./commands").Command[]>;
  terminalOpen(request: {
    args?: string[];
    cwd?: string;
    title?: string;
    shell?: boolean;
  }): Promise<TerminalSession>;
  terminalFocus(focused: boolean): void;
  terminalAck(id: string, count: number): void;
  terminalWrite(id: string, data: string): void;
  terminalResize(id: string, cols: number, rows: number): void;
  terminalClose(id: string): Promise<void>;
  terminalRead(
    id: string,
  ): Promise<{ data: string; sequence: number; exited?: boolean }>;
  pickDirectory(): Promise<string | null>;
  /** Choose a file (the desktop app's own dialog): its path, or null when cancelled.
   * Absent where there is no file dialog (the phone, a remote hub's view). */
  pickFile?(request?: FilePickRequest): Promise<string | null>;
  openExternal(url: string): Promise<void>;
  reveal(path: string): Promise<void>;
  configRead(): Promise<{
    content: string;
    hash: string;
    path: string;
    settings?: Json;
  }>;
  configSave(content: string, hash: string): Promise<void>;
  configSet(
    table: string[],
    key: string,
    value: string | number | boolean | string[],
  ): Promise<void>;
  exportText(name: string, content: string): Promise<void>;
  onEvent(callback: (event: DesktopEvent) => void): () => void;
}
/** One request waiting on the user, in a summary for the host app. */
export interface AttentionSummaryItem {
  /** Its workspace's id. */
  workspace: string;
  /** Its workspace's name as shown, when it is not its id (a renamed workspace). */
  workspaceName?: string;
  thread: string;
  /** The thread's name. */
  title: string;
  /** What is asked, for the tray menu. Never put in an OS notification. */
  summary: string;
  /** The attention item (`attn_id`) and its revision: a new revision is a new request. */
  id: string;
  revision: number;
  /** `permission`, `question`, `review`… */
  reason: string;
  /**
   * The hub's own cards, which only the user answers: `confirm`, what the orchestrator
   * proposed from your message; `delete`, a deletion of threads; `loop_setup`, the settings
   * a loop starts on; `loop_stuck`, a loop that waits for you to resume or stop it;
   * `offline`, the hub's machine has no internet connection (its notice, or a thread's stall
   * while it is down).
   */
  card?:
    "confirm" | "delete" | "land" | "loop_setup" | "loop_stuck" | "offline";
  /** Still being raised: not notified until it is complete. */
  incomplete?: boolean;
}
/**
 * What waits on the user in every workspace of the connected hub, for the host app's
 * tray/menu bar, Dock badge and notifications (shared/attentionSummary.ts).
 */
export interface AttentionSummary {
  /** Everything waiting, in every workspace; `items` may list fewer. */
  count: number;
  /** The shown workspace's items first, then the others'. */
  items: AttentionSummaryItem[];
  /**
   * The workspaces the summary covers. `stream` names where a workspace's items come from
   * while they are current: the live view of one connection, or the periodic reads. It is
   * absent while they are not (connecting, disconnected, a saved or failed read), and it
   * changes when the source starts over (a reconnect, a resync, a switch of workspace), so
   * what the new source lists first is never taken for news.
   */
  workspaces: { name: string; stream?: string }[];
  /**
   * The last loop that ended on each thread, with how it ended: the desktop notifies a loop
   * that ends once, as it does a new request (desktop/notify-state.ts `LoopWatch`).
   */
  loops?: LoopEndSummary[];
}
/** A thread's last loop that ended, for the host app's notification of it. */
export interface LoopEndSummary {
  workspace: string;
  thread: string;
  /** The thread's name. */
  title: string;
  /** The loop's id: a new id is a new end. */
  id: string;
  /** How it ended: `review loop clean after 6 rounds`, an implementation loop's commit or
   * `not committed`. */
  words: string;
}
export type InstallKind =
  "development" | "mac" | "appimage" | "deb" | "pacman" | "portable";
export interface UpdateStatus {
  kind: InstallKind;
  /** Downloads and installs in the app (signed macOS, AppImage). */
  automatic: boolean;
  /** Why this install cannot update itself, when it cannot. */
  manualReason?: string;
  state:
    | "idle"
    | "checking"
    | "up-to-date"
    | "available"
    | "downloading"
    | "downloaded"
    | "error";
  current: string;
  latest?: string;
  releaseUrl?: string;
  download?: { name: string; url: string };
  instructions?: string;
  progress?: number;
  error?: string;
  checkedAt?: number;
}
export interface DesktopAppSettings {
  login: { supported: boolean; enabled: boolean; detail?: string };
  tray: { enabled: boolean; available: boolean };
  /** OS notifications for new permissions and questions (desktop/notifier.ts). */
  notifications: { enabled: boolean; supported: boolean };
  background: boolean;
  autoUpdate: boolean;
  update: UpdateStatus;
  logDirectory: string;
}
/** Desktop application services, independent of which hub is shown. */
export interface DesktopAppAPI {
  settings(): Promise<DesktopAppSettings>;
  setLaunchAtLogin(enabled: boolean): Promise<DesktopAppSettings>;
  setTray(enabled: boolean): Promise<DesktopAppSettings>;
  setNotifications(enabled: boolean): Promise<DesktopAppSettings>;
  setBackground(enabled: boolean): Promise<DesktopAppSettings>;
  setAutoUpdate(enabled: boolean): Promise<DesktopAppSettings>;
  checkForUpdates(): Promise<UpdateStatus>;
  downloadUpdate(): Promise<UpdateStatus>;
  installUpdate(): Promise<void>;
  /** The page connected its workspace: the tray's Start Hands-Free, held for a window it
   * opened, comes now (desktop/ready-gate.ts). */
  pageReady(): void;
  setAttention(summary: AttentionSummary): void;
  reportError(report: {
    message: string;
    stack?: string;
    source?: string;
  }): void;
  diagnostics(): Promise<string>;
  openLogs(): Promise<void>;
  onUpdate(callback: (status: UpdateStatus) => void): () => void;
  /** Runs `save` when the window is about to close or the app to quit, and lets the close
   * go ahead once it is done (`desktop/save-before-close.ts`). */
  onSaveNow(save: () => Promise<void>): () => void;
}
declare global {
  interface Window {
    twr: DesktopAPI;
    /** Present only in the desktop application. */
    twrApp?: DesktopAppAPI;
  }
}
